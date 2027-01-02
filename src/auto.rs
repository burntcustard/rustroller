//! Select a decoder using measured speed estimates and complete ZIP sizes.

use crate::{
    BuildResult, CompressionParams, MAX_MEMORY_MIB, MIN_MEMORY_MIB, Page, render::table_layout, score::parallel,
};

// Mean Chrome decode times in ms across six games on a Ryzen 7 5800X3D.
// Each step doubles the budget from 32 MiB. Each estimate averages six game medians.
const REGULAR_MS: [f64; 7] = [401.18, 420.23, 450.78, 495.07, 565.68, 659.33, 750.38];
const FAST_MS: [f64; REGULAR_MS.len()] = [269.92, 285.95, 318.37, 364.1, 424.82, 523.83, 610.6];

// Interpolate only to rank intermediate layouts. Each input can have a
// different size ordering, so keep both decoders at every layout.
fn estimated_ms(mib: u32, fast: bool) -> f64 {
    let times = if fast { &FAST_MS } else { &REGULAR_MS };
    let i = ((mib / MIN_MEMORY_MIB).ilog2() as usize).min(times.len() - 2);
    let lower = MIN_MEMORY_MIB << i;
    times[i] + (times[i + 1] - times[i]) * f64::from(mib - lower) / f64::from(lower)
}

fn choices(mut params: CompressionParams) -> Result<Vec<(u32, bool)>, String> {
    let columns = params.columns();
    let mut previous = None;
    let mut budgets = Vec::new();
    // Resolving widths costs very little compared with building a ZIP. Keep
    // one representative per layout, preferring measured budgets when possible.
    for mib in MIN_MEMORY_MIB..=MAX_MEMORY_MIB {
        params.max_memory_mib = mib;
        params.context_bits = 0;
        params.resolve()?;
        let layout = table_layout(&params, columns);
        if previous.as_ref() != Some(&layout) {
            budgets.push(mib);
            previous = Some(layout);
        } else if mib.is_power_of_two() {
            let last = budgets.last_mut().unwrap();
            if !last.is_power_of_two() {
                *last = mib;
            }
        }
    }
    let mut trials: Vec<_> = budgets.into_iter().flat_map(|mib| [(mib, true), (mib, false)]).collect();
    trials.sort_by(|&(a, fast_a), &(b, fast_b)| estimated_ms(a, fast_a).total_cmp(&estimated_ms(b, fast_b)));
    Ok(trials)
}

impl Page<'_> {
    pub(crate) fn choose_decoder(
        &self,
        mut result: BuildResult,
        limit: usize,
        threads: usize,
        stopped: impl Fn() -> bool,
    ) -> Result<BuildResult, String> {
        if stopped()
            || result.params.fast_decode && result.params.max_memory_mib == MIN_MEMORY_MIB && result.zip.len() <= limit
        {
            return Ok(result);
        }

        // Reuse the compression parameters, including the exact rANS offset.
        // Replaying a saved winner must visit the same layouts in the same order.
        let params = result.params.clone();
        let trials = choices(params.clone())?;
        let rounds = std::mem::take(&mut result.scores.rounds);
        let mut opening = Some(result);
        let mut winner: Option<BuildResult> = None;
        // A single saved-parameter ZIP only uses one worker for Zopfli.
        // Try a few together, but always inspect them in estimated speed order.
        'search: for batch in trials.chunks(threads.min(4)) {
            let builds = parallel(batch.len(), threads, |i| {
                let (mib, fast) = batch[i];
                if (mib, fast) == (params.max_memory_mib, params.fast_decode) {
                    return Ok(None);
                }
                let trial =
                    CompressionParams { fast_decode: fast, max_memory_mib: mib, context_bits: 0, ..params.clone() };
                self.rebuild(trial, threads / batch.len()).map(Some)
            })?;
            let cancelled = stopped();
            for build in builds {
                let next = build.unwrap_or_else(|| opening.take().unwrap());
                if !cancelled && next.zip.len() <= limit {
                    winner = Some(next);
                    break 'search;
                }
                // Keep the faster trial on a tie, even for an unreachable target.
                if winner.as_ref().is_none_or(|best| next.zip.len() < best.zip.len()) {
                    winner = Some(next);
                }
            }
            if cancelled {
                // Compare the entire completed batch and the opening ZIP,
                // even if its layout comes later in the speed ranking.
                winner = winner.into_iter().chain(opening).min_by_key(|build| build.zip.len());
                break;
            }
        }
        let mut result = winner.unwrap();
        result.scores.rounds = rounds;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_between_decoder_batches_keeps_the_best_completed_zip() {
        let page = Page::parse_inline("<script>let x=1;x++</script>").unwrap();
        let regular = CompressionParams::initial_search(1024);
        let fast = CompressionParams { fast_decode: true, ..CompressionParams::initial_search(32) };
        let opening = page.rebuild(regular, 1).unwrap();
        let first = page.rebuild(fast, 1).unwrap();
        assert!(opening.zip.len() < first.zip.len());

        // Stop after the first fast layout. The opening can still be
        // waiting for its turn, or it can be the first layout itself.
        for (start, limit) in [(opening, first.zip.len()), (first, 1)] {
            let checks = std::cell::Cell::new(0);
            let stopped = || {
                checks.set(checks.get() + 1);
                checks.get() > 1
            };
            let expected = start.zip.clone();
            let result = page.choose_decoder(start, limit, 1, stopped).unwrap();
            assert_eq!(checks.get(), 2);
            assert_eq!(result.zip, expected);
        }
    }

    #[test]
    fn rank_distinct_layouts_including_intermediate_budgets() {
        let mut params = CompressionParams::initial_search(32);
        assert_eq!(MAX_MEMORY_MIB, MIN_MEMORY_MIB << (REGULAR_MS.len() - 1));
        for (fast, times) in [(false, REGULAR_MS), (true, FAST_MS)] {
            for (i, time) in times.into_iter().enumerate() {
                assert!((estimated_ms(32 << i, fast) - time).abs() < 1e-9);
            }
        }
        let trials = choices(params.clone()).unwrap();
        assert_eq!(trials[0], (32, true));
        assert!(trials.iter().any(|(mib, _)| !mib.is_power_of_two()));
        let mut seen = Vec::new();
        let mut last = 0.0;
        for (mib, fast) in trials {
            assert!((MIN_MEMORY_MIB..=MAX_MEMORY_MIB).contains(&mib));
            assert!(estimated_ms(mib, fast) >= last);
            last = estimated_ms(mib, fast);
            params.max_memory_mib = mib;
            params.context_bits = 0;
            params.resolve().unwrap();
            let key = (table_layout(&params, params.columns()), fast);
            assert!(!seen.contains(&key));
            seen.push(key);
        }
    }
}
