// Modified for Rustroller: reuse match graphs and retain parses at checkpoints.
//! Iterative shortest-path LZ77 parsing with fractional entropy costs.

use crate::{
    cache::MatchCache,
    deflate::{FIXED_D, FIXED_LL, dynamic_bits},
    hash::Hash,
    lz77::{Histogram, Token, greedy, longest_match},
    symbols::*,
    util::{D, LL, MASK, MAX_MATCH as MAX},
};
use std::sync::LazyLock;

impl Histogram {
    fn blend(&mut self, previous: &Self) {
        for (n, old) in self.ll.iter_mut().chain(&mut self.d).zip(previous.ll.iter().chain(&previous.d)) {
            *n += old >> 1;
        }
    }

    fn randomize(&mut self, (w, z): &mut (u32, u32)) {
        // Marsaglia multiply-with-carry. Keep the original draw order.
        let mut next = || {
            *z = 36969 * (*z & 65535) + (*z >> 16);
            *w = 18000 * (*w & 65535) + (*w >> 16);
            (*z << 16).wrapping_add(*w)
        };
        for counts in [&mut self.ll[..], &mut self.d[..]] {
            for i in 0..counts.len() {
                if (next() >> 4).is_multiple_of(3) {
                    counts[i] = counts[next() as usize % counts.len()];
                }
            }
        }
        self.ll[256] = 1;
    }
}

pub(crate) fn entropy<const N: usize>(counts: &[usize; N]) -> [f64; N] {
    // Charge an unseen symbol as if it had appeared once.
    static LOGS: LazyLock<[f64; 1024]> = LazyLock::new(|| std::array::from_fn(|i| (i.max(1) as f64).log2()));
    let logs = &*LOGS;
    let total = counts.iter().sum::<usize>();
    let scale = (if total == 0 { N } else { total } as f64).log2();
    counts.map(|n| scale - logs.get(n).copied().unwrap_or_else(|| (n as f64).log2()))
}

struct Costs {
    ll: [f64; LL],
    d: [f64; D],
}

impl Costs {
    fn match_cost(&self, ll: usize, d: usize) -> f64 {
        let extra = length_symbol_extra_bits(ll) + dist_symbol_extra_bits(d);
        f64::from(extra) + self.ll[ll] + self.d[d]
    }

    fn lower_bound(&self) -> f64 {
        // Every length or distance with the same symbol has the same cost.
        // Positive costs sort in the same order as their bit patterns.
        let ll = (257..286).min_by_key(|&i| self.match_cost(i, 0).to_bits()).unwrap();
        let d = (0..30).min_by_key(|&i| self.match_cost(257, i).to_bits()).unwrap();
        self.match_cost(ll, d)
    }
}

// Fill the gaps between matches in stream order, converting block-relative
// offsets to absolute page positions once.
pub(crate) fn materialize(data: &[u8], start: usize, path: impl IntoIterator<Item = Token>, store: &mut Vec<Token>) {
    store.clear();
    let mut pos = start;
    for item in path {
        let at = start + item.start as usize;
        store.extend((pos..at).map(|i| Token::literal(i, data[i])));
        store.push(Token { start: at as u32, ..item });
        pos = at + item.value as usize;
    }
    store.extend((pos..data.len()).map(|i| Token::literal(i, data[i])));
}

// For one-shot encodes and dense or large blocks, enumerate outgoing matches
// on demand. Remember the winning distance alongside the length, so tracing
// the path doesn't require a second hash pass.
fn parse(
    data: &[u8],
    start: usize,
    hash: &mut Hash,
    mut cache: Option<&mut MatchCache>,
    costs: &Costs,
    path: &mut Vec<Token>,
) {
    let size = data.len() - start;
    hash.reset_for(data, start);
    let mut best = vec![(f32::INFINITY, 1u16, 0u16); size + 1];
    best[0].0 = 0.;
    let mut sub = [0; MAX + 1];
    let lower = costs.lower_bound();
    // Long periodic runs often have one distance for all but the short
    // matches. Keep their prices until the distance symbol changes.
    const FIRST: usize = 16;
    let mut prices = [0.; MAX];
    let mut priced = usize::MAX;
    let mut floor = f64::INFINITY;
    let mut ceiling = f32::INFINITY;
    let mut i = start;
    while i < data.len() {
        hash.update(data, i);
        // Match the original long-run shortcut, including its f32 addition.
        if hash.same[i & MASK] as usize > 2 * MAX
            && i > start + MAX + 1
            && i + 2 * MAX + 1 < data.len()
            && hash.same[(i - MAX) & MASK] as usize > MAX
        {
            ceiling = f32::INFINITY;
            let step = costs.match_cost(285, 0) as f32;
            for _ in 0..MAX {
                let j = i - start;
                best[j + MAX] = (best[j].0 + step, MAX as u16, 1);
                i += 1;
                hash.update(data, i);
            }
        }
        let len = if let Some(c) = &mut cache {
            c.lookup(hash, data, i, &mut sub)
        } else {
            longest_match(hash, data, i, Some(&mut sub)).value
        };
        let j = i - start;
        let here = f64::from(best[j].0);
        let literal = here + costs.ll[data[i] as usize];
        if literal < f64::from(best[j + 1].0) {
            best[j + 1] = (literal as f32, 1, 0);
        }
        let mut end = len as usize;
        // Distances never decrease with length, so equal endpoints cover
        // the whole interval. The maximum length has its own cheap symbol.
        if end == MAX && sub[FIRST] == sub[MAX] {
            let dist = sub[MAX];
            let d = dist_symbol(dist) as usize;
            if d != priced {
                priced = d;
                floor = f64::INFINITY;
                for (k, price) in prices.iter_mut().enumerate().skip(FIRST) {
                    *price = costs.match_cost(length_symbol(k), d);
                    floor = floor.min(*price);
                }
            }
            // All but the new endpoint overlap the preceding window. If
            // its highest stored cost beats even our cheapest step, none
            // can improve. Otherwise use the usual strict comparison.
            if here + floor < f64::from(ceiling) {
                ceiling = 0.;
                for (k, target) in best[j..j + MAX].iter_mut().enumerate().skip(FIRST) {
                    let cost = here + prices[k];
                    if cost < f64::from(target.0) {
                        *target = (cost as f32, k as u16, dist);
                    }
                    ceiling = ceiling.max(target.0);
                }
            }
            let cost = (here + costs.match_cost(285, d)) as f32;
            best[j + MAX] = (cost, MAX as u16, dist);
            ceiling = ceiling.max(cost);
            end = FIRST - 1;
        } else {
            ceiling = f32::INFINITY;
        }
        for (k, &dist) in sub.iter().enumerate().take(end + 1).skip(3) {
            let target = &mut best[j + k];
            if f64::from(target.0) <= here + lower {
                continue;
            }
            let cost = here + costs.match_cost(length_symbol(k), dist_symbol(dist) as usize);
            if cost < f64::from(target.0) {
                *target = (cost as f32, k as u16, dist);
            }
        }
        i += 1;
    }
    let mut pos = size;
    while pos > 0 {
        let (_, length, distance) = best[pos];
        pos -= length as usize;
        if distance > 0 {
            path.push(Token { start: pos as u32, value: length, distance });
        }
    }
}

pub fn fixed(data: &[u8], start: usize) -> Vec<Token> {
    with_lengths(data, start, &FIXED_LL, &FIXED_D)
}

pub fn with_lengths(data: &[u8], start: usize, ll: &[u32; LL], d: &[u32; D]) -> Vec<Token> {
    // Give absent symbols the longest literal price from tree refinement.
    // The writer builds a fresh tree for any changed parse.
    let price = |bits| if bits == 0 { 9. } else { f64::from(bits) };
    let costs = Costs { ll: ll.map(price), d: d.map(price) };
    let mut path = Vec::new();
    parse(data, start, &mut Hash::new(), None, &costs, &mut path);
    let mut tokens = Vec::new();
    materialize(data, start, path.into_iter().rev(), &mut tokens);
    tokens
}

const NO_EDGE: u32 = u32::MAX;
const RUN_TAG: u16 = 512;

struct Edge {
    item: Token,
    ll: u16,
    d: u8,
    extra: u8,
    prev: u32,
}

struct Graph {
    edges: Vec<Edge>,
    counts: Vec<u16>,
    // Cheapest arrival at each byte and the edge that reached it.
    best: Vec<(f32, u32)>,
}

impl Graph {
    // Reuse matches across iterations. Large or dense blocks keep the
    // on-demand parser, including its special handling of long repetitions.
    fn build(data: &[u8], start: usize, hash: &mut Hash) -> Option<Self> {
        let size = data.len() - start;
        if size == 0 || size > 65_536 {
            return None;
        }
        hash.reset_for(data, start);
        let mut edges = Vec::new();
        let mut counts = Vec::with_capacity(size);
        let mut sub = [0; MAX + 1];
        for i in start..data.len() {
            hash.update(data, i);
            if hash.same[i & MASK] as usize > 2 * MAX {
                return None;
            }
            let len = longest_match(hash, data, i, Some(&mut sub)).value;
            counts.push(len.saturating_sub(2));
            for (k, &distance) in sub.iter().enumerate().take(len as usize + 1).skip(3) {
                let (ll, extra, _) = LENGTHS[k];
                let d = dist_symbol(distance) as u8;
                edges.push(Edge {
                    item: Token { start: (i - start) as u32, value: k as u16, distance },
                    ll,
                    d,
                    extra: extra + dist_symbol_extra_bits(d as usize) as u8,
                    prev: NO_EDGE,
                });
            }
            if edges.len() > size * 4 + 1024 {
                return None;
            }
        }
        // Edges are in source order. Only gaps outside every match can
        // be skipped, even when several matches overlap.
        if size >= 2048 && edges.len() < size / 5 {
            let mut end = 0;
            for edge in &edges {
                let i = edge.item.start as usize;
                if i > end {
                    Self::mark_gap(&mut counts[end..i]);
                }
                end = end.max(i + edge.item.value as usize);
            }
            Self::mark_gap(&mut counts[end..]);
        }
        Some(Self { edges, counts, best: vec![(f32::INFINITY, NO_EDGE); size + 1] })
    }

    fn mark_gap(gap: &mut [u16]) {
        for run in gap.chunks_mut((u16::MAX - RUN_TAG) as usize) {
            run[0] = RUN_TAG + run.len() as u16;
        }
    }

    fn solve(&mut self, bytes: &[u8], costs: &Costs, path: &mut Vec<Token>) {
        let mut index = 0;
        let mut here = 0f64;
        let mut prev = NO_EDGE;
        let mut j = 0;
        while j < bytes.len() {
            let count = self.counts[j] as usize;
            if count >= RUN_TAG as usize {
                // All paths meet before the gap, and no edge crosses it.
                // Discard the common cost to keep precision for later ties.
                here = 0.;
                j += count - RUN_TAG as usize;
                continue;
            }
            if count > 0 {
                // Edges cover consecutive lengths from 3 up. Their precomputed
                // symbols make direct pricing cheaper than checking a lower bound.
                let slots = &mut self.best[j + 3..j + 3 + count];
                for (edge, slot) in self.edges[index..index + count].iter_mut().zip(slots) {
                    let step = f64::from(edge.extra) + costs.ll[edge.ll as usize] + costs.d[edge.d as usize];
                    let candidate = step + here;
                    if candidate < f64::from(slot.0) {
                        *slot = (candidate as f32, index as u32);
                        edge.prev = prev;
                    }
                    index += 1;
                }
            }
            // Compare in f64 but round after each accepted step. Equal costs
            // favor the earlier match over the incoming literal.
            let literal = here + costs.ll[bytes[j] as usize];
            // Each destination is consumed once. Folded runs have no incoming
            // matches, so we can reset slots here instead of filling the table.
            let (pending, back) = std::mem::replace(&mut self.best[j + 1], (f32::INFINITY, NO_EDGE));
            if literal < f64::from(pending) {
                here = f64::from(literal as f32);
            } else {
                here = f64::from(pending);
                prev = back;
            }
            j += 1;
        }
        while prev != NO_EDGE {
            let edge = &self.edges[prev as usize];
            path.push(edge.item);
            prev = edge.prev;
        }
    }
}

#[test]
fn sparse_runs_preserve_overlapping_matches() {
    // Consecutive big-endian words give distinct triples. Copy runs near
    // each end to leave a gap too long to fit in a single run marker.
    let mut data: Vec<_> = (0..32768u16).flat_map(u16::to_be_bytes).collect();
    data.copy_within(16..48, 64);
    data.copy_within(64000..64048, 65450);
    let mut hash = Hash::new();
    let mut graph = Graph::build(&data, 0, &mut hash).unwrap();
    assert!(graph.counts.contains(&u16::MAX));

    // Integer prices have no rounding ties from the common prefix.
    let costs = Costs { ll: FIXED_LL.map(f64::from), d: FIXED_D.map(f64::from) };
    let mut path = Vec::new();
    graph.solve(&data, &costs, &mut path);
    let mut expected = Vec::new();
    parse(&data, 0, &mut hash, None, &costs, &mut expected);
    assert!(!path.is_empty() && path == expected);
}

pub fn optimal(
    data: &[u8],
    start: usize,
    iterations: u64,
    seed: usize,
    mut before_improvement: impl FnMut(u64, &mut Vec<Token>),
) -> Vec<Token> {
    let bytes = &data[start..];
    let mut hash = Hash::new();
    let mut best = greedy(data, start, &mut hash);
    let mut stats = Histogram::new(&best);
    let mut best_stats = stats;
    let mut best_cost = u64::MAX;
    let mut last_cost = 0;
    let mut previous = None;
    let mut random = (1, 2 + seed as u32);
    let mut randomized = false;
    let mut graph = if iterations > 1 { Graph::build(data, start, &mut hash) } else { None };
    if graph.as_ref().is_some_and(|g| g.edges.is_empty()) {
        return best; // Only literals. No iterations can change the greedy parse.
    }
    let mut cache = (iterations > 1 && graph.is_none()).then(|| MatchCache::new(start, data.len()));
    let mut path = Vec::new();
    let mut literals = [0; LL];
    literals[256] = 1;
    if iterations > 1 {
        for &b in bytes {
            literals[b as usize] += 1;
        }
    }
    for i in 0..iterations {
        let costs = Costs { ll: entropy(&stats.ll), d: entropy(&stats.d) };
        path.clear();
        if let Some(g) = &mut graph {
            g.solve(bytes, &costs, &mut path);
        } else {
            parse(data, start, &mut hash, cache.as_mut(), &costs, &mut path);
            if iterations == 1 {
                // There is no other candidate to score against.
                materialize(data, start, path.into_iter().rev(), &mut best);
                return best;
            }
        }
        // Replace matched spans in the literal histogram instead of emitting
        // a full LZ77 store for every unsuccessful iteration.
        let mut next = Histogram { ll: literals, d: [0; D] };
        for m in &path {
            let pos = m.start as usize;
            for &b in &bytes[pos..pos + m.value as usize] {
                next.ll[b as usize] -= 1;
            }
            next.ll[length_symbol(m.value as usize)] += 1;
            next.d[dist_symbol(m.distance) as usize] += 1;
        }
        let cost = if previous.as_ref() == Some(&next) { last_cost } else { dynamic_bits(&next) };
        if cost < best_cost {
            before_improvement(i, &mut best);
            materialize(data, start, path.iter().rev().copied(), &mut best);
            best_cost = cost;
            best_stats = stats;
        }
        previous = Some(next);
        if i > 5 && cost == last_cost {
            stats = best_stats;
            stats.randomize(&mut random);
            randomized = true;
        } else {
            if randomized {
                next.blend(&stats);
            }
            stats = next;
        }
        last_cost = cost;
    }
    best
}
