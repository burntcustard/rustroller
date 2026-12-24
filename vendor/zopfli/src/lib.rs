//! Rustroller's in-memory raw DEFLATE subset of zopfli-rs.
//! Every block sees the original bytes as its dictionary. Only the solver
//! and independent checkpoints can run out of order.

#![forbid(unsafe_code)]

mod blocksplitter;
mod cache;
mod deflate;
mod hash;
mod katajainen;
mod lz77;
mod squeeze;
mod symbols;
mod tree;
mod util;

use lz77::Token;
use std::{
    collections::HashMap,
    hash::Hash,
    num::NonZeroU64,
    sync::{Arc, Mutex, OnceLock},
};

type Cache<K, V> = Mutex<HashMap<Vec<K>, Arc<OnceLock<V>>>>;

fn shared<K: Eq + Hash + Clone, V>(cache: &Cache<K, V>, key: &[K]) -> Arc<OnceLock<V>> {
    let mut map = cache.lock().unwrap();
    if let Some(hit) = map.get(key) {
        return Arc::clone(hit);
    }
    let cell = Arc::new(OnceLock::new());
    if map.len() < 64 {
        map.insert(key.to_owned(), Arc::clone(&cell));
    }
    cell
}

/// Share exact prefix computations between pages of the same scoring pass.
pub struct PrefixCache {
    iterations: NonZeroU64,
    checkpoints: Vec<u64>,
    splits: Cache<Token, Option<usize>>,
    first: Cache<u8, Vec<Snapshot>>,
}

impl PrefixCache {
    pub fn new(iterations: NonZeroU64, checkpoints: &[u64]) -> Self {
        Self { iterations, checkpoints: checkpoints.to_owned(), splits: Mutex::default(), first: Mutex::default() }
    }

    pub fn plan<'a>(&self, bytes: &'a [u8]) -> BlockPlan<'a> {
        BlockPlan::build(self.iterations, bytes, &self.checkpoints, Some(self))
    }
}

/// Compress a complete page, solving one block at a time.
pub fn compress(iterations: NonZeroU64, bytes: &[u8]) -> Vec<u8> {
    BlockPlan::new(iterations, bytes, &[]).encode().0
}

type Snapshot = (u64, Vec<Token>);

/// One distinct set of block parses, labelled by its last matching iteration.
pub struct Checkpoint<'a> {
    bytes: &'a [u8],
    blocks: Vec<&'a [Token]>,
    polish: bool,
    level: u64,
}

impl Checkpoint<'_> {
    pub fn encode(&self) -> (Vec<u8>, u64) {
        (deflate::encode(self.bytes, &self.blocks, self.polish), self.level)
    }
}

/// A page whose blocks can be solved independently by Rustroller's workers.
pub struct BlockPlan<'a> {
    bytes: &'a [u8],
    bounds: Vec<usize>,
    levels: Vec<u64>,
    stores: Vec<Arc<OnceLock<Vec<Snapshot>>>>,
}

impl<'a> BlockPlan<'a> {
    pub fn new(iterations: NonZeroU64, bytes: &'a [u8], checkpoints: &[u64]) -> Self {
        Self::build(iterations, bytes, checkpoints, None)
    }

    fn build(iterations: NonZeroU64, bytes: &'a [u8], checkpoints: &[u64], cache: Option<&PrefixCache>) -> Self {
        assert!(u32::try_from(bytes.len()).is_ok(), "page too large for ZIP32");
        let bounds = blocksplitter::boundaries(bytes, cache);
        let mut levels: Vec<_> = checkpoints.iter().copied().filter(|&n| n > 0 && n < iterations.get()).collect();
        levels.sort_unstable();
        levels.dedup();
        levels.push(iterations.get());
        let stores = bounds
            .windows(2)
            .map(|b| {
                // Only the first block is independent of any preceding dictionary.
                match cache {
                    Some(cache) if b[0] == 0 && b[1] <= 4096 => shared(&cache.first, &bytes[..b[1]]),
                    _ => Arc::default(),
                }
            })
            .collect();
        Self { bytes, bounds, levels, stores }
    }

    pub fn lengths(&self) -> impl Iterator<Item = usize> + '_ {
        self.bounds.windows(2).map(|b| b[1] - b[0])
    }

    pub fn solve(&self, index: usize) {
        self.stores[index].get_or_init(|| {
            let mut snapshots = Vec::new();
            let mut pending = &self.levels[..];
            let limit = *self.levels.last().unwrap();
            let bytes = &self.bytes[..self.bounds[index + 1]];
            let last = squeeze::optimal(bytes, self.bounds[index], limit, |completed, previous| {
                // Move out the old best only if an improvement would
                // overwrite a requested checkpoint.
                if pending[0] <= completed {
                    snapshots.push((completed, std::mem::take(previous)));
                    pending = &pending[pending.partition_point(|&n| n <= completed)..];
                }
            });
            snapshots.push((limit, last));
            snapshots
        });
    }

    /// Once the blocks are solved, each distinct checkpoint can be split and
    /// written independently. Checkpoints never rerun the LZ77 solver.
    pub fn checkpoints(&self) -> impl Iterator<Item = Checkpoint<'_>> {
        for i in 0..self.stores.len() {
            self.solve(i);
        }
        // Refine every checkpoint in the release run, including the
        // one corresponding to the inexpensive screening budget.
        let polish = *self.levels.last().unwrap() >= 2000;
        let mut levels = &self.levels[..];
        std::iter::from_fn(move || {
            let &level = levels.first()?;
            let mut through = u64::MAX;
            let stores = self.stores.iter().map(|cell| {
                let snapshots = cell.get().unwrap();
                let (end, store) = &snapshots[snapshots.partition_point(|(end, _)| *end < level)];
                through = through.min(*end);
                store.as_slice()
            });
            let blocks = stores.collect();
            // All levels through the first changed block share this stream.
            let next = levels.partition_point(|&n| n <= through);
            let level = levels[next - 1];
            levels = &levels[next..];
            Some(Checkpoint { bytes: self.bytes, blocks, polish, level })
        })
    }

    /// Compare complete streams after the second split and byte padding.
    /// Equal lengths prefer the highest iteration count.
    pub fn encode(&self) -> (Vec<u8>, u64) {
        self.checkpoints().map(|c| c.encode()).min_by_key(|(s, n)| (s.len(), std::cmp::Reverse(*n))).unwrap()
    }
}

#[test]
fn shared_prefix_preserves_each_stream_and_checkpoint() {
    let n = NonZeroU64::new(10).unwrap();
    let checkpoints = [1, 5];
    let cache = PrefixCache::new(n, &checkpoints);
    // Disjoint alphabets make the prefix a natural split point.
    let mut state = 1u32;
    let page: Vec<u8> = (0..2400)
        .map(|i| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            (state >> 26) as u8 + if i < 600 { 0 } else { 128 }
        })
        .collect();
    let mut other = page.clone();
    other[2399] ^= 1;
    let first = cache.plan(&page);
    let second = cache.plan(&other);
    assert!(!cache.splits.lock().unwrap().is_empty());
    assert!(Arc::ptr_eq(&first.stores[0], &second.stores[0]));
    assert!(!Arc::ptr_eq(&first.stores[1], &second.stores[1]));
    for plan in [first, second] {
        assert_eq!(plan.encode(), BlockPlan::new(n, plan.bytes, &checkpoints).encode());
    }
}
