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

use deflate::{Payload, Writer};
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
    let bits = Writer::prefix(prefix, &tokens, payload.is_none(), false).bits();
    (bits + payload.as_ref().map_or(0, Payload::bits)).div_ceil(8) as usize
}

// Refine each distinct parse once. The payload determines how many
// bits of padding are required and which levels tie after rounding.
fn blocks(decoder: &[u8], last: bool) -> Vec<(u32, Writer)> {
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
    parses.into_iter().map(|(level, t)| (level, Writer::prefix(decoder, &t, last, true))).collect()
}

type Prefixes = Arc<OnceLock<Vec<(u32, Writer)>>>;

/// Each offset has its own payload, but shares the complete decoder block,
/// including its pending bits. Only the end of the page is byte-aligned.
#[derive(Default)]
pub struct PrefixCache(Mutex<HashMap<Vec<u8>, Prefixes>>);

pub struct Plan {
    prefix: Writer,
    payload: Option<Payload>,
    pub first_size: usize,
    pub size: usize,
    pub selected_iterations: u32,
}

impl PrefixCache {
    pub fn plan(&self, page: &[u8]) -> Plan {
        assert!(u32::try_from(page.len()).is_ok(), "page too large for ZIP32");
        let payload = Payload::new(page);
        let decoder = payload.as_ref().map_or(page, |p| &page[..p.start]);
        let cache = if payload.is_some() {
            Arc::clone(self.0.lock().unwrap().entry(decoder.to_owned()).or_default())
        } else {
            Prefixes::default()
        };
        let prefixes = cache.get_or_init(|| blocks(decoder, payload.is_none()));
        let tail = payload.as_ref().map_or(0, Payload::bits);
        let size = |prefix: &Writer| (prefix.bits() + tail).div_ceil(8) as usize;
        let (level, prefix) = prefixes.iter().min_by_key(|(level, w)| (size(w), std::cmp::Reverse(*level))).unwrap();
        Plan {
            prefix: prefix.clone(),
            payload,
            first_size: size(&prefixes[0].1),
            size: size(prefix),
            selected_iterations: *level,
        }
    }
}

impl Plan {
    /// Emit the stream using the original page passed to PrefixCache::plan.
    pub fn encode(self, page: &[u8]) -> Vec<u8> {
        let stream = self.prefix.finish(page, self.payload.as_ref());
        debug_assert_eq!(stream.len(), self.size);
        stream
    }
}
