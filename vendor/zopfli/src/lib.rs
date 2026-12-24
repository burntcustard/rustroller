//! Rustroller's in-memory raw DEFLATE subset of zopfli-rs.
//! Every block sees the original bytes as its dictionary. Only the solver
//! runs out of order. Splitting, checkpoint selection and emission are serial.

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
use std::{num::NonZeroU64, sync::OnceLock};

/// Compress a complete page, solving one block at a time.
pub fn compress(iterations: NonZeroU64, bytes: &[u8]) -> Vec<u8> {
    BlockPlan::new(iterations, bytes, &[]).encode().0
}

type Snapshot = (u64, Vec<Token>);

/// A page whose blocks can be solved independently by Rustroller's workers.
pub struct BlockPlan<'a> {
    bytes: &'a [u8],
    bounds: Vec<usize>,
    levels: Vec<u64>,
    stores: Vec<OnceLock<Vec<Snapshot>>>,
}

impl<'a> BlockPlan<'a> {
    pub fn new(iterations: NonZeroU64, bytes: &'a [u8], checkpoints: &[u64]) -> Self {
        assert!(u32::try_from(bytes.len()).is_ok(), "page too large for ZIP32");
        let bounds = blocksplitter::boundaries(bytes);
        let mut levels: Vec<_> = checkpoints.iter().copied().filter(|&n| n > 0 && n < iterations.get()).collect();
        levels.sort_unstable();
        levels.dedup();
        levels.push(iterations.get());
        let stores = bounds.windows(2).map(|_| OnceLock::new()).collect();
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

    /// Compare complete streams after the second split and byte padding.
    /// Equal lengths prefer the highest iteration count.
    pub fn encode(&self) -> (Vec<u8>, u64) {
        for i in 0..self.stores.len() {
            self.solve(i);
        }
        let mut best: Option<(Vec<u8>, u64)> = None;
        let mut levels = &self.levels[..];
        while let Some(&level) = levels.first() {
            let mut through = u64::MAX;
            let stores = self.stores.iter().map(|cell| {
                let snapshots = cell.get().unwrap();
                let (end, store) = &snapshots[snapshots.partition_point(|(end, _)| *end < level)];
                through = through.min(*end);
                store.as_slice()
            });
            let stream = deflate::encode(self.bytes, stores);
            // All levels through the first changed block share this stream.
            let next = levels.partition_point(|&n| n <= through);
            if best.as_ref().is_none_or(|(old, _)| stream.len() <= old.len()) {
                best = Some((stream, levels[next - 1]));
            }
            levels = &levels[next..];
        }
        best.unwrap()
    }
}
