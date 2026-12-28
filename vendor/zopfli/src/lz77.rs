// Modified for Rustroller: lazy matching and hash-chain search.
use crate::{symbols::*, util::*};

// Each literal stores its byte in value and has distance zero. A match
// stores its length and a positive distance. Offsets fit a ZIP32 entry.
#[derive(Clone, Copy, Eq, PartialEq)]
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
        // A distance beyond 1024 needs at least nine extra bits.
        self.value - u16::from(self.distance > 1024)
    }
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

// Index every triple once. Positions in a ZIP32 page fit in u32.
// The lazy parse and the optimal parse walk the same links.
pub struct Matches(Vec<u32>);

impl Matches {
    pub fn new(data: &[u8]) -> Self {
        let mut heads = vec![u32::MAX; WINDOW];
        let links = data
            .windows(3)
            .enumerate()
            .map(|(i, triple)| {
                let key = ((triple[0] as usize) << 10 ^ (triple[1] as usize) << 5 ^ triple[2] as usize) & (WINDOW - 1);
                std::mem::replace(&mut heads[key], i as u32)
            })
            .collect();
        Self(links)
    }
}

pub fn greedy(data: &[u8], start: usize, h: &Matches) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut pending: Option<Token> = None;
    let mut pos = start;
    while pos < data.len() {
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
        pos = if selected.distance == 0 { pos + 1 } else { selected.start as usize + selected.value as usize };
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
pub fn longest_match(h: &Matches, data: &[u8], pos: usize, mut sub: Option<&mut [u16]>) -> Token {
    let limit = (data.len() - pos).min(MAX_MATCH);
    let mut best = Token::literal(pos, 0);
    if limit < MIN_MATCH {
        return best;
    }
    let mut prev = pos;
    for _ in 0..MAX_CHAIN_HITS {
        prev = h.0[prev] as usize;
        if prev < pos.saturating_sub(WINDOW) || prev >= pos {
            break;
        }
        let len = (best.value as usize).max(MIN_MATCH - 1);
        if data[pos + len] != data[prev + len] {
            continue;
        }
        let matched = common_prefix(&data[pos..pos + limit], &data[prev..prev + limit]);
        if matched > len {
            let distance = (pos - prev) as u16;
            if let Some(sub) = &mut sub {
                sub[len + 1..=matched].fill(distance);
            }
            best = Token { start: pos as u32, value: matched as u16, distance };
            if matched == limit {
                break;
            }
        }
    }
    best
}
