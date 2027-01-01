//! Learn marker assignments from the input after word substitution.

use super::{Prepared, Program};
use std::{cmp::Reverse, collections::HashMap};

// Word ranks are below 128. Record the ranks of frequent punctuation
// pairs separately so ordinary dictionaries and saved orders stay valid.
const PAIR: u8 = 128;
const EXTENDED: u8 = PAIR + 4;

impl Program {
    pub(super) fn pairs(&self) -> &[String] {
        self.pairs.get_or_init(|| {
            // Leave brackets in the stream for the delimiter predictor and
            // avoid changing the quote state. Count non-overlapping matches.
            let punctuation = |b: u8| b.is_ascii_punctuation() && !b"()[]{}'\"\\`_$".contains(&b);
            let mut counts = HashMap::new();
            for (i, pair) in self.text.as_bytes().windows(2).enumerate() {
                if pair.iter().copied().all(punctuation) {
                    let (count, _, end) = counts.entry(pair).or_insert((0, i, 0));
                    if i >= *end {
                        *count += 1;
                        *end = i + 2;
                    }
                }
            }
            // Each pair needs three bytes in the dictionary. Break frequency
            // ties by first occurrence, independently of the map iteration order.
            let mut ranked: Vec<_> =
                counts.into_values().filter(|&(n, _, _)| n > 3).map(|(n, first, _)| (Reverse(n), first)).collect();
            ranked.sort_unstable();
            ranked.into_iter().take(4).map(|(_, i)| self.text[i..i + 2].to_owned()).collect()
        })
    }

    // Rank extensions in the same order as their stems. For example, "let "
    // can take the place of "let" without moving the other markers.
    fn extensions(&self) -> &[(u8, String)] {
        self.extensions.get_or_init(|| {
            let ranks = (0..self.words.len() as u8).chain((PAIR..).take(self.pairs().len()));
            let mut extensions = Vec::new();
            for rank in ranks {
                let stem = self.entry(rank as usize).unwrap();
                let mut counts = [0usize; 128];
                for (at, _) in self.text.match_indices(stem) {
                    if let Some(&next) = self.text.as_bytes().get(at + stem.len()) {
                        counts[next as usize] += 1;
                    }
                }
                // Count non-overlapping uses, breaking ties by byte value.
                let (byte, &uses) = counts.iter().enumerate().max_by_key(|&(_, n)| n).unwrap();
                if uses >= 4 && uses * 2 >= counts.iter().sum() {
                    let mut extended = stem.clone();
                    extended.push(byte as u8 as char);
                    if !self.words.contains(&extended) {
                        extensions.push((rank, extended));
                    }
                }
            }
            extensions.truncate(256 - EXTENDED as usize);
            extensions
        })
    }

    pub(super) fn entry(&self, rank: usize) -> Option<&String> {
        if rank < PAIR as usize {
            self.words.get(rank)
        } else if rank < EXTENDED as usize {
            self.pairs().get(rank - PAIR as usize)
        } else {
            self.extensions().get(rank - EXTENDED as usize).map(|(_, word)| word)
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn extended_orders(&self, input: &Prepared) -> Vec<Vec<u8>> {
        let order = self.marker_order(input);
        let mut orders = Vec::new();
        for (rank, (stem, _)) in (EXTENDED..).zip(self.extensions()) {
            if order.contains(&rank) {
                continue;
            }
            let mut trial = order.clone();
            if let Some(slot) = order.iter().position(|r| r == stem) {
                trial[slot] = rank;
            } else if order.len() < self.free.len() {
                trial.push(rank);
            } else {
                continue;
            }
            orders.push(trial);
        }
        orders
    }

    // Reconstruct only the ranks actually assigned a marker. A previous
    // substitution can leave too few occurrences of a later entry.
    pub(crate) fn marker_order(&self, input: &Prepared) -> Vec<u8> {
        input
            .abbrs
            .iter()
            .map(|(word, _)| {
                if let Some(rank) = self.words.iter().position(|w| w == word) {
                    rank as u8
                } else if let Some(rank) = self.pairs().iter().position(|w| w == word) {
                    PAIR + rank as u8
                } else {
                    EXTENDED + self.extensions().iter().position(|(_, w)| w == word).unwrap() as u8
                }
            })
            .collect()
    }

    pub(crate) fn context_orders(&self, input: &Prepared) -> Vec<Vec<u8>> {
        let words = self.marker_order(input);
        if words.iter().any(|&rank| rank >= PAIR) {
            return Vec::new();
        }
        let mut orders = Vec::new();
        let mut add = |mut order: Vec<u8>, pairs: usize| {
            order.extend((PAIR..).take(pairs.min(self.pairs().len())));
            order.truncate(self.free.len());
            if !order.is_empty() && order != words && !orders.contains(&order) {
                orders.push(order);
            }
        };
        add(words.clone(), 4);
        let grouped = neighbors(input, &words);
        add(grouped.clone(), 1);
        if grouped.len() > 4 {
            add(grouped[..grouped.len() - 1].to_vec(), 0);
            add(grouped, 0);
        }
        orders
    }
}

// Inspect the actual substitutions, excluding their dictionary header.
fn marker_uses<'a>(input: &'a Prepared, mut visit: impl FnMut(usize, &'a [u8], &'a [u8])) {
    let mut index = [usize::MAX; 128];
    let mut header = 0;
    for (i, (word, marker)) in input.abbrs.iter().enumerate() {
        index[*marker as usize] = i;
        header += word.len() + 1;
    }
    let text = &input.code.as_bytes()[header..];
    for (i, &b) in text.iter().enumerate() {
        let slot = index[b as usize];
        if slot != usize::MAX {
            visit(slot, &text[..i], &text[i + 1..]);
        }
    }
}

impl Prepared {
    // Estimate the benefit of sharing marker prefixes from the
    // preceding bytes, which the decoder already knows at prediction time.
    pub(crate) fn marker_similarity(&self, width: usize) -> Vec<[u16; 2]> {
        let n = self.abbrs.len();
        let mut counts = vec![0i128; n];
        let mut contexts = vec![HashMap::new(); n];
        marker_uses(self, |slot, before, _| {
            counts[slot] += 1;
            let key = &before[before.len().saturating_sub(width)..];
            *contexts[slot].entry(key).or_insert(0i128) += 1;
        });
        let peak = counts.iter().copied().max().unwrap_or(0);
        let mut scores = vec![[0; 2]; n * n];
        for i in 0..n {
            for j in 0..i {
                let (a, b) = (counts[i], counts[j]);
                let shared: i128 =
                    contexts[i].iter().filter_map(|(key, &x)| contexts[j].get(key).map(|&y| (x * b).min(y * a))).sum();
                // Equal weight for every word, or favor frequent words
                // and penalize pairs with less than half their uses shared.
                // The constant offset cancels when comparing permutations.
                let plain = (shared * 32768 / (a * b)) as u16;
                let scaled = (2 * shared - a * b) * (a + b) * 8192;
                let weighted = (32768 + scaled.div_euclid(a * b * peak)) as u16;
                scores[i * n + j] = [plain, weighted];
                scores[j * n + i] = [plain, weighted];
            }
        }
        scores
    }
}

fn neighbors(input: &Prepared, words: &[u8]) -> Vec<u8> {
    let mut counts = vec![0u32; words.len()];
    let mut contexts = vec![HashMap::new(); words.len()];
    marker_uses(input, |slot, before, after| {
        counts[slot] += 1;
        for n in 1..=2 {
            let left = &before[before.len().saturating_sub(n)..];
            let right = &after[..n.min(after.len())];
            *contexts[slot].entry((false, left)).or_insert(0u32) += 1;
            *contexts[slot].entry((true, right)).or_insert(0u32) += 1;
        }
    });
    // The sum of shared frequencies rewards similar neighbors, regardless
    // of word popularity. Integer arithmetic keeps all tie breaks stable.
    let similarity = |a: usize, b: usize| -> u64 {
        let scale = |i: usize, n: u32| (u64::from(n) << 32) / u64::from(counts[i]);
        contexts[a]
            .iter()
            .filter_map(|(context, &n)| contexts[b].get(context).map(|&m| scale(a, n).min(scale(b, m))))
            .sum()
    };
    let mut remaining: Vec<_> = (0..words.len()).collect();
    let mut order = Vec::with_capacity(words.len());
    let mut scores = vec![0u64; words.len()];
    // Consecutive blocks of four usually share five leading bits.
    while !remaining.is_empty() {
        let (at, &i) = remaining.iter().enumerate().max_by_key(|&(_, &i)| (scores[i], Reverse(i))).unwrap();
        order.push(words[i]);
        remaining.swap_remove(at);
        // Choose the next group's first word using the previous group,
        // then let only its own members influence the remaining places.
        if order.len() % 4 == 1 {
            scores.fill(0);
        }
        for &j in &remaining {
            scores[j] += similarity(i, j);
        }
    }
    order
}
