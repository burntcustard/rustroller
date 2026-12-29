//! Final Huffman fitting for a selected page. The decoder parse
//! and payload matches come from the shared checkpoint search.
use super::*;

pub(super) const MAX_PREFIX: usize = 8192;
type Prices = [u32; 19];

// The cheapest way to describe each run of zeros is independent of
// the alphabet and maximum depth. Code 16 needs a preceding zero.
fn zero_prices(price: &Prices) -> [u32; LL + 1] {
    let mut zeros = [0; LL + 1];
    for n in 1..=LL {
        zeros[n] = price[0] + zeros[n - 1];
        for k in 3..=(n - 1).min(6) {
            zeros[n] = zeros[n].min(zeros[n - k] + price[16] + 2);
        }
        for k in 3..=n.min(10) {
            zeros[n] = zeros[n].min(zeros[n - k] + price[17] + 3);
        }
        for k in 11..=n.min(138) {
            zeros[n] = zeros[n].min(zeros[n - k] + price[18] + 7);
        }
    }
    zeros
}

// Find a low-cost Huffman tree under a fixed model for describing the
// tree itself. Admit dummy symbols if that makes a run cheaper to send.
fn fit<const N: usize>(freq: &[usize; N], price: &Prices, zeros: &[u32], depth: usize) -> [u32; N] {
    let end = freq.iter().rposition(|&f| f != 0).unwrap() + 1;
    // Let each used symbol extend a run by up to three unused neighbors.
    let mut keep = [false; N];
    for i in 0..end {
        if freq[i] != 0 {
            keep[i.saturating_sub(3)..end.min(i + 4)].fill(true);
        }
    }
    // Row i prices the first i symbols for each number of occupied
    // leaves at the deepest level. A complete tree fills all slots.
    let slots = 1usize << depth;
    let stride = slots + 1;
    // Each path to a row covers the same frequencies. Subtract the
    // minimum four bits per occurrence so every cost fits in a u16.
    // At most 8,192 tokens plus EOB and 288 header entries cost up to
    // seven remaining bits each. Saturation keeps unreachable cells at MAX.
    debug_assert!(depth <= 11 && freq.iter().sum::<usize>() <= MAX_PREFIX + 1);
    let mut rows = vec![u16::MAX; (end + 1) * stride];
    rows[0] = 0;
    let mut edges = Vec::with_capacity(end);
    let mut zero_len = 0;
    for i in 1..=end {
        let mut choices = Vec::new();
        if freq[i - 1] == 0 {
            zero_len += 1;
            // A zero run can start after any eligible nonzero length.
            for (n, &cost) in zeros.iter().enumerate().take(zero_len + 1).skip(1) {
                if n == zero_len || keep[i - n - 1] {
                    choices.push((n, 0, 0, cost as u16));
                }
            }
        } else {
            zero_len = 0;
        }
        if keep[i - 1] {
            let mut count = 0;
            for n in 1..=i.min(19) {
                if !keep[i - n] {
                    break;
                }
                count += freq[i - n] as u32;
                if count == 0 || matches!(n, 2 | 3 | 8) {
                    continue;
                }
                let repeat = (n - 1).div_ceil(6) as u32 * (price[16] + 2);
                // Lengths below four would extend the header alphabet.
                for (len, &literal) in price.iter().enumerate().take(depth + 1).skip(4) {
                    let width = n << (depth - len);
                    if width <= slots {
                        let cost = count * (len - 4) as u32 + literal + repeat;
                        choices.push((n, len as u32, width, cost as u16));
                    }
                }
            }
        }
        let (before, after) = rows.split_at_mut(i * stride);
        for &(n, _, width, cost) in &choices {
            let start = (i - n) * stride;
            for (best, &prev) in after[width..stride].iter_mut().zip(&before[start..]) {
                *best = (*best).min(prev.saturating_add(cost));
            }
        }
        edges.push(choices);
    }
    let mut lens = [0; N];
    let (mut i, mut space) = (end, slots);
    if rows[i * stride + space] == u16::MAX {
        return lengths(freq, 15);
    }
    // Resolve ties in the same order as the forward pass.
    while i != 0 {
        let target = rows[i * stride + space];
        let &(n, len, width, _) = edges[i - 1]
            .iter()
            .find(|&&(n, _, w, cost)| w <= space && rows[(i - n) * stride + space - w].saturating_add(cost) == target)
            .unwrap();
        lens[i - n..i].fill(len);
        i -= n;
        space -= width;
    }
    lens
}

// Price the runs from the current tree, then try giving either a longer
// code or the repeat symbol a low price. Only real bit counts can win.
pub(super) fn shape(freq: &Histogram, mut best: Tree) -> Tree {
    let base = 3 + extra_bits(freq);
    let fit_distances = freq.d.iter().filter(|&&n| n > 0).count() >= 2;
    for _ in 0..3 {
        let (values, nl, nd) = combined(&best.ll, &best.d);
        let counts = header_runs(&values[..nl + nd], best.short_zeros, |_, _, _| {});
        let price = lengths(&counts, 7).map(|p| if p == 0 { 7 } else { p });
        let old = best.bits;
        for trial in [None, Some(10), Some(16)] {
            let mut price = price;
            if let Some(s) = trial {
                price[s] = 1;
            }
            let zeros = zero_prices(&price);
            let d = if fit_distances { fit(&freq.d, &price, &zeros, 7) } else { best.d };
            for depth in [9, 10, 11] {
                let ll = fit(&freq.ll, &price, &zeros, depth);
                for (ll, d) in [(ll, d), (ll, best.d), (best.ll, d)] {
                    let (header, short_zeros) = best_tree(&ll, &d);
                    let bits = base + header + payload(&freq.ll, &ll) + payload(&freq.d, &d);
                    if bits < best.bits {
                        best = Tree { ll, d, bits, short_zeros };
                    }
                }
            }
        }
        if old == best.bits {
            break;
        }
    }
    best
}

// RFC 1951 section 3.2.7. With no matches, one zero-length distance code
// suffices. Share a six-bit leaf between a rare digit and end-of-block.
// The position of the longer literal affects the header's run boundaries.
pub(super) fn literal_block(p: &mut Payload, page: &[u8]) {
    let body = &page[p.start..p.end];
    let mut counts = [0u64; 256];
    for &c in body {
        counts[c as usize] += 1;
    }
    let mut ll = [0; LL];
    ll[14..78].fill(6);
    ll[256] = 7;
    let d = [0; D];
    for rare in 14..78 {
        ll[rare] = 7;
        let (header, short_zeros) = best_tree(&ll, &d);
        let bits = 3 + header + 6 * body.len() as u64 + counts[rare] + 7;
        if bits < p.tree.bits {
            p.tree = Tree { bits, ll, d, short_zeros };
            p.matches.clear();
        }
        ll[rare] = 6;
    }
}

#[test]
fn final_block_costs() {
    // Sixteen used symbols and a four-bit minimum leave only one full
    // tree. Price the longest runs at the maximum decoder size.
    let mut freq = [1; 16];
    freq[15] = MAX_PREFIX + 1 - 15;
    let price = [7; 19];
    assert_eq!(fit(&freq, &price, &zero_prices(&price), 11), [4; 16]);

    let block = |tree: &Tree, tokens: &[Token]| {
        let mut writer = Writer::default();
        writer.put(4, 3);
        writer.header(tree);
        writer.tokens(tokens, &tree.ll, &tree.d);
        assert_eq!(tree.bits, writer.bits());
        writer
    };
    let mut page = b"<script>eval((s=>s.replace(/a/g,'b')+s.replace(/b/g,'c'))(`".to_vec();
    page.extend(14..78);
    page.extend([14, 77, 41, 41, 41, 41]);
    page.extend_from_slice(b"`))</script>");
    let mut p = Payload::new(&page).unwrap();
    assert!(!p.matches.is_empty());
    let original_bits = p.tree.bits;
    let Decoder { tree, tokens } = crate::parses(&page[..p.start])
        .into_iter()
        .map(|(_, t)| Block::new(&page[..p.start], t, true).decoder)
        .min_by_key(Decoder::bits)
        .unwrap();
    let prefix = block(&tree, &tokens);
    let tree = shape(&Histogram::new(&tokens), tree);
    let shaped = block(&tree, &tokens);
    assert!(shaped.bits() < prefix.bits());
    for literal_only in [false, true] {
        if literal_only {
            literal_block(&mut p, &page);
            assert!(p.matches.is_empty());
            assert!(p.tree.bits < original_bits);
            assert_eq!(p.tree.d, [0; D]);
            // Both endpoints occur twice but save four header bits
            // over the rarer interior digits. The first endpoint wins.
            assert_eq!((p.tree.ll[14], p.tree.ll[77]), (7, 6));
            let (_, nl, nd) = combined(&p.tree.ll, &p.tree.d);
            assert_eq!((nl, nd), (257, 1));
        }
        block(&p.tree, &p.tokens(&page));
        for writer in [&prefix, &shaped] {
            let bits = writer.bits() + p.bits();
            let stream = writer.clone().finish(&page, Some(&p));
            assert_eq!(stream.len() as u64, bits.div_ceil(8));
        }
    }
    assert_eq!(crate::PrefixCache::default().plan(&page).encode(&page), shaped.finish(&page, Some(&p)));
}

#[test]
fn sparse_distances_keep_compatibility_codes() {
    let tokens = [Token::literal(0, b'x'), Token { start: 1, value: 3, distance: 1 }];
    for len in 1..=2 {
        let h = Histogram::new(&tokens[..len]);
        let tree = shape(&h, refine(&h, dynamic(&h)));
        assert_eq!(tree.d, distance_lengths(&h.d));
    }
    // Two adjacent symbols cannot fill a tree with a minimum length of four.
    assert_eq!(fit(&[1, 1], &[3; 19], &zero_prices(&[3; 19]), 7), [1, 1]);
}
