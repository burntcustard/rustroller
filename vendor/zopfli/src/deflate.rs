// Modified for Rustroller to score directly from counts and write whole codes into memory.
use crate::{
    blocksplitter,
    katajainen::{cl_cost, lengths},
    lz77::{Histogram, Token, byte_range},
    squeeze,
    symbols::*,
    tree::{Code, codes},
    util::{D, LL, WINDOW},
};
use std::sync::LazyLock;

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

// Repeat codes 18, 17 and 16, in encoder order. Each tuple gives the
// offset from symbol 15, minimum run length and number of extra bits.
const REPEATS: [(usize, usize, u32); 3] = [(3, 11, 7), (2, 3, 3), (1, 3, 2)];

// Group repeated lengths exactly as in the emitted header. Code 16
// requires one preceding literal. Only zeroes can use codes 17 and 18.
#[inline]
fn repeat_counts(mut n: usize, flags: usize) -> [usize; 4] {
    let mut counts = [0; 4];
    for (index, min, bits) in REPEATS {
        let max = min + (1 << bits) - 1;
        let first = usize::from(index == 1);
        if flags & (1 << (index - 1)) != 0 && n >= first + min {
            let tail = (n - first) % max;
            counts[index] = (n - first) / max + usize::from(tail >= min);
            n = first + if tail < min { tail } else { 0 };
        }
    }
    counts[0] = n;
    counts
}

// Walk the lengths once, collecting nonzero runs with and without code 16.
// Zero runs also allow codes 17 and 18, so keep their four extra counts
// separately for each of the eight choices. Continue runs across HLIT/HDIST.
fn best_tree(ll: &[u32], d: &[u32]) -> (u64, usize) {
    let (values, nl, nd) = combined(ll, d);
    let mut normal = [0; 19];
    let mut with_16 = [0; 19];
    // A header has at most 286 literal and length codes and 30 distance
    // codes. Cache all eight choices for each possible zero run. Even the
    // totals over a whole header fit in u16.
    static ZEROS: LazyLock<[[[u16; 4]; 8]; 317]> = LazyLock::new(|| {
        std::array::from_fn(|n| std::array::from_fn(|flags| repeat_counts(n, flags).map(|v| v as u16)))
    });
    let mut zero = [[0u16; 4]; 8];
    for run in values[..nl + nd].chunk_by(|a, b| a == b) {
        let symbol = run[0] as usize;
        let n = run.len();
        if symbol != 0 || n < 3 {
            normal[symbol] += n;
            let [literals, groups, ..] = repeat_counts(n, 1);
            with_16[symbol] += literals;
            with_16[16] += groups;
            continue;
        }
        for (counts, row) in zero.iter_mut().zip(ZEROS[n]) {
            for (count, value) in counts.iter_mut().zip(row) {
                *count += value;
            }
        }
    }
    let mut best = (usize::MAX, 0);
    for (flags, z) in zero.iter().enumerate() {
        let mut counts = if flags & 1 == 0 { normal } else { with_16 };
        counts[0] += z[0] as usize;
        counts[16] += z[1] as usize;
        counts[17] = z[2] as usize;
        counts[18] = z[3] as usize;
        // If an enabled repetition code never fires, this is a duplicate
        // of an earlier entry. Equal costs always prefer the earlier one.
        if (0..3).any(|i| flags & (1 << i) != 0 && counts[16 + i] == 0) {
            continue;
        }
        let ncl = alphabet_size(&counts);
        let size = 14 + 3 * ncl + 2 * counts[16] + 3 * counts[17] + 7 * counts[18] + cl_cost(&counts);
        if size < best.0 {
            best = (size, flags);
        }
    }
    (best.0 as u64, best.1)
}

struct Tree {
    bits: u64,
    ll: [u32; LL],
    d: [u32; D],
    flags: usize,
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
fn dynamic(h: &Histogram, mut cache: Option<&mut HeaderCache>) -> Tree {
    debug_assert_eq!(h.ll[256], 1);
    let base = 3 + extra_bits(h);
    let mut score = |ll: &[u32; LL], d: &[u32; D]| {
        let (header, flags) = match &mut cache {
            Some(recent) => recent.cost(ll, d),
            None => best_tree(ll, d),
        };
        (header + base + payload(&h.ll, ll) + payload(&h.d, d), flags)
    };
    let ll = lengths(&h.ll, 15);
    let d = distance_lengths(&h.d);
    let (bits, flags) = score(&ll, &d);
    let mut alt = *h;
    smooth(&mut alt.ll);
    smooth(&mut alt.d);
    let ll2 = if alt.ll == h.ll { ll } else { lengths(&alt.ll, 15) };
    let d2 = if alt.d == h.d { d } else { distance_lengths(&alt.d) };
    if ll2 != ll || d2 != d {
        let (cost, other) = score(&ll2, &d2);
        if cost < bits {
            return Tree { bits: cost, ll: ll2, d: d2, flags: other };
        }
    }
    Tree { bits, ll, d, flags }
}

// A full Huffman tree of depth D has 2^D slots. Assigning a symbol
// length L spends 2^(D-L) slots. Each row stores the minimum estimated
// cost for a prefix of the alphabet at every slot count. Code 16 lets
// one length stand for a group of four to seven equal entries.
fn refined_lengths<const N: usize>(freq: &[usize; N], price: &[u32; 19], depth: usize) -> [u32; N] {
    // Allow a single unused symbol to bridge a run. Longer gaps keep
    // their zero lengths, whose transmission cost is constant here.
    let indices: Vec<_> =
        (0..N).filter(|&i| freq[i] != 0 || (i > 0 && i + 1 < N && freq[i - 1] != 0 && freq[i + 1] != 0)).collect();
    debug_assert!((2..=1 << depth).contains(&indices.len()));
    let stride = (1 << depth) + 1;
    let mut rows = vec![u32::MAX / 2; (indices.len() + 1) * stride];
    rows[0] = 0;
    let choices = |end: usize, edges: &mut Vec<_>| {
        edges.clear();
        let i = indices[end - 1];
        if freq[i] == 0 {
            edges.push((1, 0, 0, price[0]));
        }
        for n in [1, 4, 5, 6, 7] {
            if n > end || indices[end - n] + n != i + 1 {
                break;
            }
            let count = freq[i + 1 - n..=i].iter().sum::<usize>() as u32;
            let repeat = if n == 1 { 0 } else { price[16] + 2 };
            for (len, &literal) in price.iter().enumerate().take(depth + 1).skip(1) {
                let slots = n << (depth - len);
                if slots < stride {
                    edges.push((n, len as u32, slots, count * len as u32 + literal + repeat));
                }
            }
        }
    };
    let mut edges = Vec::with_capacity(5 * depth);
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
    // Start with three bits per length and five for the less common repeat.
    let mut price = [3; 19];
    price[16] = 5;
    let base = 3 + extra_bits(h);
    for pass in 0..3 {
        let ll = refined_lengths(&h.ll, &price, 9);
        let d = if h.d.iter().filter(|&&n| n != 0).count() >= 2 { refined_lengths(&h.d, &price, 7) } else { tree.d };
        let (header, flags) = best_tree(&ll, &d);
        let bits = base + header + payload(&h.ll, &ll) + payload(&h.d, &d);
        if bits < tree.bits {
            tree = Tree { ll, d, flags, bits };
        } else if pass != 0 {
            break;
        }
        let (values, nl, nd) = combined(&tree.ll, &tree.d);
        let mut counts = [0; 19];
        for run in values[..nl + nd].chunk_by(|a, b| a == b) {
            let sym = run[0] as usize;
            let flags = if sym == 0 { tree.flags } else { tree.flags & 1 };
            let [n, a, b, c] = repeat_counts(run.len(), flags);
            counts[sym] += n;
            counts[16] += a;
            counts[17] += b;
            counts[18] += c;
        }
        price = lengths(&counts, 7).map(|n| if n == 0 { 7 } else { n });
    }
    tree
}

pub fn dynamic_bits(h: &Histogram) -> u64 {
    dynamic(h, None).bits
}

fn fixed_bits(h: &Histogram) -> u64 {
    3 + extra_bits(h) + payload(&h.ll, &FIXED_LL) + payload(&h.d, &FIXED_D)
}

// Only the first chunk can share its three header bits with a preceding block.
// LEN and NLEN take four bytes, and each subsequent chunk adds a five-byte header.
fn stored_end(start: u64, bytes: usize) -> u64 {
    let bytes = bytes as u64;
    let extra_chunks = (bytes - 1) / 65535;
    (start + 3).next_multiple_of(8) + 8 * (4 + bytes + 5 * extra_chunks)
}

// Consecutive split candidates often have identical Huffman lengths.
// Four entries cover the original and smoothed trees on both sides of a
// split. Compare both alphabets exactly, and only reuse the header cost.
#[derive(Default)]
pub struct HeaderCache {
    entries: [Option<Tree>; 4],
    next: usize,
}

impl HeaderCache {
    fn cost(&mut self, ll: &[u32; LL], d: &[u32; D]) -> (u64, usize) {
        for entry in self.entries.iter().flatten() {
            if entry.d == *d && entry.ll == *ll {
                return (entry.bits, entry.flags);
            }
        }
        let (bits, flags) = best_tree(ll, d);
        self.entries[self.next] = Some(Tree { ll: *ll, d: *d, flags, bits });
        self.next = (self.next + 1) % 4;
        (bits, flags)
    }
}

// Estimate the ending bit position, including any padding before stored data.
pub fn estimate_end(start: u64, tokens: &[Token], h: &Histogram, total: usize, cache: Option<&mut HeaderCache>) -> u64 {
    let mut cost = dynamic(h, cache).bits;
    if total <= 1000 {
        cost = cost.min(fixed_bits(h));
    }
    (start + cost).min(stored_end(start, byte_range(tokens).len()))
}

#[derive(Default)]
struct Writer {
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
        let mut counts = [0; 19];
        let mut push = |symbol: usize, value: usize, bits: u32| {
            runs.push((symbol, value as u32, bits));
            counts[symbol] += 1;
        };
        for run in values[..nl + nd].chunk_by(|a, b| a == b) {
            let sym = run[0] as usize;
            let flags = if sym == 0 { tree.flags } else { tree.flags & 1 };
            let counts = repeat_counts(run.len(), flags);
            let mut left = run.len();
            for (index, min, bits) in REPEATS {
                if index == 1 && counts[index] > 0 {
                    push(sym, 0, 0);
                    left -= 1;
                }
                for _ in 0..counts[index] {
                    let extra = (left - min).min((1 << bits) - 1);
                    push(index + 15, extra, bits);
                    left -= min + extra;
                }
            }
            for _ in 0..left {
                push(sym, 0, 0);
            }
        }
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

    fn block(&mut self, bytes: &[u8], tokens: &[Token], total: usize, last: bool, polish: bool) {
        if tokens.is_empty() {
            self.put(2 + last as u32, 10); // Fixed block and end-of-block code.
            return;
        }
        let range = byte_range(tokens);
        let start = u64::from(self.used);
        let raw = stored_end(start, range.len()) - start;
        let h = Histogram::new(tokens);
        let tree = dynamic(&h, None);
        let fixed = fixed_bits(&h);
        // Try the more expensive fixed parse only where it may win.
        let parsed;
        let (fixed, fixed_tokens) = if total < 1000 || fixed as f64 <= tree.bits as f64 * 1.1 {
            parsed = squeeze::fixed(&bytes[..range.end], range.start);
            (fixed_bits(&Histogram::new(&parsed)), parsed.as_slice())
        } else {
            (fixed, tokens)
        };
        let mut tree = if polish && (32..=4096).contains(&tokens.len()) { refine(&h, tree) } else { tree };
        // Refined lengths can favor a different sequence of literals and
        // matches. Reparse the short decoder block at those integer prices.
        let mut tokens = tokens;
        let reparsed;
        if polish && !last && range.start == 0 && (512..=4096).contains(&range.end) {
            reparsed = squeeze::with_lengths(&bytes[..range.end], 0, &tree.ll, &tree.d);
            if reparsed != tokens {
                let alt = Histogram::new(&reparsed);
                let next = refine(&alt, dynamic(&alt, None));
                if next.bits < tree.bits {
                    tokens = &reparsed;
                    tree = next;
                }
            }
        }
        // A coarse search on a long, uniform block can miss a short
        // fixed-code tail. Try the last 32 token boundaries explicitly.
        if polish && last && (64..=65535).contains(&tokens.len()) {
            let histogram = crate::lz77::histograms(tokens);
            let mut best = raw.min(fixed).min(tree.bits);
            let mut split = tokens.len();
            for i in tokens.len() - 32..tokens.len() {
                let left = dynamic(&histogram(0, i), None);
                let cost = left.bits + fixed_bits(&histogram(i, tokens.len()));
                if cost < best {
                    best = cost;
                    split = i;
                    tree = left;
                }
            }
            if split < tokens.len() {
                self.put(4, 3);
                self.header(&tree);
                self.tokens(&tokens[..split], &tree.ll, &tree.d);
                self.put(3, 3);
                // A match into the HTML prefix can cost less under fixed codes.
                let tail = &tokens[split..];
                let parsed = squeeze::fixed(&bytes[..range.end], tail[0].start as usize);
                let tail = if fixed_bits(&Histogram::new(&parsed)) < fixed_bits(&Histogram::new(tail)) {
                    &parsed
                } else {
                    tail
                };
                self.tokens(tail, &FIXED_LL, &FIXED_D);
                return;
            }
        }
        if raw <= fixed.min(tree.bits) {
            self.stored(&bytes[range], last);
        } else if fixed <= tree.bits {
            self.put(2 + last as u32, 3);
            self.tokens(fixed_tokens, &FIXED_LL, &FIXED_D);
        } else {
            self.put(4 + last as u32, 3);
            self.header(&tree);
            self.tokens(tokens, &tree.ll, &tree.d);
        }
    }
}

// Rustroller ends the decoder with a quoted six-bit rANS stream. It is
// nearly uniform, so searching for splits and repeatedly repricing the
// same rare matches wastes most of the cost of scoring a candidate.
// Solve this part once. Each Zopfli checkpoint still solves the decoder.
pub(crate) struct Payload {
    pub start: usize,
    tree: Tree,
    tokens: Vec<Token>,
    tail: Vec<Token>,
}

impl Payload {
    pub fn new(bytes: &[u8]) -> Option<Self> {
        // Only specialize short HTML wrappers. Check the actual alphabet
        // and its distribution before committing to six-bit literal codes.
        if !(4096..=4096 + 65535 + 64).contains(&bytes.len()) {
            return None;
        }
        let suffix = bytes.len() - 64;
        let end = suffix + bytes[suffix..].windows(3).rposition(|s| s == b"'))")?;
        let start = bytes[..4096].windows(2).rposition(|s| s == b"('")? + 2;
        let body = bytes.get(start..end)?;
        if !(4096..=65535).contains(&body.len()) {
            return None;
        }

        let prefix_and_body = &bytes[..end];
        let (tree, matches) = Self::choose_tree(prefix_and_body, start)?;
        let mut tokens = Vec::with_capacity(body.len());
        squeeze::materialize(prefix_and_body, start, matches, &mut tokens);
        Some(Self { start, tree, tokens, tail: squeeze::fixed(bytes, end) })
    }

    fn alphabet(body: &[u8]) -> Option<([u32; LL], [u32; 256])> {
        let mut counts = [0u32; 256];
        for &b in body {
            counts[b as usize] += 1;
        }
        let mut ll = [0; LL];
        let mut used = 0;
        let expected = body.len() / 160..=body.len() / 32;
        for (i, count) in counts.iter_mut().enumerate() {
            if *count == 0 {
                *count = u32::MAX; // Exclude unused literals from the minimum below.
            } else if expected.contains(&(*count as usize)) {
                ll[i] = 6;
                used += 1;
            } else {
                return None;
            }
        }
        // Split one of the 64 six-bit leaves into a seven-bit literal,
        // an eight-bit end marker and an eight-bit length-three code.
        ll[256] = 8;
        ll[257] = 8;
        (used == 64).then_some((ll, counts))
    }

    // Three ordinary literals take 18 bits. A match uses eight for the
    // length. Look back 1024 bytes, where distance extras cost at most
    // eight bits. Verify the actual bytes even when the hash collides.
    fn short_matches(bytes: &[u8], start: usize) -> Option<Vec<(Token, usize)>> {
        let mut last = vec![0u32; 65536];
        let mut matches = Vec::new();
        let mut distant = 0;
        for (i, triple) in bytes.windows(3).enumerate().skip(start.saturating_sub(1024)) {
            let word = u32::from_le_bytes([triple[0], triple[1], triple[2], 0]);
            let key = (word.wrapping_mul(2_654_435_761) >> 16) as usize;
            let prev = std::mem::replace(&mut last[key], i as u32 + 1);
            if i < start || prev == 0 {
                continue;
            }
            let at = prev as usize - 1;
            if bytes[at..at + 3] != *triple {
                continue;
            }
            // Repetitive inputs benefit from the general LZ77 solver.
            if i + 8 <= bytes.len() && bytes[at..at + 8] == bytes[i..i + 8] {
                return None;
            }
            let distance = i - at;
            if distance <= 1024 {
                let token = Token { start: (i - start) as u32, value: 3, distance: distance as u16 };
                matches.push((token, dist_symbol(token.distance) as usize));
            } else if distance <= WINDOW && i + 3 < bytes.len() && bytes[at + 3] == bytes[i + 3] {
                // Four or more repeated bytes can pay for a longer distance.
                distant += 1;
            }
            if matches.len() + distant > (bytes.len() - start) / 32 {
                return None;
            }
        }

        Some(matches)
    }

    // A run of 2, 4, 8 or 16 equal distance lengths is cheap to send.
    // Try every placement, including unused codes inside the run.
    fn choose_tree(bytes: &[u8], start: usize) -> Option<(Tree, Vec<Token>)> {
        let body = &bytes[start..];
        let (mut ll, counts) = Self::alphabet(body)?;
        let matches = Self::short_matches(bytes, start)?;
        let mut best = None;
        let mut winner = Vec::new();
        let mut path = Vec::new();
        for width in 1..=4 {
            let size = 1 << width;
            for first in 0..=20 - size {
                let mut d = [0; D];
                d[first..first + size].fill(width);
                let mut freq = counts;
                let mut next = 0;
                let mut bits = 3 + 6 * body.len() as u64 + 8;
                path.clear();
                for &(token, symbol) in &matches {
                    let i = token.start as usize;
                    // A ten-bit distance still saves a bit for each rare literal.
                    let cost = width + dist_symbol_extra_bits(symbol);
                    if i < next || d[symbol] == 0 || cost > 10 {
                        continue;
                    }
                    for &b in &body[i..i + 3] {
                        freq[b as usize] -= 1;
                    }
                    bits -= u64::from(10 - cost);
                    path.push(token);
                    next = i + 3;
                }

                // Making a slightly more frequent literal longer can
                // create a cheaper run of lengths in the tree header.
                let min = *freq.iter().min().unwrap();
                for (rare, &n) in freq.iter().enumerate() {
                    if n > min + 10 {
                        continue;
                    }
                    ll[rare] = 7;
                    let (header, flags) = best_tree(&ll, &d);
                    let cost = header + bits + u64::from(n);
                    if best.as_ref().is_none_or(|t: &Tree| cost < t.bits) {
                        best = Some(Tree { bits: cost, ll, d, flags });
                        winner.clone_from(&path);
                    }
                    ll[rare] = 6;
                }
            }
        }
        Some((best?, winner))
    }
}

/// Decoder length in bytes and the cost in bits of the two remaining blocks.
pub fn payload_bits(page: &[u8]) -> Option<(usize, u64)> {
    let p = Payload::new(page)?;
    Some((p.start, p.tree.bits + fixed_bits(&Histogram::new(&p.tail))))
}

/// Estimate the decoder block in bits. Only the final shortlist needs a
/// refined tree and a check for cheaper stored or fixed blocks.
pub fn raw_cost(decoder: &[u8], iterations: u64) -> u64 {
    let tokens = squeeze::optimal(decoder, 0, iterations, 0, |_, _| {});
    if iterations < 100 {
        return dynamic_bits(&Histogram::new(&tokens));
    }
    let mut writer = Writer::default();
    // The page includes a separate payload, so it exceeds the fixed-parse threshold.
    writer.block(decoder, &tokens, 1000, false, true);
    writer.out.len() as u64 * 8 + u64::from(writer.used)
}

pub fn encode(bytes: &[u8], original: &[&[Token]], polish: bool, payload: Option<&Payload>) -> Vec<u8> {
    let mut writer = Writer { out: Vec::with_capacity(bytes.len() + 8), ..Default::default() };
    let mut blocks = original;
    let total = blocks.iter().map(|b| b.len()).sum();
    // The optimized parses can suggest better boundaries than the greedy parse.
    let (combined, other);
    if blocks.len() > 2 {
        combined = blocks.concat();
        let mut bounds = vec![0];
        bounds.extend(blocksplitter::split(&combined, None));
        bounds.push(total);
        other = bounds.windows(2).map(|p| &combined[p[0]..p[1]]).collect::<Vec<_>>();
        let cost = |parts: &[&[Token]]| {
            parts.iter().fold(0, |bits, b| estimate_end(bits, b, &Histogram::new(b), b.len(), None))
        };
        if cost(&other) < cost(blocks) {
            blocks = &other;
        }
    }
    // Include the payload in the page size used to screen fixed parses.
    let page_tokens = total + payload.map_or(0, |p| p.tokens.len() + p.tail.len());
    for (index, block) in blocks.iter().enumerate() {
        // Leave room for a fixed-code tail within the five-block budget.
        let last = payload.is_none() && index + 1 == blocks.len();
        writer.block(bytes, block, page_tokens, last, polish && index < 4);
    }
    if let Some(p) = payload {
        writer.put(4, 3);
        writer.header(&p.tree);
        writer.tokens(&p.tokens, &p.tree.ll, &p.tree.d);
        writer.put(3, 3);
        writer.tokens(&p.tail, &FIXED_LL, &FIXED_D);
    }
    writer.align();
    writer.out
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
fn stored_header_fits_in_previous_byte() {
    // Three fixed literals leave five bits used. The stored tail takes 243 bits vs 244 fixed.
    let bytes: Vec<_> = (0..29).map(|i| 144 + (37 * i % 112) as u8).collect();
    let tokens: Vec<_> = bytes.iter().enumerate().map(|(i, &b)| Token::literal(i, b)).collect();
    assert_eq!(encode(&bytes, &[&tokens[..3], &tokens[3..]], false, None).len(), 35);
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
        let lengths = refined_lengths(&counts, &[3; 19], 9);
        assert!(counts.iter().zip(lengths).all(|(&count, len)| count == 0 || len != 0));
        assert_eq!(lengths.iter().filter(|&&len| len != 0).map(|&len| 1usize << (9 - len)).sum::<usize>(), 1 << 9);
    }
    let mut counts = [0usize; D];
    for i in [0, 2, 29] {
        counts[i] = 1;
    }
    let lengths = refined_lengths(&counts, &[3; 19], 7);
    assert!(counts.iter().zip(lengths).all(|(&count, len)| count == 0 || len != 0));
    assert_eq!(lengths.iter().filter(|&&len| len != 0).map(|&len| 1usize << (7 - len)).sum::<usize>(), 1 << 7);
}

#[test]
fn short_tail_can_use_fixed_codes() {
    let mut bytes: Vec<_> = (0..4096).map(|i| 64 + (i % 64) as u8).collect();
    bytes.extend_from_slice(b"'))</script>");
    let tokens: Vec<_> = bytes.iter().enumerate().map(|(i, &b)| Token::literal(i, b)).collect();
    let size = |polish| encode(&bytes, &[&tokens], polish, None).len();
    assert!(size(true) < size(false));

    // The same alphabet can also describe highly repetitive data.
    // Let the ordinary solver use long matches in that case.
    let mut page = b"<script>eval(fn('".to_vec();
    let start = page.len();
    page.extend_from_slice(&bytes[..4096]);
    page.extend_from_slice(b"'))</script>");
    assert!(Payload::new(&page).is_none());
    page.truncate(start);
    let mut state = 1u32;
    for _ in 0..12000 {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        page.push(64 + (state >> 26) as u8);
    }
    page.extend_from_slice(b"'))</script>");
    let plan = Payload::new(&page).unwrap();
    assert_eq!(plan.start, start);
    // The decoder and its two trailing blocks share only final byte padding.
    let (end, bits) = payload_bits(&page).unwrap();
    let prefix = squeeze::optimal(&page[..end], 0, 165, 0, |_, _| {});
    let stream = encode(&page, &[&prefix], true, Some(&plan));
    assert_eq!(stream.len() as u64, (raw_cost(&page[..end], 165) + bits).div_ceil(8));
    let h = Histogram::new(&plan.tokens);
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
    repeated.extend_from_slice(b"'))</script>");
    assert!(Payload::new(&repeated).is_none());
}
