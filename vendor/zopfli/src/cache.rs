// Modified for Rustroller: cache only the multi-pass, low-memory parser.
use crate::hash::Hash;
use crate::lz77::longest_match;
use crate::util::CACHE_LENGTH;

pub struct MatchCache {
    start: usize,
    // First run and run count. Empty input positions can have zero runs.
    slots: Vec<(u32, u8)>,
    runs: Vec<(u16, u16)>,
}

const UNKNOWN: u8 = u8::MAX;

impl MatchCache {
    pub fn new(start: usize, end: usize) -> Self {
        Self { start, slots: vec![(0, UNKNOWN); end - start], runs: Vec::new() }
    }

    pub fn lookup(&mut self, h: &Hash, data: &[u8], pos: usize, sub: &mut [u16]) -> u16 {
        let slot = &mut self.slots[pos - self.start];
        let (first, count) = *slot;
        if count != UNKNOWN {
            let mut len = 0;
            for &(end, dist) in &self.runs[first as usize..][..count as usize] {
                sub[len..=end as usize].fill(dist);
                len = end as usize + 1;
            }
            return len.saturating_sub(1) as u16;
        }

        let m = longest_match(h, data, pos, Some(sub));
        let first = self.runs.len();
        let len = m.value as usize;
        // Consecutive lengths often share one distance. Limit memory for
        // pathological prefixes by searching again if we exceed the cap.
        for i in 3..=len {
            if i == len || sub[i] != sub[i + 1] {
                if self.runs.len() - first == CACHE_LENGTH {
                    self.runs.truncate(first);
                    return m.value;
                }
                self.runs.push((i as u16, sub[i]));
            }
        }
        *slot = (first as u32, (self.runs.len() - first) as u8);
        m.value
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::{MAX_MATCH, WINDOW};

    #[test]
    fn cached_distances_match_prefixes_at_block_tail_and_window_wrap() {
        let data = b"abcdabcabcXYabcXYZabcdabcdabcdef".repeat(1100);
        let mut h = Hash::new();
        h.reset_for(&data, 0);
        for i in 0..data.len() {
            h.update(&data, i);
        }
        // Reuse a dirty hash with a nonzero block start.
        let start = 13;
        h.reset_for(&data, start);
        let mut cache = MatchCache::new(start, data.len());
        let mut sub = [0; MAX_MATCH + 1];
        for i in start..data.len() {
            h.update(&data, i);
            if i % 55 != 0 && i + MAX_MATCH < data.len() {
                continue;
            }
            let len = cache.lookup(&h, &data, i, &mut sub) as usize;
            if len < 3 {
                continue;
            }
            sub.fill(0);
            assert_eq!(cache.lookup(&h, &data, i, &mut sub) as usize, len);
            for n in [3, len.div_ceil(2).max(3), len] {
                let nearest = (1..=i.min(WINDOW)).find(|&d| data[i - d..i - d + n] == data[i..i + n]);
                assert_eq!(nearest, Some(sub[n] as usize));
            }
        }
    }

    #[test]
    fn cache_overflow_recomputes_all_distances() {
        let prefix = b"abcdefghijklmnopqrst";
        let mut data = vec![b'x'; 33000];
        for n in (3..=14).rev() {
            data.extend_from_slice(&prefix[..n]);
            data.push(b'!');
        }
        let pos = data.len();
        data.extend_from_slice(prefix);
        let mut h = Hash::new();
        h.reset_for(&data, pos);
        h.update(&data, pos);
        let mut cache = MatchCache::new(pos, data.len());
        for _ in 0..2 {
            let mut sub = [0; MAX_MATCH + 1];
            assert_eq!(cache.lookup(&h, &data, pos, &mut sub), 14);
            assert_eq!(cache.slots[0].1, UNKNOWN);
            let mut distance = 0;
            for (len, &dist) in sub.iter().enumerate().take(15).skip(3) {
                distance += len + 1;
                assert_eq!(dist as usize, distance);
            }
        }
    }
}
