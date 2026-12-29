// Modified for Rustroller to score directly from counts and write whole codes into memory.
use crate::{
    katajainen::{cl_cost, lengths},
    lz77::{Histogram, Token},
    squeeze,
    symbols::*,
    tree::{Code, codes},
    util::{D, LL, WINDOW},
};
use std::sync::OnceLock;

mod lite;

const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
pub const FIXED_D: [u32; 32] = [5; 32];
pub const FIXED_LL: [u32; 288] = {
    let mut table = [8; 288];
    let mut i = 144;
    while i < 280 {
        table[i] = if i < 256 { 9 } else { 7 };
        i += 1;
    }
    table
};

// Smooth similar frequencies to make the tree cheaper to encode. Keep the
// original heuristic's treatment of the final run and of trailing zeroes.
fn smooth(counts: &mut [usize]) {
    let Some(end) = counts.iter().rposition(|&n| n != 0).map(|i| i + 1) else {
        return;
    };
    let mut keep = [false; 288];
    let mut start = 0;
    for i in 1..end {
        if counts[i] != counts[start] {
            let threshold = if counts[start] == 0 { 5 } else { 7 };
            if i - start >= threshold {
                keep[start..i].fill(true);
            }
            start = i;
        }
    }
    let mut limit = counts[0];
    let (mut sum, mut start) = (0, 0);
    for i in 0..=end {
        if i == end || keep[i] || counts[i].abs_diff(limit) >= 4 {
            let n = i - start;
            if n >= 4 || (n >= 3 && sum == 0) {
                let mean = if sum == 0 { 0 } else { ((sum + n / 2) / n).max(1) };
                counts[start..i].fill(mean);
            }
            if i == end {
                break;
            }
            start = i;
            sum = 0;
            limit = if i + 4 <= end { (counts[i..i + 4].iter().sum::<usize>() + 2) / 4 } else { counts[i] };
        }
        sum += counts[i];
    }
}

// Trim unused codes, then treat both alphabets as a single stream of lengths.
fn combined(ll: &[u32], d: &[u32]) -> ([u32; 316], usize, usize) {
    let nl = ll[..286].iter().rposition(|&v| v != 0).unwrap_or(256).max(256) + 1;
    let nd = d[..30].iter().rposition(|&v| v != 0).unwrap_or(0) + 1;
    let mut values = [0; 316];
    values[..nl].copy_from_slice(&ll[..nl]);
    values[nl..nl + nd].copy_from_slice(&d[..nd]);
    (values, nl, nd)
}

fn alphabet_size(counts: &[usize; 19]) -> usize {
    ORDER.iter().rposition(|&s| counts[s] != 0).map_or(4, |i| (i + 1).max(4))
}

// Use code 18 for long zero runs, then optionally code 17 for shorter
// ones. Code 16 repeats the preceding literal, which can itself be zero.
// Share the same run boundaries when pricing, refining and writing a tree.
fn header_runs(values: &[u32], short_zeros: bool, mut push: impl FnMut(usize, u32, u32)) -> [usize; 19] {
    let mut counts = [0; 19];
    for run in values.chunk_by(|a, b| a == b) {
        let symbol = run[0] as usize;
        let mut n = run.len();
        if symbol == 0 {
            while n >= 11 {
                let len = n.min(138);
                counts[18] += 1;
                push(18, (len - 11) as u32, 7);
                n -= len;
            }
            if short_zeros && n >= 3 {
                counts[17] += 1;
                push(17, (n - 3) as u32, 3);
                continue;
            }
        }
        if n >= 4 {
            counts[symbol] += 1;
            push(symbol, 0, 0);
            n -= 1;
            while n >= 3 {
                // Five plus three avoids two trailing literals.
                let len = if n == 8 { 5 } else { n.min(6) };
                counts[16] += 1;
                push(16, (len - 3) as u32, 2);
                n -= len;
            }
        }
        counts[symbol] += n;
        for _ in 0..n {
            push(symbol, 0, 0);
        }
    }
    counts
}

fn best_tree(ll: &[u32], d: &[u32]) -> (u64, bool) {
    let (values, nl, nd) = combined(ll, d);
    [false, true]
        .map(|short_zeros| {
            let counts = header_runs(&values[..nl + nd], short_zeros, |_, _, _| {});
            let ncl = alphabet_size(&counts);
            let size = 14 + 3 * ncl + 2 * counts[16] + 3 * counts[17] + 7 * counts[18] + cl_cost(&counts);
            (size as u64, short_zeros)
        })
        .into_iter()
        .min()
        .unwrap()
}

#[derive(Clone)]
struct Tree {
    bits: u64,
    ll: [u32; LL],
    d: [u32; D],
    short_zeros: bool,
}

// Retain at least two distance codes for older decoders.
fn distance_lengths(d: &[usize; D]) -> [u32; D] {
    let mut bits = lengths(d, 15);
    match bits[..30].iter().filter(|&&v| v > 0).count() {
        0 => bits[..2].fill(1),
        1 => {
            let i = usize::from(bits[0] != 0);
            bits[i] = 1;
        }
        _ => {}
    }
    bits
}

// A ZIP32 entry has at most u32::MAX occurrences of any symbol. Widen
// the product to count bits while keeping the multiply SIMD-friendly.
fn symbol_bits(count: usize, bits: u32) -> u64 {
    debug_assert!(u32::try_from(count).is_ok());
    u64::from(count as u32) * u64::from(bits)
}

fn extra_bits(Histogram { ll, d }: &Histogram) -> u64 {
    let mut bits = 0;
    for (i, &n) in ll.iter().enumerate().take(286).skip(257) {
        bits += symbol_bits(n, length_symbol_extra_bits(i));
    }
    for (i, &n) in d.iter().enumerate().take(30) {
        bits += symbol_bits(n, dist_symbol_extra_bits(i));
    }
    bits
}

fn payload(counts: &[usize], bits: &[u32]) -> u64 {
    counts.iter().zip(bits).map(|(&n, &b)| symbol_bits(n, b)).sum()
}

// Compare original and smoothed trees against the same actual frequencies.
// If smoothing leaves either alphabet unchanged, reuse its code lengths.
fn dynamic(h: &Histogram) -> Tree {
    debug_assert_eq!(h.ll[256], 1);
    let base = 3 + extra_bits(h);
    let score = |ll: &[u32; LL], d: &[u32; D]| {
        let (header, short_zeros) = best_tree(ll, d);
        (header + base + payload(&h.ll, ll) + payload(&h.d, d), short_zeros)
    };
    let ll = lengths(&h.ll, 15);
    let d = distance_lengths(&h.d);
    let (bits, short_zeros) = score(&ll, &d);
    let mut alt = *h;
    smooth(&mut alt.ll);
    smooth(&mut alt.d);
    let ll2 = if alt.ll == h.ll { ll } else { lengths(&alt.ll, 15) };
    let d2 = if alt.d == h.d { d } else { distance_lengths(&alt.d) };
    if ll2 != ll || d2 != d {
        let (cost, other) = score(&ll2, &d2);
        if cost < bits {
            return Tree { bits: cost, ll: ll2, d: d2, short_zeros: other };
        }
    }
    Tree { bits, ll, d, short_zeros }
}

// A full Huffman tree of depth D has 2^D slots. Assigning a symbol
// length L spends 2^(D-L) slots. Each row stores the minimum estimated
// cost for a prefix of the alphabet at every slot count. A literal length
// followed by one or two code 16 repeats can span up to 13 entries.
fn refined_lengths<const N: usize>(freq: &[usize; N], price: &[u32; 19], min: usize, depth: usize) -> [u32; N] {
    // Allow a single unused symbol to bridge a run. Longer gaps keep
    // their zero lengths, whose transmission cost is constant here.
    let indices: Vec<_> =
        (0..N).filter(|&i| freq[i] != 0 || (i > 0 && i + 1 < N && freq[i - 1] != 0 && freq[i + 1] != 0)).collect();
    debug_assert!((2..=1 << depth).contains(&indices.len()));
    let stride = (1 << depth) + 1;
    let mut rows = vec![u32::MAX / 2; (indices.len() + 1) * stride];
    rows[0] = 0;
    // Exactly the lengths that header_runs can emit with one literal
    // and up to two repeat codes, without leftover literals.
    const RUNS: [usize; 10] = [1, 4, 5, 6, 7, 9, 10, 11, 12, 13];
    // A small alphabet may need shorter codes to fill the tree.
    let shortest = min.min(indices.len().ilog2() as usize);
    let choices = |end: usize, edges: &mut Vec<_>| {
        edges.clear();
        let i = indices[end - 1];
        if freq[i] == 0 {
            edges.push((1, 0, 0, price[0]));
        }
        for n in RUNS {
            if n > end || indices[end - n] + n != i + 1 {
                break;
            }
            let count = freq[i + 1 - n..=i].iter().sum::<usize>() as u32;
            let repeat = (n - 1).div_ceil(6) as u32 * (price[16] + 2);
            for (len, &literal) in price.iter().enumerate().take(depth + 1).skip(shortest) {
                let slots = n << (depth - len);
                if slots < stride {
                    edges.push((n, len as u32, slots, count * len as u32 + literal + repeat));
                }
            }
        }
    };
    let mut edges = Vec::with_capacity(RUNS.len() * depth);
    for end in 1..=indices.len() {
        let (previous, now) = rows.split_at_mut(end * stride);
        choices(end, &mut edges);
        for &(n, _, slots, cost) in &edges {
            let start = (end - n) * stride;
            for (best, &prev) in now[slots..stride].iter_mut().zip(&previous[start..]) {
                *best = (*best).min(prev + cost);
            }
        }
    }
    let mut lens = [0; N];
    let mut end = indices.len();
    let mut space = stride - 1;
    while end > 0 {
        choices(end, &mut edges);
        let target = rows[end * stride + space];
        let &(n, len, used, _) = edges
            .iter()
            .find(|&&(n, _, used, cost)| used <= space && target == rows[(end - n) * stride + space - used] + cost)
            .unwrap();
        lens[indices[end - n]..=indices[end - 1]].fill(len);
        end -= n;
        space -= used;
    }
    lens
}

// Reprice lengths with the previous header's codebook. Depth limits
// cap the search tables. Score each proposal with the actual header.
fn refine(h: &Histogram, mut tree: Tree) -> Tree {
    // Eight-bit lengths are rare in decoder headers. Seed their price
    // at the limit, then reprice with the winning tree's own codebook.
    let mut price = [3; 19];
    price[5] = 4;
    price[8] = 7;
    price[16] = 4;
    let base = 3 + extra_bits(h);
    // Codes shorter than four bits extend the header alphabet.
    // Try excluding them on the second pass.
    for min in [1, 4] {
        if min == 4 {
            let (values, nl, nd) = combined(&tree.ll, &tree.d);
            let counts = header_runs(&values[..nl + nd], tree.short_zeros, |_, _, _| {});
            price = lengths(&counts, 7).map(|n| if n == 0 { 7 } else { n });
        }
        let ll = refined_lengths(&h.ll, &price, min, 9);
        let d =
            if h.d.iter().filter(|&&n| n != 0).count() >= 2 { refined_lengths(&h.d, &price, min, 6) } else { tree.d };
        let (header, short_zeros) = best_tree(&ll, &d);
        let bits = base + header + payload(&h.ll, &ll) + payload(&h.d, &d);
        if bits < tree.bits {
            tree = Tree { ll, d, short_zeros, bits };
        }
    }
    tree
}

pub fn dynamic_bits(h: &Histogram) -> u64 {
    dynamic(h).bits
}

fn fixed_bits(h: &Histogram) -> u64 {
    3 + extra_bits(h) + payload(&h.ll, &FIXED_LL) + payload(&h.d, &FIXED_D)
}

#[derive(Clone, Default)]
pub(crate) struct Writer {
    out: Vec<u8>,
    pending: u64,
    used: u32,
}

impl Writer {
    // At most 15 new bits per symbol, with fewer than 32 pending.
    #[inline]
    fn put(&mut self, value: u32, bits: u32) {
        debug_assert!(value < 1 << bits);
        self.pending |= (value as u64) << self.used;
        self.used += bits;
        if self.used >= 32 {
            self.out.extend_from_slice(&(self.pending as u32).to_le_bytes());
            self.pending >>= 32;
            self.used -= 32;
        }
    }

    #[inline]
    fn symbol(&mut self, code: Code) {
        debug_assert!(code.bits > 0);
        self.put(code.value, code.bits);
    }

    fn align(&mut self) {
        self.out.extend_from_slice(&self.pending.to_le_bytes()[..self.used.div_ceil(8) as usize]);
        self.used = 0;
        self.pending = 0;
    }

    fn stored(&mut self, bytes: &[u8], last: bool) {
        let chunks = bytes.chunks(65535);
        let n = chunks.len();
        for (i, chunk) in chunks.enumerate() {
            self.put(u32::from(last && i + 1 == n), 3);
            self.align();
            let len = chunk.len() as u16;
            self.out.extend_from_slice(&len.to_le_bytes());
            self.out.extend_from_slice(&(!len).to_le_bytes());
            self.out.extend_from_slice(chunk);
        }
    }

    fn header(&mut self, tree: &Tree) {
        let (values, nl, nd) = combined(&tree.ll, &tree.d);
        let mut runs = Vec::with_capacity(nl + nd);
        let counts = header_runs(&values[..nl + nd], tree.short_zeros, |s, n, bits| runs.push((s, n, bits)));
        let cl = lengths(&counts, 7);
        let words = codes::<19>(&cl);
        let n = alphabet_size(&counts);
        self.put((nl - 257) as u32, 5);
        self.put((nd - 1) as u32, 5);
        self.put((n - 4) as u32, 4);
        for &symbol in &ORDER[..n] {
            self.put(cl[symbol], 3);
        }
        for (symbol, extra, bits) in runs {
            self.symbol(words[symbol]);
            self.put(extra, bits);
        }
    }

    fn tokens(&mut self, tokens: &[Token], ll: &[u32], d: &[u32]) {
        let literals = codes::<LL>(ll);
        let distances = codes::<D>(d);
        for &token in tokens {
            let dist = token.distance;
            let n = token.value as usize;
            if dist == 0 {
                self.symbol(literals[n]);
            } else {
                let (ll, extra, value) = LENGTHS[n];
                self.symbol(literals[ll as usize]);
                self.put(value.into(), extra.into());
                let d = dist_symbol(dist) as usize;
                let bits = dist_symbol_extra_bits(d);
                self.symbol(distances[d]);
                self.put(u32::from(dist - 1) & ((1 << bits) - 1), bits);
            }
        }
        self.symbol(literals[256]);
    }
}

// A checkpoint can score best with stored or fixed codes. Keep the
// dynamic parse independently for the final decoder tree search.
pub(crate) struct Decoder {
    tree: Tree,
    tokens: Vec<Token>,
}

impl Decoder {
    pub fn bits(&self) -> u64 {
        self.tree.bits
    }

    pub fn encode(&self, page: &[u8], mut p: Payload) -> Vec<u8> {
        lite::literal_block(&mut p, page);
        let mut tree = self.tree.clone();
        if p.start <= lite::MAX_PREFIX && page.len() <= 131_072 {
            tree = lite::shape(&Histogram::new(&self.tokens), tree);
        }
        let mut writer = Writer::default();
        writer.put(4, 3);
        writer.header(&tree);
        writer.tokens(&self.tokens, &tree.ll, &tree.d);
        debug_assert_eq!(writer.bits(), tree.bits);
        writer.finish(page, Some(&p))
    }
}

pub(crate) struct Block {
    pub decoder: Decoder,
    stored: u64,
    fixed: u64,
    fixed_tokens: Option<Vec<Token>>,
}

impl Block {
    pub fn new(bytes: &[u8], mut tokens: Vec<Token>, polish: bool) -> Self {
        // Only the first block can be stored. Each chunk needs a
        // byte-aligned header, LEN and NLEN.
        let size = bytes.len() as u64;
        let stored = 8 * (size + 5 * size.div_ceil(65535));
        let h = Histogram::new(&tokens);
        let mut tree = dynamic(&h);
        let mut fixed = fixed_bits(&h);
        let mut fixed_tokens = None;
        if fixed as f64 <= tree.bits as f64 * 1.1 {
            let parsed = squeeze::fixed(bytes, 0);
            fixed = fixed_bits(&Histogram::new(&parsed));
            fixed_tokens = Some(parsed);
        }
        // Refined lengths can favor a different sequence of literals and
        // matches. Reparse the short decoder block at those integer prices.
        if polish {
            tree = refine(&h, tree);
            let reparsed = squeeze::with_lengths(bytes, 0, &tree.ll, &tree.d);
            if reparsed != tokens {
                let alt = Histogram::new(&reparsed);
                let next = refine(&alt, dynamic(&alt));
                if next.bits < tree.bits {
                    tokens = reparsed;
                    tree = next;
                }
            }
        }
        Self { decoder: Decoder { tree, tokens }, stored, fixed, fixed_tokens }
    }

    pub fn bits(&self) -> u64 {
        if self.stored == 0 { 10 } else { self.stored.min(self.fixed).min(self.decoder.bits()) }
    }

    pub fn whole(self, bytes: &[u8]) -> Writer {
        let mut writer = Writer::default();
        let Decoder { tree, tokens } = self.decoder;
        if bytes.is_empty() {
            writer.put(3, 10);
        } else if self.stored <= self.fixed.min(tree.bits) {
            writer.stored(bytes, true);
        } else if self.fixed <= tree.bits {
            writer.put(3, 3);
            writer.tokens(self.fixed_tokens.as_deref().unwrap_or(&tokens), &FIXED_LL, &FIXED_D);
        } else {
            writer.put(5, 3);
            writer.header(&tree);
            writer.tokens(&tokens, &tree.ll, &tree.d);
        }
        writer
    }
}

// Rustroller ends the decoder with a quoted six-bit rANS stream. It is
// nearly uniform, so searching for splits and repeatedly repricing the
// same rare matches wastes most of the cost of scoring a candidate.
// Solve this part once. Each Zopfli checkpoint still solves the decoder.
pub(crate) struct Payload {
    pub start: usize,
    tree: Tree,
    end: usize,
    matches: Vec<Token>,
    tail: Vec<Token>,
}

impl Payload {
    pub fn new(bytes: &[u8]) -> Option<Self> {
        // The payload is a final template literal whose 64-byte alphabet
        // excludes backticks, backslashes, braces, line breaks and S/s.
        let end = bytes.windows(3).rposition(|s| s == b"`))")?;
        let start = bytes[..end].windows(2).rposition(|s| s == b"(`")? + 2;
        let body = &bytes[start..end];
        // The last-seen table stores positions within the payload.
        if body.len() > u16::MAX as usize {
            return None;
        }

        // Three six-bit digits make an exact 18-bit key. Three literals
        // cost 18 bits. A match spends eight of those on its length,
        // leaving up to ten bits for the distance.
        let mut counts = [0u32; 64];
        let mut last = vec![0u16; 1 << 18];
        let mut matches = Vec::new();
        let mut key = 0usize;
        let mut long = 0;
        for (i, &b) in body.iter().enumerate() {
            let digit = b.wrapping_sub(14) as usize;
            *counts.get_mut(digit)? += 1;
            key = (key << 6 | digit) & 0x3ffff;
            if i < 2 {
                continue;
            }
            let prev = std::mem::replace(&mut last[key], i as u16) as usize;
            if prev == 0 {
                continue;
            }
            let distance = i - prev;
            if distance <= 1024 {
                let token = Token { start: (i - 2) as u32, value: 3, distance: distance as u16 };
                matches.push((token, dist_symbol(token.distance) as usize));
            } else if distance <= WINDOW && i + 1 < body.len() && body[prev + 1] == body[i + 1] {
                long += 1;
            }
        }
        // Leave small alphabets and highly repetitive inputs to LZ77.
        if counts.contains(&0) || matches.len() + long > body.len() / 32 {
            return None;
        }

        // Each of 64 symbols takes six bits. Split one leaf between a
        // seven-bit literal, an eight-bit three-byte match and end marker.
        let mut ll = [0; LL];
        ll[14..78].fill(6);
        ll[256..258].fill(8);

        // Only the distance run and the seven-bit literal vary. Cache
        // their header cost and repetition choices across all terminal states.
        static HEADERS: [OnceLock<(u64, bool)>; 4 * 20 * 64] = [const { OnceLock::new() }; 4 * 20 * 64];
        let mut best = None;
        let mut winner = Vec::new();
        let mut path = Vec::new();
        // Try contiguous runs of 2, 4, 8 or 16 equal distance codes.
        // Two symbols per extra bit after the first four. Limit every
        // run to distances that cost at most ten bits including the code.
        for width in 1..=4 {
            let size = 1 << width;
            let symbols = (4 + 2 * (10 - width as usize)).min(20);
            for first in 0..=symbols - size {
                let mut d = [0; D];
                d[first..first + size].fill(width);
                let mut freq = counts;
                let mut next = 0;
                let mut bits = 3 + 6 * body.len() as u64 + 8;
                path.clear();
                for &(token, symbol) in &matches {
                    let i = token.start as usize;
                    if i < next || d[symbol] == 0 {
                        continue;
                    }
                    for &b in &body[i..i + 3] {
                        freq[usize::from(b) - 14] -= 1;
                    }
                    bits -= u64::from(10 - width - dist_symbol_extra_bits(symbol));
                    path.push(token);
                    next = i + 3;
                }

                // Moving the seven-bit literal changes the best header by
                // at most seven bits over all these distance runs.
                let min = *freq.iter().min().unwrap();
                for (rare, &n) in freq.iter().enumerate() {
                    if n > min + 7 {
                        continue;
                    }
                    ll[rare + 14] = 7;
                    let entry = &HEADERS[((width as usize - 1) * 20 + first) * 64 + rare];
                    let &(header, short_zeros) = entry.get_or_init(|| best_tree(&ll, &d));
                    let cost = header + bits + u64::from(n);
                    if best.as_ref().is_none_or(|t: &Tree| cost < t.bits) {
                        best = Some(Tree { bits: cost, ll, d, short_zeros });
                        winner.clone_from(&path);
                    }
                    ll[rare + 14] = 6;
                }
            }
        }

        Some(Self { start, end, tree: best?, matches: winner, tail: squeeze::fixed(bytes, end) })
    }

    pub fn bits(&self) -> u64 {
        self.tree.bits + fixed_bits(&Histogram::new(&self.tail))
    }

    // Scoring needs only the matches. Expand the literal gaps for the winner.
    fn tokens(&self, page: &[u8]) -> Vec<Token> {
        let mut tokens = Vec::with_capacity(self.end - self.start);
        squeeze::materialize(&page[..self.end], self.start, self.matches.iter().copied(), &mut tokens);
        tokens
    }
}

/// Decoder length in bytes and the cost in bits of the two remaining blocks.
pub fn payload_bits(page: &[u8]) -> Option<(usize, u64)> {
    let p = Payload::new(page)?;
    Some((p.start, p.bits()))
}

impl Writer {
    pub fn bits(&self) -> u64 {
        self.out.len() as u64 * 8 + u64::from(self.used)
    }

    pub fn finish(mut self, page: &[u8], payload: Option<&Payload>) -> Vec<u8> {
        if let Some(p) = payload {
            self.put(4, 3);
            self.header(&p.tree);
            self.tokens(&p.tokens(page), &p.tree.ll, &p.tree.d);
            self.put(3, 3);
            self.tokens(&p.tail, &FIXED_LL, &FIXED_D);
        }
        self.align();
        self.out
    }
}

#[test]
fn large_block_costs() {
    let mut h = Histogram::new(&[]);
    h.ll[..256].fill(1 << 21); // 512 MiB of uniformly distributed literals.
    assert!(dynamic_bits(&h) > u64::from(u32::MAX));
    assert!(fixed_bits(&h) > u64::from(u32::MAX));
    h.d[29] = 1 << 29;
    assert_eq!(extra_bits(&h), 13 << 29);
}

#[test]
fn stored_chunks_set_the_final_bit_only_on_the_last_chunk() {
    let mut writer = Writer::default();
    writer.stored(&vec![42; 65_536], true);
    // Each byte-aligned header holds BFINAL, LEN and its one's complement.
    assert_eq!(&writer.out[..5], &[0, 255, 255, 0, 0]);
    assert_eq!(&writer.out[5 + 65_535..], &[1, 1, 0, 254, 255, 42]);
}

#[test]
fn refined_lengths_fill_the_code_space() {
    for alphabet in [2, 7, 11, 16, 129, 286] {
        let mut counts = [0usize; LL];
        for (i, count) in counts[..alphabet].iter_mut().enumerate() {
            *count = if i % 11 == 3 { 0 } else { 1 + i % 7 };
        }
        let lengths = refined_lengths(&counts, &[3; 19], 4, 9);
        assert!(counts.iter().zip(lengths).all(|(&count, len)| count == 0 || len != 0));
        assert_eq!(lengths.iter().filter(|&&len| len != 0).map(|&len| 1usize << (9 - len)).sum::<usize>(), 1 << 9);
    }
    let mut counts = [0usize; D];
    for i in [0, 2, 29] {
        counts[i] = 1;
    }
    let lengths = refined_lengths(&counts, &[3; 19], 4, 6);
    assert!(counts.iter().zip(lengths).all(|(&count, len)| count == 0 || len != 0));
    assert_eq!(lengths.iter().filter(|&&len| len != 0).map(|&len| 1usize << (6 - len)).sum::<usize>(), 1 << 6);
}

#[test]
fn six_bit_payload_cost_and_fallback() {
    let bytes: Vec<_> = (0..4096).map(|i| 14 + (i % 64) as u8).collect();
    // The same alphabet can also describe highly repetitive data.
    // Let the ordinary solver use long matches in that case.
    let mut page = b"<script>eval(fn(`".to_vec();
    let start = page.len();
    page.extend_from_slice(&bytes[..4096]);
    page.extend_from_slice(b"`))</script>");
    assert!(Payload::new(&page).is_none());
    page.truncate(start);
    let mut state = 1u32;
    for _ in 0..12000 {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        page.push(14 + (state >> 26) as u8);
    }
    page.extend_from_slice(b"`))</script>");
    let plan = Payload::new(&page).unwrap();
    assert_eq!(plan.start, start);
    // The decoder and its two trailing blocks share only final byte padding.
    let (end, bits) = payload_bits(&page).unwrap();
    let prefix = squeeze::optimal(&page[..end], crate::STEP);
    let decoder = Block::new(&page[..end], prefix, true).decoder;
    let mut writer = Writer::default();
    writer.put(4, 3);
    writer.header(&decoder.tree);
    writer.tokens(&decoder.tokens, &decoder.tree.ll, &decoder.tree.d);
    assert_eq!(writer.bits(), decoder.bits());
    let stream = writer.finish(&page, Some(&plan));
    assert_eq!(stream.len() as u64, (decoder.bits() + bits).div_ceil(8));
    let h = Histogram::new(&plan.tokens(&page));
    let tree = &plan.tree;
    assert_eq!(
        tree.bits,
        3 + best_tree(&tree.ll, &tree.d).0 + extra_bits(&h) + payload(&h.ll, &tree.ll) + payload(&h.d, &tree.d)
    );

    // Repeat six-byte words well beyond the short-match window. A
    // different separator after each word prevents eight-byte matches.
    let mut repeated = page[..start + 5600].to_vec();
    for word in page[start..start + 5600].as_chunks::<7>().0 {
        repeated.extend_from_slice(&word[..6]);
        repeated.push(word[6] ^ 1);
    }
    repeated.extend_from_slice(b"`))</script>");
    assert!(Payload::new(&repeated).is_none());

    // A short repetitive stretch makes matches worthwhile without
    // disqualifying the entire payload.
    page[start..start + 120].fill(14);
    let mut payload = Payload::new(&page).unwrap();
    let before = payload.bits();
    lite::literal_block(&mut payload, &page);
    assert_eq!(payload.bits(), before);
    assert!(!payload.matches.is_empty());
}
