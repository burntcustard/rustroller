//! Select a decoder using measured speed estimates and complete ZIP sizes.

use crate::{BuildResult, CompressionParams, Page, render::table_layout, score::parallel};

// Six-game Chromium averages (ms) at 32, 64, ... 4,096 MB, from the memory
// benchmark. Interpolate only to rank intermediate layouts. Each input can
// have a different size ordering, so keep both decoders at every layout.
fn estimated_ms(mb: u32, fast: bool) -> f64 {
    let times = if fast { [167, 176, 194, 225, 245, 278, 335, 424] } else { [243, 254, 271, 296, 328, 367, 423, 511] };
    let i = (mb.ilog2() - 5).min(6) as usize;
    let lower = 32 << i;
    f64::from(times[i]) + f64::from(times[i + 1] - times[i]) * f64::from(mb - lower) / f64::from(lower)
}

fn choices(mut params: CompressionParams, source_len: usize) -> Result<Vec<(u32, bool)>, String> {
    let columns = params.columns();
    let mut previous = None;
    let mut budgets = Vec::new();
    // Resolving widths costs very little compared with building a ZIP. Keep
    // one representative per layout, preferring measured budgets when possible.
    for mb in 32u32..=4096 {
        params.max_memory_mb = mb;
        params.context_bits = 0;
        params.resolve_for_input(source_len)?;
        let layout = table_layout(&params, columns);
        if previous.as_ref() != Some(&layout) {
            budgets.push(mb);
            previous = Some(layout);
        } else if mb.is_power_of_two() {
            let last = budgets.last_mut().unwrap();
            if !last.is_power_of_two() {
                *last = mb;
            }
        }
    }
    let mut trials: Vec<_> = budgets.into_iter().flat_map(|mb| [(mb, true), (mb, false)]).collect();
    trials.sort_by(|&(a, fast_a), &(b, fast_b)| estimated_ms(a, fast_a).total_cmp(&estimated_ms(b, fast_b)));
    Ok(trials)
}

impl Page<'_> {
    pub(crate) fn choose_decoder(
        &self,
        mut result: BuildResult,
        limit: usize,
        threads: usize,
    ) -> Result<BuildResult, String> {
        if result.params.fast_decode && result.params.max_memory_mb == 32 && result.zip.len() <= limit {
            return Ok(result);
        }

        // Reuse the compression parameters, including the exact rANS offset.
        // Replaying a saved winner must visit the same layouts in the same order.
        let params = result.params.clone();
        let trials = choices(params.clone(), self.source.len())?;
        let rounds = std::mem::take(&mut result.scores.rounds);
        let mut opening = Some(result);
        let mut winner: Option<BuildResult> = None;
        // A single saved-parameter ZIP only uses one worker for Zopfli.
        // Try a few together, but always inspect them in estimated speed order.
        'search: for batch in trials.chunks(threads.min(4)) {
            let builds = parallel(batch.len(), threads, |i| {
                let (mb, fast) = batch[i];
                if (mb, fast) == (params.max_memory_mb, params.fast_decode) {
                    return Ok(None);
                }
                let trial =
                    CompressionParams { fast_decode: fast, max_memory_mb: mb, context_bits: 0, ..params.clone() };
                self.rebuild(trial, threads / batch.len()).map(Some)
            })?;
            for build in builds {
                let next = build.unwrap_or_else(|| opening.take().unwrap());
                if next.zip.len() <= limit {
                    winner = Some(next);
                    break 'search;
                }
                // Keep the faster trial on a tie, even for an unreachable target.
                if winner.as_ref().is_none_or(|best| next.zip.len() < best.zip.len()) {
                    winner = Some(next);
                }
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
    fn rank_distinct_layouts_including_intermediate_budgets() {
        let mut params = CompressionParams::initial_search(32);
        let trials = choices(params.clone(), 32_000).unwrap();
        assert_eq!(trials[0], (32, true));
        assert!(trials.iter().any(|(mb, _)| !mb.is_power_of_two()));
        let mut seen = Vec::new();
        let mut last = 0.0;
        for (mb, fast) in trials {
            assert!(estimated_ms(mb, fast) >= last);
            last = estimated_ms(mb, fast);
            params.max_memory_mb = mb;
            params.context_bits = 0;
            params.resolve_for_input(32_000).unwrap();
            let key = (table_layout(&params, params.columns()), fast);
            assert!(!seen.contains(&key));
            seen.push(key);
        }
    }
}
