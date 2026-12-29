//! Search DEFLATE-friendly orders for a full model's decimal selectors.
use crate::{
    deflate::{Block, dynamic_bits},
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
#[derive(Clone)]
struct Screen {
    previous: [u16; 1024],
    best: [u16; MAX_BYTES + 1],
    done: usize,
}

impl Default for Screen {
    fn default() -> Self {
        let mut best = [u16::MAX; MAX_BYTES + 1];
        best[0] = 0;
        Self { previous: [u16::MAX; 1024], best, done: 0 }
    }
}

impl Screen {
    // Every swap starting at a given word preserves the bytes before it.
    // Leave its last two bytes and any match touching the end unprocessed.
    // Both can change when the first swapped word is written.
    fn extend<const PREFIX: bool>(&mut self, s: &[u8]) {
        let Self { previous, best, done } = self;
        for i in *done..s.len() {
            let b = s[i];
            if i + 3 > s.len() {
                if PREFIX {
                    *done = i;
                    return;
                }
            } else {
                let key = (b as usize * 313 + s[i + 1] as usize * 37 + s[i + 2] as usize) & 1023;
                let start = previous[key] as usize;
                if start < i && s[start..start + 3] == s[i..i + 3] {
                    let mut n = 3;
                    while n < 258 && i + n < s.len() && s[i + n] == s[start + n] {
                        n += 1;
                    }
                    if PREFIX && i + n == s.len() {
                        *done = i;
                        return;
                    }
                    let bits = best[i] + 8 + dist_symbol_extra_bits(dist_symbol((i - start) as u16) as usize) as u16;
                    for len in 3..=n {
                        best[i + len] = best[i + len].min(bits + length_symbol_extra_bits(length_symbol(len)) as u16);
                    }
                }
                previous[key] = i as u16;
            }
            best[i + 1] = best[i + 1].min(best[i] + if b == b'0' { 5 } else { 6 });
        }
    }

    fn cost(&self, s: &[u8]) -> u64 {
        let mut temp = self.clone();
        temp.extend::<false>(s);
        u64::from(temp.best[s.len()])
    }
}

type Rows = Vec<(u64, Order)>;

// The screening cost depends only on selector bytes, not on the rest of
// the decoder. Reuse the shortlist across dictionary and tuning trials.
fn shortlist(selectors: &[u8], words: &[&[u8]], deep: bool) -> Rows {
    let n = words.len();
    let mut data = selectors.to_vec();
    let mut original = selectors.to_vec();
    let mut offsets = [0; MAX_WORDS + 1];
    let base: Order = std::array::from_fn(|i| i as u8);
    let groups = [&[2, 4, 5, 6, 7][..], &base[8..17], &base[17..n]];
    let (passes, width) = if deep { (10, 10) } else { (7, 2) };
    let mut rows = vec![(Screen::default().cost(selectors), base)];
    let mut expanded = Vec::with_capacity(width * passes);
    for _ in 0..passes {
        let parents = rows.len();
        // Once the beam is full, its worst parent bounds every new entry.
        let cutoff = if parents == width { rows[parents - 1] } else { (u64::MAX, base) };
        for parent in 0..parents {
            let current = rows[parent].1;
            if expanded.contains(&current) {
                continue;
            }
            expanded.push(current);
            for (i, &index) in current[..n].iter().enumerate() {
                let word = words[index as usize];
                let start = offsets[i];
                let end = start + word.len();
                original[start..end].copy_from_slice(word);
                original[end] = b'0';
                offsets[i + 1] = end + 1;
            }
            data.copy_from_slice(&original);
            let mut prefix = Screen::default();
            for group in groups {
                for (i, &a) in group[..group.len() - 1].iter().enumerate() {
                    let a = a as usize;
                    let start = offsets[a];
                    prefix.extend::<true>(&original[..start]);
                    // Rewrite only the two moved words and the bytes between them.
                    for &b in &group[i + 1..] {
                        let b = b as usize;
                        let mut order = current;
                        order.swap(a, b);
                        let mut pos = start;
                        for span in [
                            &original[offsets[b]..offsets[b + 1]],
                            &original[offsets[a + 1]..offsets[b]],
                            &original[start..offsets[a + 1]],
                        ] {
                            data[pos..pos + span.len()].copy_from_slice(span);
                            pos += span.len();
                        }
                        let candidate = (prefix.cost(&data), order);
                        if candidate < cutoff {
                            rows.push(candidate);
                        }
                        data[start..pos].copy_from_slice(&original[start..pos]);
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
    if !rows.iter().any(|&(_, order)| order == base) {
        rows.push((0, base));
    }
    rows
}

// Keep a bounded set of the expensive shortlists. Other threads may
// start different lists in parallel while one thread computes each key.
fn deep_shortlist(selectors: &[u8], words: &[&[u8]]) -> Rows {
    use std::sync::{Arc, Mutex, OnceLock};
    type Entry = Arc<OnceLock<Rows>>;
    static CACHE: Mutex<Vec<(Vec<u8>, Entry)>> = Mutex::new(Vec::new());
    let entry = {
        let mut cache = CACHE.lock().unwrap();
        if let Some((_, entry)) = cache.iter().find(|(s, _)| s == selectors) {
            entry.clone()
        } else {
            if cache.len() == 32 {
                cache.remove(0);
            }
            let entry = Entry::default();
            cache.push((selectors.to_vec(), entry.clone()));
            entry
        }
    };
    entry.get_or_init(|| shortlist(selectors, words, true)).clone()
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

    // Always reprice the shortlist with this trial's full decoder.
    let selectors = &decoder[range.clone()];
    let mut rows = if deep { deep_shortlist(selectors, &words) } else { shortlist(selectors, &words, false) };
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
    let bits = Block::new(&data, tokens, true).bits();
    Some((bits, order[..n].iter().map(|&i| i as usize).collect()))
}

#[test]
fn selector_order_preserves_groups_and_reprices_cached_candidates() {
    let words =
        "2103210xn9876543210e10e210e0te10xe0xa10na10ta10 e10 a0ln0li310i10ni00102021032104210432054310651075308760921";
    // Check every possible cut, including repeated strings and empty words.
    for sample in [words.as_bytes(), b"0101010101010101010101010101010", b"00000000"] {
        let mut prefix = Screen::default();
        for cut in 0..=sample.len() {
            prefix.extend::<true>(&sample[..cut]);
            for suffix in [b"0101010".as_slice(), b"6543210", b""] {
                let trial = [&sample[..cut], suffix].concat();
                assert_eq!(prefix.cost(&trial), Screen::default().cost(&trial));
            }
        }
    }
    for selectors in [words, words.strip_suffix("0921").unwrap()] {
        let key = format!("{selectors}0a");
        let words: Vec<_> = selectors.split('0').collect();
        let check = |prefix: &str, deep| {
            let mut decoder = format!("{prefix}<script>a=`{key}`.split(0);fn(`").into_bytes();
            let start = prefix.len() + b"<script>a=`".len();
            let range = start..start + key.len();
            let (bits, order) = best_order(&decoder, range.clone(), deep).unwrap();
            let mut sorted = order.clone();
            for group in [0..8, 8..17, 17..words.len()] {
                sorted[group].sort_unstable();
            }
            assert!(sorted.into_iter().eq(0..words.len()));
            assert_eq!((order[0], order[1], order[3]), (0, 1, 3));
            let reordered = order.into_iter().map(|i| words[i]).collect::<Vec<_>>().join("0");
            decoder[range].copy_from_slice(format!("{reordered}0a").as_bytes());
            let tokens = squeeze::optimal(&decoder, ORDER_ITERATIONS);
            assert_eq!(bits, Block::new(&decoder, tokens, true).bits());
            assert!(best_order(&decoder, 0..usize::MAX, deep).is_none());
            reordered
        };
        check("", false);

        // A matching prefix makes a low-ranked order win when the whole decoder is priced.
        // Change that prefix on a cache hit. Each trial must reprice the full shortlist.
        let bytes: Vec<_> = words.iter().map(|word| word.as_bytes()).collect();
        let rows = shortlist(key.as_bytes(), &bytes, true);
        assert!(rows.len() > 3);
        for (_, order) in rows.iter().rev().take(2) {
            let prefix = order[..words.len()].iter().map(|&i| words[i as usize]).collect::<Vec<_>>().join("0");
            assert_eq!(check(&prefix, true), prefix);
        }
        assert_eq!(deep_shortlist(key.as_bytes(), &bytes), rows);
    }
}
