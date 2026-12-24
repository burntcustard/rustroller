// Modified for Rustroller: cumulative counts, lazy matching and hash-chain search.
use crate::{hash::Hash, symbols::*, util::*};

// Each literal stores its byte in value and has distance zero. A match
// stores its length and a positive distance. Offsets fit a ZIP32 entry.
#[derive(Clone, Copy, Eq, PartialEq, Hash)]
pub struct Token {
    pub start: u32,
    pub value: u16,
    pub distance: u16,
}

impl Token {
    pub fn literal(pos: usize, byte: u8) -> Self {
        Self { start: pos as u32, value: u16::from(byte), distance: 0 }
    }

    fn symbol(self) -> u16 {
        if self.distance == 0 { self.value } else { LENGTHS[self.value as usize].0 }
    }

    fn score(self) -> u16 {
        self.value - u16::from(self.distance > 1024)
    }
}

pub fn byte_range(tokens: &[Token]) -> std::ops::Range<usize> {
    let last = tokens.last().unwrap();
    let width = if last.distance == 0 { 1 } else { last.value as usize };
    tokens[0].start as usize..last.start as usize + width
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Histogram {
    pub ll: [usize; LL],
    pub d: [usize; D],
}

impl Histogram {
    pub fn new(tokens: &[Token]) -> Self {
        let mut ll = [0; LL];
        let mut d = [0; D];
        ll[256] = 1; // End of block.
        for &t in tokens {
            ll[t.symbol() as usize] += 1;
            if t.distance != 0 {
                d[dist_symbol(t.distance) as usize] += 1;
            }
        }
        Self { ll, d }
    }
}

// Only the splitter makes enough queries to justify cumulative histograms.
pub fn histograms(tokens: &[Token]) -> impl Fn(usize, usize) -> Histogram + use<> {
    let literals = Prefix::<LL, 128>::new(tokens, Token::symbol);
    let distances = Prefix::<D, 32>::new(tokens, |t| dist_symbol(t.distance));
    move |start, end| {
        let mut ll = literals.range(start, end);
        ll[256] = 1;
        Histogram { ll, d: distances.range(start, end) }
    }
}

struct Prefix<const N: usize, const STRIDE: usize> {
    symbols: Vec<u16>,
    totals: Vec<[usize; N]>,
}

impl<const N: usize, const STRIDE: usize> Prefix<N, STRIDE> {
    fn new(tokens: &[Token], symbol: impl Fn(Token) -> u16) -> Self {
        let symbols: Vec<_> = tokens.iter().copied().map(symbol).collect();
        let mut totals = Vec::with_capacity(1 + tokens.len() / STRIDE);
        let mut counts = [0; N];
        totals.push(counts);
        for chunk in symbols.as_chunks::<STRIDE>().0 {
            for &s in chunk {
                // A literal's distance symbol is u16::MAX.
                if let Some(n) = counts.get_mut(s as usize) {
                    *n += 1;
                }
            }
            totals.push(counts);
        }
        Self { symbols, totals }
    }

    fn range(&self, start: usize, end: usize) -> [usize; N] {
        // Subtract two complete prefixes, then adjust their partial chunks.
        let (a, b) = (start / STRIDE, end / STRIDE);
        let mut out = [0; N];
        let mut from = start;
        if a != b {
            out = self.totals[b];
            if a != 0 {
                for (n, left) in out.iter_mut().zip(&self.totals[a]) {
                    *n -= left;
                }
            }
            for &s in &self.symbols[a * STRIDE..start] {
                if let Some(n) = out.get_mut(s as usize) {
                    *n -= 1;
                }
            }
            from = b * STRIDE;
        }
        for &s in &self.symbols[from..end] {
            if let Some(n) = out.get_mut(s as usize) {
                *n += 1;
            }
        }
        out
    }
}

pub fn greedy(data: &[u8], start: usize, h: &mut Hash) -> Vec<Token> {
    let mut tokens = Vec::new();
    h.reset_for(data, start);
    let mut pending: Option<Token> = None;
    let mut pos = start;
    while pos < data.len() {
        h.update(data, pos);
        let current = longest_match(h, data, pos, None);
        // Postpone a match only if the next one pays for a literal.
        let selected = match pending.take() {
            Some(prev) if current.score() <= prev.score() + 1 => prev,
            prev => {
                if prev.is_some() {
                    tokens.push(Token::literal(pos - 1, data[pos - 1]));
                }
                if current.score() < 3 {
                    Token::literal(pos, data[pos])
                } else if current.value as usize == MAX_MATCH {
                    current
                } else {
                    pending = Some(current);
                    pos += 1;
                    continue;
                }
            }
        };
        tokens.push(selected);
        let next = if selected.distance == 0 { pos + 1 } else { selected.start as usize + selected.value as usize };
        for i in pos + 1..next {
            h.update(data, i);
        }
        pos = next;
    }
    tokens
}

// Look at 16 bytes per iteration, then count matching bytes in the tail.
#[inline(always)]
fn common_prefix(a: &[u8], b: &[u8]) -> usize {
    let mut i = 0;
    while i + 16 <= a.len() {
        let x = u128::from_le_bytes(a[i..i + 16].try_into().unwrap());
        let y = u128::from_le_bytes(b[i..i + 16].try_into().unwrap());
        if x != y {
            return i + (x ^ y).trailing_zeros() as usize / 8;
        }
        i += 16;
    }
    while i < a.len() && a[i] == b[i] {
        i += 1;
    }
    i
}

// The first distance reaching each length is also the nearest one.
// All callers search to the full DEFLATE limit in the current block.
#[inline(always)]
pub fn longest_match(h: &Hash, data: &[u8], pos: usize, mut sub: Option<&mut [u16]>) -> Token {
    let limit = (data.len() - pos).min(MAX_MATCH);
    let mut best = Token::literal(pos, 0);
    if limit < MIN_MATCH {
        return best;
    }
    best.value = 1;
    let mut slot = pos & MASK;
    let run = h.same[slot] as usize;
    let mut dist = 0;
    let mut secondary = false;
    for _ in 0..MAX_CHAIN_HITS {
        dist += h.distance(slot, secondary);
        // At a window boundary an empty head can also mean distance 32768.
        // Only try that candidate if the input has a full window of history.
        if dist > WINDOW || dist > pos {
            break;
        }
        let prev = pos - dist;
        slot = prev & MASK;
        let len = best.value as usize;
        if data[pos + len] == data[prev + len] && data[pos] == data[prev] {
            // At exactly WINDOW the current byte has overwritten the old
            // run length in the ring. Compare the original bytes instead.
            let skip = if run > 2 && dist < WINDOW { run.min(h.same[slot] as usize).min(limit) } else { 0 };
            let matched = skip + common_prefix(&data[pos + skip..pos + limit], &data[prev + skip..prev + limit]);
            if matched > len {
                if let Some(sub) = &mut sub {
                    sub[len + 1..=matched].fill(dist as u16);
                }
                best = Token { start: pos as u32, value: matched as u16, distance: dist as u16 };
                if matched == limit {
                    break;
                }
            }
        }
        // Primary hashes already agree. Check the low run byte before
        // switching chains so the next link still has our secondary hash.
        if best.value as usize >= run && run as u8 == h.same[slot] as u8 {
            secondary = true;
        }
    }
    best
}

#[test]
fn cumulative_counts_agree_with_direct_counting() {
    let tokens: Vec<_> = (0..1017)
        .map(|i| {
            if i % 5 == 0 {
                Token { start: i, value: (i % 256 + 3) as u16, distance: (i * 27 + 1) as u16 }
            } else {
                Token::literal(i as usize, i as u8)
            }
        })
        .collect();
    let histogram = histograms(&tokens);
    for start in 0..=tokens.len() {
        for count in [0, 1, 15, 16, 17, 31, 32, 33, 63, 64, 65, 127, 128, 129, 287, 288, 289, 580, 1024] {
            let end = (start + count).min(tokens.len());
            assert_eq!(histogram(start, end), Histogram::new(&tokens[start..end]));
        }
    }
}
