//! Estimate how selector order affects the decoder's DEFLATE block.
use crate::{lz77::Histogram, payload, raw_cost, squeeze, symbols::*};
use std::ops::Range;

const MAX_WORDS: usize = 12;
// Up to nine lags per selector, plus the surrounding and intervening zeroes.
const MAX_DIGITS: usize = MAX_WORDS * 10 + 1;
type Order = [u8; MAX_WORDS];

fn triple(bytes: &[u8]) -> usize {
    (bytes[0] - b'0') as usize * 100 + (bytes[1] - b'0') as usize * 10 + (bytes[2] - b'0') as usize
}

// Reuse a single parse to price the literals and matches in thousands of
// permutations. Only this first screening pass assumes the prices stay fixed.
struct Prices {
    previous: [u16; 1000],
    ll: [u32; 286],
    d: [u32; 30],
}

impl Prices {
    fn new(decoder: &[u8], start: usize) -> Self {
        let mut previous = [0; 1000];
        for (i, bytes) in decoder[..start].windows(3).enumerate() {
            if bytes.iter().all(u8::is_ascii_digit) {
                previous[triple(bytes)] = (i + 1) as u16;
            }
        }
        let counts = Histogram::new(&squeeze::optimal(decoder, 0, 40, 0, |_, _| {}));
        let ll = squeeze::entropy(&counts.ll);
        let d = squeeze::entropy(&counts.d);
        // Hundredths of a bit suffice even for close comparisons.
        let ll = std::array::from_fn(|i| (100. * ll[i]).round() as u32 + 100 * length_symbol_extra_bits(i));
        let d = std::array::from_fn(|i| (100. * d[i]).round() as u32 + 100 * dist_symbol_extra_bits(i));
        Self { previous, ll, d }
    }

    fn cost(&self, decoder: &[u8], digits: Range<usize>) -> u32 {
        let mut previous = self.previous;
        let mut best = [u32::MAX; MAX_DIGITS + 1];
        best[0] = 0;
        for (i, pos) in digits.clone().enumerate() {
            best[i + 1] = best[i + 1].min(best[i] + self.ll[decoder[pos] as usize]);
            if pos + 3 > digits.end {
                continue;
            }
            // Approximate the match chain with just the nearest identical triple.
            let key = triple(&decoder[pos..]);
            let at = std::mem::replace(&mut previous[key], (pos + 1) as u16);
            if at == 0 {
                continue;
            }
            let distance = pos + 1 - at as usize;
            let cost = best[i] + self.d[dist_symbol(distance as u16) as usize];
            for length in 3..=digits.end - pos {
                let last = pos + length - 1;
                if length > 3 && decoder[last] != decoder[last - distance] {
                    break;
                }
                best[i + length] = best[i + length].min(cost + self.ll[length_symbol(length)]);
            }
        }
        best[digits.len()]
    }
}

/// Return estimated full-page bits and a permutation of the zero-separated
/// sparse selectors. The caller supplies their byte range, excluding the
/// outer zeroes, and must rebuild the page before accepting a new record.
pub fn best_order(page: &[u8], range: Range<usize>, mut seed: u64, deep: bool) -> Option<(u64, Vec<usize>)> {
    let (end, tail) = payload(page)?;
    let decoder = &page[..end];
    let selectors = decoder.get(range.clone())?;
    let digits = range.start.checked_sub(1)?..range.end + 1;
    if digits.len() > MAX_DIGITS
        || decoder.get(range.end) != Some(&b'0')
        || decoder[digits.start] != b'0'
        || !selectors.iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    let words: Vec<_> = selectors.split(|&b| b == b'0').collect();
    let n = words.len();
    if !(11..=MAX_WORDS).contains(&n) {
        return None;
    }

    let prices = Prices::new(decoder, digits.start);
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
    let mut next = |limit| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        (seed >> 32) as usize % limit
    };

    // Start with full and partial shuffles. Subsequent passes edit the
    // cheapest distinct permutations, retaining the parents too.
    let base: Order = std::array::from_fn(|i| i as u8);
    let passes = if deep { 8 } else { 2 };
    let mut rows = vec![(prices.cost(&data, digits.clone()), base)];
    for pass in 0..passes {
        let parents = rows.len();
        for k in 0..512 * passes {
            let mut order = base;
            if pass == 0 {
                for i in 0..if k % 2 == 0 { n - 1 } else { n / 2 - 1 } {
                    order.swap(i, i + next(n - i));
                }
            } else {
                order = rows[next(parents)].1;
                let i = next(n);
                let j = next(n);
                if i == j {
                    continue;
                }
                let span = i.min(j)..=i.max(j);
                match next(4) {
                    0 => order[span].rotate_left(1),
                    1 => order[span].rotate_right(1),
                    2 => order.swap(i, j),
                    _ => order[span].reverse(),
                }
            }
            write(&order, &mut data);
            rows.push((prices.cost(&data, digits.clone()), order));
        }
        rows.sort_unstable();
        rows.dedup();
        rows.truncate(if deep { 96 } else { 48 });
    }

    // Reparse the entire decoder as the shortlist shrinks. Keep the
    // original order in the first comparison even if the estimate was poor.
    rows.truncate(if deep { 64 } else { 20 });
    if !rows.iter().any(|&(_, order)| order == base) {
        rows.push((0, base));
    }
    for (iterations, keep) in [(3, if deep { 8 } else { 3 }), (30, 1)] {
        for (bits, order) in &mut rows {
            write(order, &mut data);
            *bits = raw_cost(&data, iterations) as u32; // At most 4096 bytes in a decoder.
        }
        rows.sort_unstable();
        rows.truncate(keep);
    }
    let order = rows[0].1;
    write(&order, &mut data);
    let bits = raw_cost(&data, if deep { 250 } else { 165 });
    Some((bits + tail, order[..n].iter().map(|&i| i as usize).collect()))
}

#[test]
fn selector_order_preserves_empty_words_and_prices_the_full_page() {
    let mut state = 1u32;
    let body: Vec<_> = (0..8192)
        .map(|_| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            64 + (state >> 26) as u8
        })
        .collect();
    let selectors = ["", "1", "2", "21", "321", "421", "432", "5431", "651", "753", "876", "921"];
    for count in [11, 12] {
        let mut page = b"<script>'876543210st0".to_vec();
        let start = page.len();
        page.extend_from_slice(selectors[..count].join("0").as_bytes());
        let range = start..page.len();
        page.extend_from_slice(b"0w'.split(0);fn('");
        page.extend_from_slice(&body);
        page.extend_from_slice(b"'))</script>");
        let (bits, order) = best_order(&page, range.clone(), 7, false).unwrap();
        let mut sorted = order.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, (0..count).collect::<Vec<_>>());
        let (end, tail) = payload(&page).unwrap();
        let words: Vec<_> = order.iter().map(|&i| selectors[i]).collect();
        page[range.clone()].copy_from_slice(words.join("0").as_bytes());
        assert_eq!(bits, raw_cost(&page[..end], 165) + tail);

        assert!(best_order(&page, 0..usize::MAX, 0, false).is_none());
        page[start] = b'x';
        assert!(best_order(&page, range, 0, false).is_none());
    }
}
