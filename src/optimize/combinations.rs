//! Find the cheapest simultaneous selector changes under the additive
//! estimate. Only the shortlist needs the adaptive mixer and ZIP search.

use std::collections::BinaryHeap;

pub(crate) type Swap = (usize, usize);
pub(crate) type Estimate = (f32, Swap);

// Preserve ranking order on ties. Two edits cannot write the same slot
// or reuse the same replacement.
pub(crate) fn pairs(swaps: &[Swap], limit: usize) -> impl Iterator<Item = [Swap; 2]> {
    swaps
        .iter()
        .take(limit)
        .enumerate()
        .flat_map(|(i, &a)| swaps[..i].iter().filter_map(move |&b| (a.0 != b.0 && a.1 != b.1).then_some([a, b])))
}

struct Position {
    slot: usize,
    choices: Vec<(i64, usize)>,
}

struct Search {
    best: BinaryHeap<(i64, u32)>,
    keep: usize,
    // Shared prediction tables have at most 255 columns.
    used: [bool; 256],
}

impl Search {
    // The running cost includes the cheapest choice in each remaining
    // position. Ignoring conflicts can only make this bound more optimistic.
    fn visit(&mut self, rows: &[Position], cost: i64, code: u32, edits: usize) {
        let Some((row, rest)) = rows.split_last() else {
            if edits >= 2 {
                if self.best.len() == self.keep {
                    self.best.pop();
                }
                self.best.push((cost, code));
            }
            return;
        };
        for (i, &(price, replacement)) in row.choices.iter().enumerate() {
            let bound = cost + price - row.choices[0].0;
            let id = code << 3 | i as u32;
            // Each unchosen position occupies three low bits. The smallest
            // completion wins a tie, so later siblings cannot win either.
            if self.best.len() == self.keep && (bound, id << (3 * rest.len())) >= *self.best.peek().unwrap() {
                break;
            }
            if replacement == usize::MAX {
                self.visit(rest, bound, id, edits);
            } else if !self.used[replacement] {
                self.used[replacement] = true;
                self.visit(rest, bound, id, edits + 1);
                self.used[replacement] = false;
            }
        }
    }
}

// The pool excludes the current columns. A replacement can therefore
// conflict only with another replacement. Singles compete separately.
pub(crate) fn shortlist(ranked: &[Estimate], keep: usize) -> Vec<Vec<Swap>> {
    if keep == 0 {
        return Vec::new();
    }
    let mut rows = Vec::<Position>::new();
    for &(cost, (slot, replacement)) in ranked {
        let row = if let Some(row) = rows.iter_mut().find(|r| r.slot == slot) {
            row
        } else if rows.len() < 10 {
            rows.push(Position { slot, choices: vec![(0, usize::MAX)] });
            rows.last_mut().unwrap()
        } else {
            continue;
        };
        if row.choices.len() < 8 {
            // Keep integer bounds and comparisons exact even for negative estimates.
            row.choices.push(((cost * 8192.).round() as i32 as i64, replacement));
        }
    }
    for row in &mut rows {
        row.choices.sort_unstable();
    }
    let mut search = Search { best: BinaryHeap::new(), keep, used: [false; 256] };
    let minimum = rows.iter().map(|r| r.choices[0].0).sum();
    search.visit(&rows, minimum, 0, 0);
    search
        .best
        .into_sorted_vec()
        .into_iter()
        .map(|(_, code)| {
            rows.iter()
                .enumerate()
                .filter_map(|(i, row)| {
                    let (_, replacement) = row.choices[((code >> (3 * i)) & 7) as usize];
                    (replacement != usize::MAX).then_some((row.slot, replacement))
                })
                .collect()
        })
        .collect()
}

#[test]
fn matches_exhaustive_search_with_conflicts_and_ties() {
    // Opening and extended searches take the same compatible pairs in order.
    let singles = [(0, 1), (1, 1), (0, 2), (2, 3)];
    assert_eq!(pairs(&singles, 3).collect::<Vec<_>>(), [[(0, 2), (1, 1)]]);
    assert_eq!(pairs(&singles, 4).count(), 4);

    // Enumerate all three choices per position. Slot 1 and slot 2 share a
    // replacement and zero costs tie the unchanged choice.
    let prices = [[-4, -1, 0], [-3, 0, 0], [-2, 0, 1], [0, 2, 3]];
    let candidates = [[0, 1, 256], [2, 3, 256], [2, 256, 4], [256, 0, 5]];
    let mut ranked = vec![];
    for i in 0..4 {
        for j in 0..3 {
            if candidates[i][j] != 256 {
                ranked.push((prices[i][j] as f32, (i, candidates[i][j])));
            }
        }
    }
    ranked.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut expected = vec![];
    for mut code in 0..81 {
        let mut cost = 0;
        let mut edits = vec![];
        for i in 0..4 {
            let j = code % 3;
            code /= 3;
            let new = candidates[i][j];
            if new != 256 {
                if edits.iter().any(|&(_, v)| v == new) {
                    edits.clear();
                    break;
                }
                edits.push((i, new));
                cost += prices[i][j];
            }
        }
        if edits.len() >= 2 {
            expected.push((cost, edits));
        }
    }
    expected.sort_by_key(|x| x.0);
    for keep in [1, 6, 16, 64] {
        let best: Vec<_> = expected.iter().take(keep).map(|(_, edits)| edits.clone()).collect();
        assert_eq!(shortlist(&ranked, keep), best);
    }
}

#[test]
fn full_grid_can_keep_most_slots_unchanged() {
    // Seven replacements plus the original at ten positions. All edits
    // cost something, so the best combination uses only the cheapest two.
    let ranked: Vec<_> = (0..70).map(|i| ((i + 1) as f32, (i % 10, i))).collect();
    let best = shortlist(&ranked, 4);
    assert_eq!(best.len(), 4);
    assert_eq!(best[0], [(0, 0), (1, 1)]);
    assert_eq!(best[1], [(0, 0), (2, 2)]);
}
