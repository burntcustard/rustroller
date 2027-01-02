//! Rustroller's in-memory DEFLATE encoder. All terminal states for a
//! decoder share the same Zopfli searches. Each payload has its own tree.

#![forbid(unsafe_code)]

mod deflate;
mod katajainen;
mod lz77;
mod order;
mod squeeze;
mod symbols;
mod tree;
mod util;

pub use deflate::payload_bits as payload;
pub use order::best_order;

use deflate::{Block, Payload, Writer};
use lz77::Token;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
};

// Four independent starts share a budget of 96 iterations. The seeds were
// selected by comparing complete game ZIPs, including intermediate pages.
pub const STEP: u32 = 24;
const SEEDS: [u32; 4] = [2, 83, 160, 39];
pub const ITERATIONS: u32 = STEP * SEEDS.len() as u32;

/// One shortest-path parse for early comparisons. Skip the payload writer.
pub fn estimate(page: &[u8]) -> usize {
    assert!(u32::try_from(page.len()).is_ok(), "page too large for ZIP32");
    let payload = Payload::new(page);
    let prefix = payload.as_ref().map_or(page, |p| &page[..p.start]);
    let tokens = squeeze::optimal(prefix, 1);
    let bits = Block::new(prefix, tokens, false).bits();
    (bits + payload.as_ref().map_or(0, Payload::bits)).div_ceil(8) as usize
}

// Refine each distinct parse once. The payload determines how many
// bits of padding are required and which levels tie after rounding.
fn parses(decoder: &[u8]) -> Vec<(u32, Vec<Token>)> {
    let mut parses = Vec::new();
    for (i, tokens) in squeeze::searches(decoder, STEP, SEEDS).into_iter().enumerate() {
        let level = STEP * (i as u32 + 1);
        // Refine identical parses once. Keep the first entry in place
        // for reporting, but label it with its latest matching level.
        if let Some((n, _)) = parses.iter_mut().find(|(_, t)| t == &tokens) {
            *n = level;
        } else {
            parses.push((level, tokens));
        }
    }
    parses
}

struct Checkpoints {
    scores: Vec<(u32, u64)>,
    prefix: Writer,
}

impl Checkpoints {
    fn new(prefix: &[u8], fit: bool) -> Self {
        let mut blocks = Vec::new();
        let mut scores = Vec::new();
        for (level, tokens) in parses(prefix) {
            let block = Block::new(prefix, tokens, true);
            scores.push((level, block.bits()));
            blocks.push(block);
        }

        // Fit the cheapest dynamic parse once per decoder. A stored or
        // fixed block can still beat it, even after fitting.
        if fit {
            let best = blocks.iter_mut().min_by_key(|b| b.decoder.bits()).unwrap();
            best.decoder.fit(prefix.len());
        }
        let block = blocks.into_iter().min_by_key(Block::bits).unwrap();
        Self { scores, prefix: block.write(prefix, false) }
    }
}

type Prefixes = Arc<OnceLock<Checkpoints>>;

/// Offsets share the finished decoder block, including any pending bits.
/// Pages on opposite sides of the tree fitting limit need distinct blocks.
#[derive(Default)]
pub struct PrefixCache(Mutex<HashMap<(Vec<u8>, bool), Prefixes>>);

pub struct Plan {
    prefix: Writer,
    payload: Option<Payload>,
    /// Size at the first checkpoint, before final decoder fitting.
    pub first_size: usize,
    /// Exact encoded size in bytes, including final padding.
    pub size: usize,
    pub selected_iterations: u32,
}

impl PrefixCache {
    /// A rebuild already knows its decoder before the payload is ready.
    /// Plan still checks the split and the fitting limit on the complete page.
    pub fn prepare(&self, prefix: &[u8]) {
        if !prefix.is_empty() && prefix.len() <= 131_072 {
            let checkpoints = self.entry(prefix, true);
            checkpoints.get_or_init(|| Checkpoints::new(prefix, true));
        }
    }

    fn entry(&self, prefix: &[u8], fit: bool) -> Prefixes {
        let key = (prefix.to_owned(), fit);
        Arc::clone(self.0.lock().unwrap().entry(key).or_default())
    }

    pub fn plan(&self, page: &[u8]) -> Plan {
        assert!(u32::try_from(page.len()).is_ok(), "page too large for ZIP32");
        let Some(payload) = Payload::new(page) else {
            let mut first = None;
            let (selected_iterations, size, block) = parses(page)
                .into_iter()
                .map(|(level, tokens)| {
                    let block = Block::new(page, tokens, false);
                    let size = block.bits().div_ceil(8) as usize;
                    first.get_or_insert(size);
                    (level, size, block)
                })
                .min_by_key(|(level, size, _)| (*size, std::cmp::Reverse(*level)))
                .unwrap();
            return Plan {
                prefix: block.write(page, true),
                payload: None,
                first_size: first.unwrap(),
                size,
                selected_iterations,
            };
        };
        let prefix = &page[..payload.start];
        let fit = page.len() <= 131_072;
        let cache = self.entry(prefix, fit);
        let checkpoints = cache.get_or_init(|| Checkpoints::new(prefix, fit));
        let tail = payload.bits();
        let size = |bits: u64| (bits + tail).div_ceil(8) as usize;
        // Report the original checkpoint separately from the fitted size.
        let &(level, _) =
            checkpoints.scores.iter().min_by_key(|&&(level, bits)| (size(bits), std::cmp::Reverse(level))).unwrap();
        Plan {
            prefix: checkpoints.prefix.clone(),
            payload: Some(payload),
            first_size: size(checkpoints.scores[0].1),
            size: size(checkpoints.prefix.bits()),
            selected_iterations: level,
        }
    }
}

impl Plan {
    /// Emit the exact blocks priced by PrefixCache::plan.
    pub fn encode(self, page: &[u8]) -> Vec<u8> {
        let stream = self.prefix.finish(page, self.payload.as_ref());
        debug_assert_eq!(stream.len(), self.size);
        stream
    }
}
