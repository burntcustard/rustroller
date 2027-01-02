// The nine derangements in tie order, with one source per destination.
const MOVES: [[usize; 4]; 9] = [
    [1, 0, 3, 2],
    [1, 2, 3, 0],
    [1, 3, 0, 2],
    [2, 0, 3, 1],
    [2, 3, 0, 1],
    [2, 3, 1, 0],
    [3, 0, 1, 2],
    [3, 2, 0, 1],
    [3, 2, 1, 0],
];

pub(super) fn rank(markers: &[u8], similarity: &[[u16; 2]], keep: usize) -> Vec<Vec<usize>> {
    let n = markers.len();
    assert!((4..=36).contains(&n) && (1..=8).contains(&keep) && similarity.len() == n * n);
    // Pack both signed sums into one integer. Even 4 * 35 pairs plus
    // six double corrections at 6 * 65535 each fit in 27 signed bits.
    let scores: Vec<_> = similarity.iter().map(|&[x, y]| i64::from(x) + (i64::from(y) << 32)).collect();
    let score = |i: usize, j: usize| scores[i * n + j];
    let prefix = |i: usize, j: usize| i64::from((markers[i] ^ markers[j]).leading_zeros() - 1);
    // Gain from changing just destination i to source s, with all other
    // positions fixed. The diagonal of the similarity table may be nonzero.
    let mut gain = vec![0i64; n * n];
    for i in 0..n {
        for s in 0..n {
            gain[i * n + s] = (0..n).filter(|&j| j != i).map(|j| prefix(i, j) * (score(s, j) - score(i, j))).sum();
        }
    }
    let mut best = [vec![(i32::MIN, [0; 4], [0; 4]); keep], vec![(i32::MIN, [0; 4], [0; 4]); keep]];
    // Visit ties in ascending (d,c,b,a) order, then by source permutation.
    for d in 3..n {
        for c in 2..d {
            for b in 1..c {
                for a in 0..b {
                    let pos = [a, b, c, d];
                    for indices in MOVES {
                        let src = indices.map(|i| pos[i]);
                        let mut value = 0;
                        for i in 0..4 {
                            let (x, s) = (pos[i], src[i]);
                            value += gain[x * n + s];
                            // Replace the two single changes for this pair
                            // by their joint change.
                            for j in 0..i {
                                let (y, t) = (pos[j], src[j]);
                                value += prefix(x, y) * (score(s, t) - score(s, y) - score(t, x) + score(y, x));
                            }
                        }
                        // A negative low score borrows one from the high word.
                        let gains = [value as i32, ((value + (1 << 31)) >> 32) as i32];
                        for (list, g) in best.iter_mut().zip(gains) {
                            if g > list[keep - 1].0 {
                                let index = list.partition_point(|r| r.0 >= g);
                                list[index..].rotate_right(1);
                                list[index] = (g, pos, src);
                            }
                        }
                    }
                }
            }
        }
    }
    best.into_iter()
        .flatten()
        .map(|(_, pos, src)| {
            let mut order = (0..n).collect::<Vec<_>>();
            for (i, s) in pos.into_iter().zip(src) {
                order[i] = s;
            }
            order
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::rank;

    #[test]
    fn ties_prefer_earlier_sources_and_positions() {
        let markers = [0, 1, 3, 9, 19, 32, 65, 100, 104, 127];
        let mut scores = [[0; 2]; 100];
        for i in 0..10 {
            scores[i * 11] = [u16::MAX, i as u16];
        }
        let best = rank(&markers, &scores, 3);
        assert_eq!(best[..3], best[3..]);
        for (order, head) in best.iter().zip([[1, 0, 3, 2], [1, 2, 3, 0], [1, 3, 0, 2]]) {
            assert_eq!(order[..4], head);
            assert_eq!(order[4..], [4, 5, 6, 7, 8, 9]);
        }
    }

    #[test]
    fn gains_match_full_pair_scores() {
        // Score all five possible sets of four from scratch. Check both
        // signed gain lanes even when a low-word loss borrows from the high.
        let markers = [0u8, 2, 5, 6, 31];
        let similarity: Vec<_> = (0..25usize)
            .map(|k| {
                let (i, j) = (k / 5, k % 5);
                [((i + 1) * (j + 1) * 11437) as u16, ((i ^ j) * 23457) as u16]
            })
            .collect();
        let best = rank(&markers, &similarity, 3);
        for metric in 0..2 {
            let score = |order: &[usize]| {
                let mut sum = 0;
                for i in 0..5 {
                    for j in 0..i {
                        let bits = (markers[i] ^ markers[j]).leading_zeros() - 1;
                        sum += bits * u32::from(similarity[order[i] * 5 + order[j]][metric]);
                    }
                }
                sum
            };
            let mut all = Vec::new();
            for fixed in 0..5 {
                let pos: Vec<_> = (0..5).filter(|&i| i != fixed).collect();
                for sources in super::MOVES {
                    let mut order = [0, 1, 2, 3, 4];
                    for (i, src) in sources.into_iter().enumerate() {
                        order[pos[i]] = pos[src];
                    }
                    all.push(score(&order));
                }
            }
            all.sort_unstable_by(|a, b| b.cmp(a));
            for i in 0..3 {
                assert_eq!(score(&best[metric * 3 + i]), all[i]);
            }
        }
    }
}
