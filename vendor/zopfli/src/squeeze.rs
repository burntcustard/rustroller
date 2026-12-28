// Modified for Rustroller: reuse match graphs across iterations.
//! Iterative shortest-path LZ77 parsing with fractional entropy costs.

use crate::{
    deflate::{FIXED_D, FIXED_LL, dynamic_bits},
    lz77::{Histogram, Matches, Token, greedy, longest_match},
    symbols::*,
    util::{D, LL, MAX_MATCH as MAX},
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

fn entropy<const N: usize>(counts: &[usize; N]) -> [f64; N] {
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

pub fn fixed(data: &[u8], start: usize) -> Vec<Token> {
    with_lengths(data, start, &FIXED_LL, &FIXED_D)
}

pub fn with_lengths(data: &[u8], start: usize, ll: &[u32; LL], d: &[u32; D]) -> Vec<Token> {
    // Give absent symbols the longest literal price from tree refinement.
    // The writer builds a fresh tree for any changed parse.
    let price = |bits| if bits == 0 { 9. } else { f64::from(bits) };
    let costs = Costs { ll: ll.map(price), d: d.map(price) };
    let mut path = Vec::new();
    let matches = Matches::new(data);
    let Some(mut graph) = Graph::build(data, start, &matches) else {
        return greedy(data, start, &matches);
    };
    graph.solve(&data[start..], &costs, &mut path);
    let mut tokens = Vec::new();
    materialize(data, start, path.into_iter().rev(), &mut tokens);
    tokens
}

const NO_EDGE: u32 = u32::MAX;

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
    // Bound the graph on repetitive inputs. A lazy parse is sufficient
    // when the input is too dense to store all lengths economically.
    fn build(data: &[u8], start: usize, matches: &Matches) -> Option<Self> {
        let size = data.len() - start;
        let mut edges = Vec::new();
        let mut counts = Vec::with_capacity(size);
        let mut sub = [0; MAX + 1];
        for i in start..data.len() {
            let len = longest_match(matches, data, i, Some(&mut sub)).value;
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
            if edges.len() > size.saturating_mul(8).min(NO_EDGE as usize - MAX) {
                return None;
            }
        }
        Some(Self { edges, counts, best: vec![(f32::INFINITY, NO_EDGE); size + 1] })
    }

    fn solve(&mut self, bytes: &[u8], costs: &Costs, path: &mut Vec<Token>) {
        let mut index = 0;
        let mut here = 0f64;
        let mut prev = NO_EDGE;
        let mut j = 0;
        while j < bytes.len() {
            let count = self.counts[j] as usize;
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
            // Each destination is consumed once, so reset its slot here.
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

pub fn optimal(data: &[u8], iterations: u32) -> Vec<Token> {
    let [tokens] = searches(data, iterations, [crate::SEEDS[0]]);
    tokens
}

// The match graph, starting prices and literal counts are independent of the seed.
pub fn searches<const N: usize>(data: &[u8], iterations: u32, seeds: [u32; N]) -> [Vec<Token>; N] {
    let matches = Matches::new(data);
    let initial = greedy(data, 0, &matches);
    let Some(mut graph) = Graph::build(data, 0, &matches).filter(|g| !g.edges.is_empty()) else {
        return seeds.map(|_| initial.clone());
    };
    let start = Histogram::new(&initial);
    let mut path = Vec::new();
    let mut literals = [0; LL];
    literals[256] = 1;
    if iterations > 1 {
        for &b in data {
            literals[b as usize] += 1;
        }
    }
    seeds.map(|seed| {
        let mut best = Vec::with_capacity(initial.len());
        let mut stats = start;
        let mut best_stats = start;
        let mut best_cost = u64::MAX;
        let mut last_cost = 0;
        let mut previous = None;
        let mut random = (1, seed);
        let mut randomized = false;
        let mut i = 0;
        while i < iterations {
            i += 1;
            let costs = Costs { ll: entropy(&stats.ll), d: entropy(&stats.d) };
            path.clear();
            graph.solve(data, &costs, &mut path);
            if iterations == 1 {
                materialize(data, 0, path.iter().rev().copied(), &mut best);
                return best;
            }
            // Replace matched spans in the literal histogram instead of emitting
            // a full LZ77 store for every unsuccessful iteration.
            let mut next = Histogram { ll: literals, d: [0; D] };
            for m in &path {
                let pos = m.start as usize;
                for &b in &data[pos..pos + m.value as usize] {
                    next.ll[b as usize] -= 1;
                }
                next.ll[length_symbol(m.value as usize)] += 1;
                next.d[dist_symbol(m.distance) as usize] += 1;
            }
            let cost = if previous.as_ref() == Some(&next) { last_cost } else { dynamic_bits(&next) };
            if cost < best_cost {
                materialize(data, 0, path.iter().rev().copied(), &mut best);
                best_cost = cost;
                best_stats = stats;
            }
            previous = Some(next);
            // The first perturbation happens after seven passes. Once prices
            // stop changing, skip straight to it without solving the same path.
            if (!randomized && next == stats) || (i >= 7 && cost == last_cost) {
                i = i.max(7);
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
    })
}
