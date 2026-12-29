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

use deflate::{Block, Decoder, Payload, Writer};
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
    decoder: Arc<Decoder>,
}

impl Checkpoints {
    fn new(prefix: &[u8]) -> Self {
        let mut scores = Vec::new();
        // Keep the first minimum in dynamic bits, independent of the
        // checkpoint selected by the rounded search score.
        let decoder = parses(prefix)
            .into_iter()
            .map(|(level, tokens)| {
                let block = Block::new(prefix, tokens, true);
                scores.push((level, block.bits()));
                block.decoder
            })
            .min_by_key(Decoder::bits)
            .unwrap();
        Self { scores, decoder: Arc::new(decoder) }
    }
}

type Prefixes = Arc<OnceLock<Checkpoints>>;

/// All offsets for the same decoder share its search and final parse.
#[derive(Default)]
pub struct PrefixCache(Mutex<HashMap<Vec<u8>, Prefixes>>);

enum Encoding {
    Whole(Writer),
    Split(Arc<Decoder>, Box<Payload>),
}

pub struct Plan {
    encoding: Encoding,
    /// Checkpoint scores before the final Huffman search, in bytes.
    pub first_size: usize,
    pub size: usize,
    pub selected_iterations: u32,
}

impl PrefixCache {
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
                encoding: Encoding::Whole(block.whole(page)),
                first_size: first.unwrap(),
                size,
                selected_iterations,
            };
        };
        let prefix = &page[..payload.start];
        let cache = Arc::clone(self.0.lock().unwrap().entry(prefix.to_owned()).or_default());
        let checkpoints = cache.get_or_init(|| Checkpoints::new(prefix));
        let tail = payload.bits();
        let size = |bits: u64| (bits + tail).div_ceil(8) as usize;
        let &(level, bits) =
            checkpoints.scores.iter().min_by_key(|&&(level, bits)| (size(bits), std::cmp::Reverse(level))).unwrap();
        Plan {
            encoding: Encoding::Split(Arc::clone(&checkpoints.decoder), Box::new(payload)),
            first_size: size(checkpoints.scores[0].1),
            size: size(bits),
            selected_iterations: level,
        }
    }
}

impl Plan {
    /// Encode the selected page. Final tree fitting can change its size.
    pub fn encode(self, page: &[u8]) -> Vec<u8> {
        match self.encoding {
            Encoding::Whole(writer) => writer.finish(page, None),
            Encoding::Split(decoder, payload) => decoder.encode(page, *payload),
        }
    }
}
