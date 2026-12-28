//! Search DEFLATE-friendly orders for a full model's decimal selectors.
use crate::{
    deflate::{Writer, dynamic_bits},
    lz77::Histogram,
    squeeze,
    symbols::*,
};
use std::ops::Range;

const MAX_WORDS: usize = 29;
const ORDER_ITERATIONS: u32 = 8;
// Two properties, nine lags and a separator per column, plus the final word selector.
const MAX_BYTES: usize = MAX_WORDS * 12 + 1;
type Order = [u8; MAX_WORDS];

// For screening, charge six bits per digit, with a small discount for
// the frequent separator. Price short matches at fixed code lengths.
fn cost(s: &[u8]) -> u64 {
    let mut previous = [u16::MAX; 1024];
    let mut best = [u32::MAX; MAX_BYTES + 1];
    best[0] = 0;
    for (i, &b) in s.iter().enumerate() {
        best[i + 1] = best[i + 1].min(best[i] + if b == b'0' { 5 } else { 6 });
        if i + 3 > s.len() {
            continue;
        }
        let key = (b as usize * 313 + s[i + 1] as usize * 37 + s[i + 2] as usize) & 1023;
        let start = std::mem::replace(&mut previous[key], i as u16) as usize;
        if start >= i || s[start..start + 3] != s[i..i + 3] {
            continue;
        }
        let distance = i - start;
        let bits = best[i] + 8 + dist_symbol_extra_bits(dist_symbol(distance as u16) as usize);
        for len in 3..=258.min(s.len() - i) {
            if len > 3 && s[i + len - 1] != s[start + len - 1] {
                break;
            }
            best[i + len] = best[i + len].min(bits + length_symbol_extra_bits(length_symbol(len)));
        }
    }
    u64::from(best[s.len()])
}

/// Permute the selectors except the fixed mixer slots and final word.
/// Rebuild the page before accepting the result.
pub fn best_order(decoder: &[u8], range: Range<usize>, deep: bool) -> Option<(u64, Vec<usize>)> {
    // Include the final word in the price, but leave it out of the permutation.
    let [selectors @ .., b'0', _] = decoder.get(range.clone())? else { return None };
    if range.len() > MAX_BYTES {
        return None;
    }
    let words: Vec<_> = selectors.split(|&b| b == b'0').collect();
    let n = words.len();
    if !(28..=MAX_WORDS).contains(&n) {
        return None;
    }

    let mut data = decoder.to_vec();
    let write = |order: &Order, data: &mut [u8]| {
        let mut pos = range.start;
        for &i in &order[..n] {
            let word = words[i as usize];
            data[pos..pos + word.len()].copy_from_slice(word);
            pos += word.len();
            data[pos] = b'0';
            pos += 1;
        }
    };

    // The mixer reads slots 0, 1 and 3 directly. Try every pairwise swap
    // within the remaining folded, structured and sparse groups.
    let base: Order = std::array::from_fn(|i| i as u8);
    let groups = [&[2, 4, 5, 6, 7][..], &base[8..17], &base[17..n]];
    let (passes, width) = if deep { (10, 10) } else { (7, 2) };
    let mut rows = vec![(cost(&data[range.clone()]), base)];
    // Parents survive alongside their best swaps. Once a swap misses the
    // cutoff it cannot qualify later, since the cutoff only gets tighter.
    let mut expanded = Vec::with_capacity(width * passes);
    for _ in 0..passes {
        let parents = rows.len();
        for parent in 0..parents {
            let current = rows[parent].1;
            if expanded.contains(&current) {
                continue;
            }
            expanded.push(current);
            for group in groups {
                for (i, &a) in group.iter().enumerate() {
                    for &b in &group[..i] {
                        let mut order = current;
                        order.swap(a as usize, b as usize);
                        write(&order, &mut data);
                        rows.push((cost(&data[range.clone()]), order));
                    }
                }
            }
        }
        if rows.len() == parents {
            break;
        }
        rows.sort_unstable();
        rows.dedup();
        rows.truncate(width);
    }

    // Reparse the entire decoder as the shortlist shrinks. Keep the
    // original order in the first comparison even if the estimate was poor.
    if !rows.iter().any(|&(_, order)| order == base) {
        rows.push((0, base));
    }
    if rows.len() > 3 {
        for (bits, order) in &mut rows {
            write(order, &mut data);
            let tokens = squeeze::optimal(&data, 3);
            *bits = dynamic_bits(&Histogram::new(&tokens));
        }
        rows.sort_unstable();
        rows.truncate(3);
    }
    // Refine the winning parse directly instead of starting a third search.
    let (_, order, tokens) = rows
        .into_iter()
        .map(|(_, order)| {
            write(&order, &mut data);
            let tokens = squeeze::optimal(&data, ORDER_ITERATIONS);
            (dynamic_bits(&Histogram::new(&tokens)), order, tokens)
        })
        .min_by_key(|&(bits, order, _)| (bits, order))?;
    write(&order, &mut data);
    let bits = Writer::prefix(&data, &tokens, false, true).bits();
    Some((bits, order[..n].iter().map(|&i| i as usize).collect()))
}

#[test]
fn selector_order_preserves_groups_and_mixer_rows() {
    let words =
        "2103210xn9876543210e10e210e0te10xe0xa10na10ta10 e10 a0ln0li310i10ni00102021032104210432054310651075308760921";
    for selectors in [words, words.strip_suffix("0921").unwrap()] {
        let mut decoder = format!("<script>a=`{selectors}0a`.split(0);fn(`").into_bytes();
        let start = b"<script>a=`".len();
        let range = start..start + selectors.len() + 2;
        let (bits, order) = best_order(&decoder, range.clone(), false).unwrap();
        let words: Vec<_> = selectors.split('0').collect();
        let mut sorted = order.clone();
        for group in [0..8, 8..17, 17..words.len()] {
            sorted[group].sort_unstable();
        }
        assert!(sorted.into_iter().eq(0..words.len()));
        assert_eq!((order[0], order[1], order[3]), (0, 1, 3));
        let reordered = order.into_iter().map(|i| words[i]).collect::<Vec<_>>().join("0");
        decoder[range].copy_from_slice(format!("{reordered}0a").as_bytes());
        let tokens = squeeze::optimal(&decoder, ORDER_ITERATIONS);
        assert_eq!(bits, Writer::prefix(&decoder, &tokens, false, true).bits());
        assert!(best_order(&decoder, 0..usize::MAX, false).is_none());
    }
}
