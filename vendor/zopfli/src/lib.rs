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
mod order;
mod squeeze;
mod symbols;
mod tree;
mod util;

pub use deflate::{payload_bits as payload, raw_cost};
pub use order::best_order;

use lz77::Token;
use std::{
    collections::HashMap,
    hash::Hash,
    num::NonZeroU64,
    sync::{Arc, Mutex, OnceLock},
};

type Shared<V> = Arc<OnceLock<V>>;
type Cache<K, V> = Mutex<HashMap<Vec<K>, Shared<V>>>;

fn shared<K: Eq + Hash + Clone, V>(cache: &Cache<K, V>, key: &[K]) -> Shared<V> {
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

const RELEASE: u64 = 2000;
const STARTS: usize = 8;
const PASSES: u64 = RELEASE / STARTS as u64;

/// Share exact prefix computations between pages of the same scoring pass.
pub struct PrefixCache {
    iterations: NonZeroU64,
    checkpoints: Vec<u64>,
    splits: Cache<Token, Option<usize>>,
    // Slot zero holds uninterrupted searches. Each restart has its own
    // budget and seed, so it must have a separate cache.
    first: [Cache<u8, Vec<Snapshot>>; STARTS + 1],
}

impl PrefixCache {
    pub fn new(iterations: NonZeroU64, checkpoints: &[u64]) -> Self {
        Self { iterations, checkpoints: checkpoints.to_owned(), splits: Mutex::default(), first: Default::default() }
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
    payload: Option<&'a deflate::Payload>,
}

impl Checkpoint<'_> {
    pub fn encode(&self) -> (Vec<u8>, u64) {
        (deflate::encode(self.bytes, &self.blocks, self.polish, self.payload), self.level)
    }
}

/// A page whose blocks can be solved independently by Rustroller's workers.
pub struct BlockPlan<'a> {
    bytes: &'a [u8],
    bounds: Vec<usize>,
    levels: Vec<u64>,
    payload: Option<deflate::Payload>,
    restart: bool,
    stores: Vec<Shared<Vec<Snapshot>>>,
}

impl<'a> BlockPlan<'a> {
    pub fn new(iterations: NonZeroU64, bytes: &'a [u8], checkpoints: &[u64]) -> Self {
        Self::build(iterations, bytes, checkpoints, None)
    }

    fn build(iterations: NonZeroU64, bytes: &'a [u8], checkpoints: &[u64], cache: Option<&PrefixCache>) -> Self {
        assert!(u32::try_from(bytes.len()).is_ok(), "page too large for ZIP32");
        let payload = deflate::Payload::new(bytes);
        let bounds = if let Some(p) = &payload { vec![0, p.start] } else { blocksplitter::boundaries(bytes, cache) };
        let iterations = iterations.get();
        let mut levels: Vec<_> = checkpoints.iter().copied().filter(|&n| n > 0 && n < iterations).collect();
        // A six-bit payload leaves just one iterative block. Split the
        // release budget into independent searches on that decoder. Keep
        // every boundary as a checkpoint so ties have a deterministic order.
        let restart = payload.is_some() && iterations == RELEASE;
        if restart {
            levels.extend((1..STARTS).map(|i| i as u64 * PASSES));
        }
        levels.sort_unstable();
        levels.dedup();
        levels.push(iterations);
        let jobs = if restart { STARTS } else { bounds.len() - 1 };
        // Only the first block is independent of the preceding dictionary.
        let prefix = &bytes[..bounds[1]];
        let stores = (0..jobs)
            .map(|i| match cache {
                Some(cache) if restart => shared(&cache.first[i + 1], prefix),
                Some(cache) if i == 0 && prefix.len() <= 4096 => shared(&cache.first[0], prefix),
                _ => Arc::default(),
            })
            .collect();
        Self { bytes, bounds, levels, stores, restart, payload }
    }

    /// Input lengths of the independent parser jobs.
    pub fn lengths(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.stores.len()).map(|i| if self.restart { self.bounds[1] } else { self.bounds[i + 1] - self.bounds[i] })
    }

    pub fn solve(&self, index: usize) {
        self.stores[index].get_or_init(|| {
            let mut snapshots = Vec::new();
            let (block, seed, offset, limit) = if self.restart {
                (0, index, index as u64 * PASSES, PASSES)
            } else {
                (index, 0, 0, *self.levels.last().unwrap())
            };
            let mut pending = &self.levels[self.levels.partition_point(|&n| n <= offset)..];
            let bytes = &self.bytes[..self.bounds[block + 1]];
            // The one-shot parser accumulates literal costs across gaps that
            // the iterative graph skips. Rounding can change its first parse.
            let separate_first = limit > 1 && pending[0] == 1;
            if separate_first {
                pending = &pending[1..];
            }
            let last = squeeze::optimal(bytes, self.bounds[block], limit, seed, |completed, previous| {
                let completed = offset + completed;
                // Move out the old best only if an improvement would
                // overwrite a requested checkpoint.
                if pending[0] <= completed {
                    snapshots.push((completed, std::mem::take(previous)));
                    pending = &pending[pending.partition_point(|&n| n <= completed)..];
                }
            });
            snapshots.push((offset + limit, last));
            if separate_first {
                let first = squeeze::optimal(bytes, self.bounds[block], 1, seed, |_, _| {});
                if first != snapshots[0].1 {
                    snapshots.insert(0, (1, first));
                }
            }
            snapshots
        });
    }

    /// Once the blocks are solved, each distinct checkpoint can be split and
    /// written independently without repeating the iterative search.
    pub fn checkpoints(&self) -> impl Iterator<Item = Checkpoint<'_>> {
        for i in 0..self.stores.len() {
            self.solve(i);
        }
        // Refine every checkpoint in the release run, including the
        // one corresponding to the inexpensive screening budget.
        let polish = *self.levels.last().unwrap() >= RELEASE;
        let mut levels = &self.levels[..];
        std::iter::from_fn(move || {
            let &level = levels.first()?;
            let mut through = u64::MAX;
            let jobs = if self.restart {
                let i = ((level - 1) / PASSES) as usize;
                &self.stores[i..=i]
            } else {
                &self.stores[..]
            };
            let stores = jobs.iter().map(|cell| {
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
            Some(Checkpoint { bytes: self.bytes, blocks, polish, level, payload: self.payload.as_ref() })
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

#[test]
fn first_checkpoint_matches_the_one_shot_parser_across_literal_gaps() {
    // Sparse matches separated by long literal runs expose rounding differences.
    let mut state = 21u32;
    let page: Vec<_> = (0..14_000)
        .map(|_| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            (state >> 24) as u8 & 31
        })
        .collect();
    let two = NonZeroU64::new(2).unwrap();
    let plan = BlockPlan::new(two, &page, &[1]);
    let streams: Vec<_> = plan.checkpoints().map(|c| c.encode().0).collect();
    assert!(streams[0] == compress(NonZeroU64::MIN, &page));
    assert!(*streams.last().unwrap() == compress(two, &page));
}
