// Modified for Rustroller's fixed five-block limit and in-memory input.
use crate::{
    deflate::{HeaderCache, estimate_end},
    hash::Hash,
    lz77::{Token, greedy, histograms},
};

// Narrow to the best of nine samples until a round fails to match the previous estimate.
fn sample(mut start: usize, mut end: usize, mut cost: impl FnMut(usize) -> u64) -> (u64, usize) {
    let mut candidate = |i| (cost(i), i);
    let mut best = (u64::MAX, start);
    while end - start > 9 {
        let step = (end - start) / 10;
        let (bits, pos) = (1..=9).map(|i| candidate(start + i * step)).min().unwrap();
        if bits > best.0 {
            break;
        }
        best = (bits, pos);
        if pos != start + 9 * step {
            end = pos + step;
        }
        start = pos - step;
    }
    best
}

// Return internal split points in token coordinates.
pub fn split(store: &[Token], shared: Option<&crate::PrefixCache>) -> Vec<usize> {
    if store.len() < 10 {
        return Vec::new();
    }
    const SMALL_PAGE: usize = 1024;
    let histogram = histograms(store);
    let mut cache = HeaderCache::default();
    // Score ranges independently until we have a complete sequence of blocks.
    let mut score = |a, b| estimate_end(0, &store[a..b], &histogram(a, b), store.len(), Some(&mut cache));
    let mut points = Vec::new();
    let mut done = Vec::new();
    let (mut start, mut end) = (0, store.len());
    while end - start >= 10 && points.len() < 4 {
        let mut decide = || {
            let unsplit = score(start, end);
            let mut cost = |i| score(start, i) + score(i, end);
            let len = end - start;
            let (bits, pos) = if len > SMALL_PAGE {
                sample(start + 1, end, cost)
            } else {
                // The decoder left after splitting off the rANS payload rarely
                // needs another split. Screen medium ranges before trying
                // every token boundary. Still refine promising splits exactly.
                if len > 256 && store.len() > SMALL_PAGE && sample(start + 1, end, &mut cost).0 > unsplit {
                    return None;
                }
                (start + 1..end).map(|i| (cost(i), i)).min().unwrap()
            };
            (pos != start + 1 && bits <= unsplit).then_some(pos)
        };
        // Reuse a split only when both the search strategy and fixed-code
        // policy agree and every token in the prefix is identical.
        let pos = match shared {
            Some(cache) if start == 0 && end <= SMALL_PAGE && store.len() > SMALL_PAGE => {
                let cell = crate::shared(&cache.splits, &store[..end]);
                *cell.get_or_init(decide)
            }
            _ => decide(),
        };
        if let Some(pos) = pos {
            points.push(pos);
            points.sort_unstable();
        } else {
            done.push(start);
        }

        // Match upstream's search bounds: after the first attempt the
        // trailing range ends at size - 1. Earlier blocks win equal lengths.
        let mut last = 0;
        start = 0;
        end = 0;
        for limit in points.iter().copied().chain([store.len() - 1]) {
            if limit - last > end - start && !done.contains(&last) {
                (start, end) = (last, limit);
            }
            last = limit;
        }
    }
    points
}

// The first split uses a cheap lazy parse, then we optimize each interval.
pub fn boundaries(bytes: &[u8], shared: Option<&crate::PrefixCache>) -> Vec<usize> {
    let store = greedy(bytes, 0, &mut Hash::new());
    let mut bounds = vec![0];
    bounds.extend(split(&store, shared).into_iter().map(|i| store[i].start as usize));
    bounds.push(bytes.len());
    bounds
}
