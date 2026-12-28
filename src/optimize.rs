// Screen candidate models before choosing how to spend the final ZIP searches.

use crate::{
    CompressionParams, Optimization,
    archive::OVERHEAD,
    html::Page,
    model::{Column, Features, Predictor, Property},
    prepare::{Prepared, Program},
    score::parallel,
};
use serde::Serialize;
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Proposals,
    Contexts,
    Predictors,
    Refine,
}

#[derive(Debug, Serialize)]
pub struct Round {
    pub phase: Phase,
    /// Compression parameters for each candidate, in the same order as the sizes.
    pub params: Vec<CompressionParams>,
    pub sizes: Vec<usize>,
    pub winner: usize,
}

// These short and long histories were selected by ranking complete ZIPs.
const FAMILIES: [&[u32]; 6] = [
    &[0, 1, 2, 3, 7, 14, 15, 25, 227, 255, 306, 405],
    &[0, 1, 2, 3, 11, 14, 20, 29, 39, 113, 226, 457],
    &[0, 1, 2, 3, 4, 15, 29, 42, 201, 346, 401, 487],
    &[0, 1, 2, 3, 7, 11, 15, 29, 58, 241, 291, 330],
    &[0, 1, 2, 3, 5, 14, 15, 29, 49, 227, 355, 453],
    &[0, 1, 2, 3, 7, 14, 15, 29, 227, 248, 355, 401],
];

fn contexts(base: &CompressionParams) -> Vec<CompressionParams> {
    use Property::*;
    let family =
        |p: &CompressionParams, sparse: &[u32]| CompressionParams { sparse_selectors: sparse.to_vec(), ..p.clone() };
    let mut trials = Vec::new();
    // Combine recent punctuation and the enclosing delimiter with the last
    // byte seen after a matching byte, pair or triple. Slots 0, 1 and 3 stay
    // fixed so all of these trials can share one table of predictions.
    let mut p = base.clone();
    p.init_contexts();
    p.context_selectors[2] = Column::classes(&[Punctuation, Kind], 511).code();
    p.context_selectors[6] = Column::classes(&[Closed, Open], 7).code();
    p.context_selectors[11] = Column::new(&[Byte, Open], 1).code();
    p.context_selectors[16] = Column::new(&[Kind, Triple], 0).code();
    for pair in [Column::new(&[Pair], 0), Column::new(&[Pair, Kind], 0)] {
        for (byte, extra) in [
            (Column::new(&[Byte, Word], 0), Column::new(&[Pair, Triple], 5)),
            (Column::new(&[Byte, Word], 0), Column::new(&[Open, Word], 0)),
            (Column::new(&[Byte, Kind], 0), Column::new(&[Open, Word], 0)),
            (Column::new(&[Byte, Kind], 0), Column::new(&[Pair], 6)),
        ] {
            p.context_selectors[12..15].copy_from_slice(&[byte.code(), pair.code(), extra.code()]);
            trials.extend(FAMILIES[..3].iter().map(|s| family(&p, s)));

            // Shorter histories pair the delimiter kind with both successor predictions.
            let mut q = p.clone();
            q.context_selectors[2] = Column::classes(&[Kind], 63).code();
            q.context_selectors[6] = Column::classes(&[Closed, Kind], 1).code();
            q.context_selectors[15] = Column::new(&[Pair, Triple], 1).code();
            trials.extend(FAMILIES[3..].iter().map(|s| family(&q, s)));
        }
    }
    trials
}

pub(crate) fn predictors(base: &CompressionParams) -> [CompressionParams; 9] {
    use Property::*;
    let mut base = base.clone();
    base.init_contexts();

    // Slots 0 and 3 feed the mixer's transition and stack rows. Try moving
    // delimiter information into each row, then into both together.
    let mut transition = base.clone();
    transition.context_selectors.swap(3, 7);
    transition.context_selectors[0] = Column::classes(&[Kind], 1).code();
    let mut stack = base.clone();
    stack.context_selectors[3] = Column::classes(&[Punctuation, Kind], 1).code();

    // When the mixer already knows the delimiter kind, spend more columns
    // on byte pairs, punctuation and the words inside the current brackets.
    let mut words = transition.clone();
    words.context_selectors[6] = Column::classes(&[Closed, Open], 1).code();
    words.context_selectors[7] = Column::classes(&[], 3).code();
    words.context_selectors[8] = Column::new(&[Punctuation, Kind], 0).code();
    words.context_selectors[9] = Column::new(&[Open, Word], 0).code();
    words.context_selectors[11] = Column::new(&[Byte, Word], 1).code();
    let mut brackets = transition.clone();
    brackets.context_selectors[4] = Column::classes(&[Kind], 3).code();
    brackets.context_selectors[6] = Column::classes(&[Closed, Open], 7).code();

    let mut both = stack.clone();
    both.context_selectors[0] = transition.context_selectors[0];
    both.context_selectors[2] = Column::classes(&[Punctuation, Kind], 511).code();
    both.context_selectors[6] = Column::classes(&[], 3).code();
    both.context_selectors[7] = Column::classes(&[], 31).code();
    both.context_selectors[8] = Column::new(&[Punctuation, Open], 0).code();
    both.context_selectors[9] = Column::new(&[Byte, Kind], 0).code();
    both.context_selectors[13] = Column::new(&[Pair], 0).code();

    // Also try smaller changes that preserve the original mixer histories.
    let mut open = base.clone();
    open.context_selectors[9] = Column::new(&[Open, Word], 0).code();
    let mut closed = base.clone();
    closed.context_selectors[6] = Column::classes(&[Closed, Open], 15).code();
    closed.context_selectors[7] = Column::classes(&[Punctuation, Kind], 0).code();
    let mut punctuation = base.clone();
    punctuation.context_selectors[8] = Column::new(&[Punctuation, Word], 0).code();

    [base, transition, stack, words, brackets, both, open, closed, punctuation]
}

impl CompressionParams {
    pub(crate) fn tuned(&self, count: u16, base: u32, rate: u32) -> Self {
        let rate = rate.clamp(120, 260);
        Self {
            model_max_count: count,
            model_recip_base_count: base,
            recip_learning_rate: rate,
            pair_recip_learning_rate: rate,
            ..self.clone()
        }
    }
}

// Try trading markers between frequent words, then replacing one of the
// later entries with either of the first two words outside the dictionary.
fn dictionary_orders(n: usize) -> [Vec<u8>; 3] {
    let mut orders = std::array::from_fn(|_| (0..n as u8).collect::<Vec<_>>());
    orders[0].swap(0, 3);
    orders[1][n - 5] = n as u8;
    orders[2][n - 4] = n as u8 + 1;
    orders
}

fn variations(phase: Phase, base: &CompressionParams) -> Vec<CompressionParams> {
    match phase {
        Phase::Refine => unreachable!("refinement uses its own candidate batches"),
        // Quote handling changes the normalized program and the available dictionary markers.
        Phase::Proposals => [0, 10, 30, 32]
            .into_iter()
            .flat_map(|num_abbreviations| {
                [1, 0].map(|dynamic_models| CompressionParams {
                    dynamic_models,
                    num_abbreviations,
                    sparse_selectors: FAMILIES[0].to_vec(),
                    lag3_pairs: false,
                    model_max_count: 63,
                    model_recip_base_count: 7,
                    pair_recip_learning_rate: 190,
                    recip_learning_rate: 190,
                    precision: 14,
                    ..base.clone()
                })
            })
            .collect(),
        Phase::Contexts => contexts(base),
        Phase::Predictors => predictors(base)
            .into_iter()
            .flat_map(|p| {
                // Extend the class history feeding the mixer from three bytes to four.
                let mut longer = p.tuned(50, 11, 190);
                longer.context_selectors[1] = Column::classes(&[], 15).code();
                let base = p.tuned(63, 8, 200);
                let mut first = p.tuned(50, 10, 200);
                if p.num_abbreviations < 5 {
                    return [base, p.tuned(50, 8, 200), first, p.tuned(40, 7, 210), longer];
                }
                let mut swap = base.clone();
                let mut second = base.clone();
                [swap.dictionary_order, first.dictionary_order, second.dictionary_order] =
                    dictionary_orders(p.num_abbreviations);
                [base, swap, first, second, longer]
            })
            .collect(),
    }
}

fn resolve_candidate(params: &mut CompressionParams) -> Result<(), String> {
    params.context_bits = 0;
    params.resolve()?;
    // The 12-selector families can cross a power-of-two boundary. Drop
    // a weak sparse history only if every other column gains a bit.
    let mut fewer = params.clone();
    fewer.sparse_selectors.remove(8);
    fewer.context_bits = 0;
    fewer.resolve()?;
    if fewer.context_bits > params.context_bits {
        *params = fewer;
    }
    Ok(())
}

// The first eight selectors fold bytes. The next nine use properties.
// The remaining sparse histories precede a fixed final word column.
pub(crate) fn order(page: &Page<'_>, html: &str, p: &mut CompressionParams, deep: bool) -> Option<u64> {
    let script = &html[page.prefix.len()..html.len() - page.suffix.len()];
    let end = script.find("`.split(0)")?;
    let start = script[..end].rfind("=`")? + 2;
    let range = page.prefix.len() + start..page.prefix.len() + end;
    // A final ( digit also sits next to a backtick. Include the end of the arrow function.
    let decoder = &html.as_bytes()[..page.prefix.len() + script.rfind("})(`")? + 4];
    let (bits, order) = zopfli::best_order(decoder, range, deep)?;
    if order.len() != 17 + p.sparse_selectors.len() {
        return None;
    }
    p.init_contexts();
    p.context_selectors = order[..17].iter().map(|&i| p.context_selectors[i]).collect();
    p.sparse_selectors = order[17..].iter().map(|&i| p.sparse_selectors[i - 17]).collect();
    Some(bits + 8 * OVERHEAD as u64)
}

pub(crate) fn estimate(
    html: &Page<'_>,
    input: &Prepared,
    f: &Features<'_>,
    params: &mut CompressionParams,
    reorder: bool,
) -> Result<(usize, Vec<i32>, String), String> {
    // The prefix does not depend on the payload. Finalize the predictor
    // order before mixing so we always sum in the decoder's order.
    let decoder = if reorder {
        let prefix = html.render(input, params, &[], &f.quotes)?;
        order(html, &prefix, params, true)
    } else {
        None
    };
    let masses = f.mix(params);
    let page = html.render(input, params, &masses, &f.quotes)?;
    // Use the reordered decoder’s refined bit count. Round only after adding both trailing blocks.
    let size = match decoder.and_then(|bits| zopfli::payload(page.as_bytes()).map(|(_, tail)| bits + tail)) {
        Some(bits) => bits.div_ceil(8) as usize,
        None => zopfli::estimate(page.as_bytes()) + OVERHEAD,
    };

    Ok((size, masses, page))
}

pub struct Finalist {
    pub params: CompressionParams,
    pub input: Prepared,
    pub masses: Vec<i32>,
    pub quotes: Vec<u8>,
}

pub struct Search {
    pub finalists: Vec<Finalist>,
    pub rounds: Vec<Round>,
}

pub fn discover(
    html: &Page<'_>,
    mut best: CompressionParams,
    threads: usize,
    level: Optimization,
) -> Result<Search, String> {
    // Use the tuned decoder in the fast search. Extended searches compare
    // transition layouts after choosing their predictor order.
    if level == Optimization::Fast {
        best.transition_selectors.push(0);
    }
    // Each quote mode has at most 128 seven-bit dictionary markers.
    // Keep prepared inputs stable so predictions can span search rounds.
    let programs = [const { OnceLock::new() }; 2];
    let prepared = [const { [const { OnceLock::new() }; 129] }; 2];
    let prepare = |params: &CompressionParams| {
        let mode = params.dynamic_models as usize;
        let program =
            programs[mode].get_or_init(|| Program::new(&html.source, mode != 0)).as_ref().map_err(Clone::clone)?;
        let n = params.num_abbreviations.min(128);
        let orders = prepared[mode][n].get_or_init(|| {
            let mut orders = vec![(Vec::new(), OnceLock::new())];
            if level == Optimization::Fast && n >= 5 {
                orders.extend(dictionary_orders(n).map(|order| (order, OnceLock::new())));
            }
            orders
        });
        let (order, input) =
            orders.iter().find(|(order, _)| *order == params.dictionary_order).ok_or("unknown dictionary order")?;
        Ok::<_, String>(input.get_or_init(|| program.abbreviate(n, order)))
    };
    let mut shared = None;
    let mut rounds = Vec::new();
    let predictors = Mutex::new(Vec::<Predictor>::new());
    let mut ranked = Mutex::new(Vec::with_capacity(4));

    let compute = |params: &CompressionParams, workers| {
        let input = prepare(params)?;
        let mut predictor = predictors.lock().unwrap().pop().unwrap_or_default();
        let features = predictor.features(params, input.code.as_bytes(), workers);
        predictors.lock().unwrap().push(predictor);
        features
    };

    use Phase::*;
    for phase in [Proposals, Contexts, Predictors] {
        // Longer searches branch from multiple context models before the
        // fast search spends time on selector order and terminal states.
        if level != Optimization::Fast && phase == Predictors {
            break;
        }
        let mut candidates = variations(phase, &best);
        if phase != Predictors {
            for params in &mut candidates {
                resolve_candidate(params)?;
            }
        }

        let mut common = best.clone();
        if phase == Contexts {
            // Predict the union once, keeping the width of each individual family.
            common.init_contexts();
            for params in &candidates {
                for &code in &params.context_selectors {
                    if !common.context_selectors.contains(&code) {
                        common.context_selectors.push(code);
                    }
                }
                common.sparse_selectors.extend_from_slice(&params.sparse_selectors);
            }
            common.sparse_selectors.sort_unstable();
            common.sparse_selectors.dedup();
        }

        // Reuse the selector union through the predictor round. A private
        // matrix may be live alongside it, so cap the shared one at 48 MiB.
        if matches!(phase, Contexts | Predictors)
            && shared.as_ref().is_none_or(|(previous, _)| !common.can_reuse(previous))
        {
            let limit = (48 * 1024 * 1024) / (7 * common.columns() * size_of::<u16>());
            if prepare(&common)?.code.len() <= limit {
                let features = compute(&common, threads)?;
                shared = Some((common, features));
            }
        }

        // Split spare workers across columns without exceeding the thread budget.
        let workers = (threads / candidates.len()).max(1);
        let measured = parallel(candidates.len(), threads, |i| {
            let params = &candidates[i];
            let input = prepare(params)?;
            let own;
            let f = match &shared {
                Some((common, features)) if params.can_reuse(common) => features,
                _ => {
                    own = compute(params, workers)?;
                    &own
                }
            };
            let mut params = params.clone();
            let (size, masses, page) = estimate(html, input, f, &mut params, phase == Predictors)?;
            // Different dictionary limits or unused quote models can produce
            // identical pages. Keep the earliest probe for each distinct page.
            let rank = (size, rounds.len(), i);
            let mut ranked = ranked.lock().unwrap();
            let at = ranked.partition_point(|(key, _, _)| *key < rank);
            if at < 4 {
                if let Some(previous) = ranked.iter().position(|(_, _, html)| *html == page) {
                    if previous < at {
                        return Ok((params, size));
                    }
                    ranked.remove(previous);
                }
                let candidate =
                    Finalist { params: params.clone(), input: input.clone(), masses, quotes: f.quotes.clone() };
                ranked.insert(at, (rank, candidate, page));
                ranked.truncate(4);
            }
            Ok((params, size))
        })?;

        let (candidates, sizes): (Vec<_>, Vec<_>) = measured.into_iter().unzip();
        let winner = (0..candidates.len()).min_by_key(|&i| sizes[i]).unwrap();
        best = ranked.get_mut().unwrap()[0].1.params.clone();
        rounds.push(Round { phase, params: candidates, sizes, winner });
    }

    let finalists = ranked.into_inner().unwrap().into_iter().map(|(_, finalist, _)| finalist).collect();
    Ok(Search { finalists, rounds })
}

#[test]
fn context_families_recheck_memory() {
    for limit in [1, 128, 250, 500, 1024] {
        let initial = CompressionParams::initial_search(limit);
        let base = variations(Phase::Proposals, &initial).remove(0);
        let mut seen = std::collections::HashSet::new();
        for mut params in std::iter::once(base.clone()).chain(contexts(&base)) {
            let selectors = &params.sparse_selectors;
            assert!(selectors.windows(2).all(|w| w[0] < w[1]));
            assert_eq!(selectors.len(), 12);
            resolve_candidate(&mut params).unwrap();
            let width = (params.sparse_selectors.len(), params.context_bits);
            match limit {
                250 => assert_eq!(width, (11, 22)),
                500 => assert_eq!(width, (11, 23)),
                1024 => assert_eq!(width, (12, 24)),
                _ => {}
            }
            assert!(params.context_bytes() <= u64::from(limit) * 1_000_000);
            assert!(seen.insert(params));
        }
        assert_eq!(seen.len(), 1 + 8 * FAMILIES.len());
    }
}
