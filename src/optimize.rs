// Each round starts from the best complete page seen so far.

use crate::{
    CompressionParams,
    archive::OVERHEAD,
    html::Page,
    model::{Column, Predictor, Property},
    prepare::{Prepared, Program},
    score::parallel,
};
use serde::Serialize;
use std::{
    num::NonZeroU64,
    sync::{Mutex, OnceLock},
};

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
const FAMILIES: [&[u32]; 3] = [
    &[0, 1, 2, 3, 7, 11, 14, 29, 49, 101, 226, 401],
    &[0, 1, 2, 3, 7, 15, 29, 42, 201, 255, 305, 402],
    &[0, 1, 2, 3, 7, 14, 15, 29, 201, 255, 305, 402],
];

fn contexts(base: &CompressionParams) -> Vec<CompressionParams> {
    use Property::*;
    let family =
        |p: &CompressionParams, sparse: &[u32]| CompressionParams { sparse_selectors: sparse.to_vec(), ..p.clone() };
    // The winning dictionary proposal already tested the first family.
    let mut trials: Vec<_> = FAMILIES[1..].iter().map(|s| family(base, s)).collect();
    // Combine recent punctuation and the enclosing delimiter with the last
    // byte seen after a matching byte, pair or triple. Slots 1 and 3 stay
    // fixed so all of these trials can share one table of predictions.
    let mut p = base.clone();
    p.init_contexts();
    p.context_selectors[2] = Column::classes(&[Punctuation, Kind], 511).code();
    p.context_selectors[11] = Column::new(&[Byte, Open], 1).code();
    p.context_selectors[16] = Column::new(&[Kind, Triple], 0).code();
    for pair in [Column::new(&[Pair], 0), Column::new(&[Pair, Kind], 0)] {
        for byte in [Column::new(&[Byte, Word], 0), Column::new(&[Byte, Kind], 0)] {
            for extra in [Column::new(&[Pair], 6), Column::new(&[Pair, Triple], 5), Column::new(&[Open, Word], 0)] {
                p.context_selectors[12..15].copy_from_slice(&[byte.code(), pair.code(), extra.code()]);
                trials.extend(FAMILIES.map(|s| family(&p, s)));
            }
        }
    }
    trials
}

fn predictors(base: &CompressionParams) -> Vec<CompressionParams> {
    // Equal learning rates save a multiplication in the decoder.
    let rate = |p: &CompressionParams, rate| CompressionParams {
        recip_learning_rate: rate,
        pair_recip_learning_rate: rate,
        ..p.clone()
    };
    let mut trials: Vec<_> =
        (160..=200).step_by(5).filter(|&r| r != base.recip_learning_rate).map(|r| rate(base, r)).collect();
    for model_recip_base_count in [6, 7, 8, 10] {
        trials.extend([180, 190].map(|r| CompressionParams {
            model_max_count: 50,
            model_recip_base_count,
            ..rate(base, r)
        }));
    }

    // The second mixer history can use punctuation with either the full
    // enclosing delimiter context or just the kind of delimiter.
    let mut open = base.clone();
    open.init_contexts();
    let mut kind = open.clone();
    open.context_selectors.swap(3, 7);
    kind.context_selectors[3] = Column::classes(&[Property::Punctuation, Property::Kind], 1).code();
    for p in [open, kind] {
        trials.extend([170, 180, 185, 190].map(|r| rate(&p, r)));
    }
    trials
}

fn variations(phase: Phase, base: &CompressionParams) -> Vec<CompressionParams> {
    match phase {
        Phase::Refine => unreachable!("refinement follows a complete build"),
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
                    pair_recip_learning_rate: 180,
                    recip_learning_rate: 180,
                    precision: 14,
                    ..base.clone()
                })
            })
            .collect(),
        Phase::Contexts => contexts(base),
        Phase::Predictors => predictors(base),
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

// In the short selector representation, each set bit contributes one
// digit and each word has a zero separator. Only inspect the generated script.
pub(crate) fn order(page: &Page<'_>, html: &str, p: &mut CompressionParams, seed: u64, deep: bool) -> Option<u64> {
    let script = &html[page.prefix.len()..html.len() - page.suffix.len()];
    let end = page.prefix.len() + script.find("0w'.split(0)")?;
    let len = p.sparse_selectors.iter().map(|m| m.count_ones() as usize + 1).sum::<usize>() - 1;
    let (bits, indices) = zopfli::best_order(html.as_bytes(), end.checked_sub(len)?..end, seed, deep)?;
    if indices.len() != p.sparse_selectors.len() {
        return None;
    }
    p.sparse_selectors = indices.into_iter().map(|i| p.sparse_selectors[i]).collect();
    Some(bits + 8 * OVERHEAD as u64)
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

pub fn discover(source: &str, html: &Page<'_>, mut best: CompressionParams, threads: usize) -> Result<Search, String> {
    // Each quote mode has at most 128 seven-bit dictionary markers.
    // Keep prepared inputs stable so predictions can span search rounds.
    let programs = [const { OnceLock::new() }; 2];
    let prepared = [const { [const { OnceLock::new() }; 129] }; 2];
    let prepare = |params: &CompressionParams| {
        let mode = params.dynamic_models as usize;
        let program = programs[mode].get_or_init(|| Program::new(source, mode != 0)).as_ref().map_err(Clone::clone)?;
        let n = params.num_abbreviations.min(128);
        Ok::<_, String>(prepared[mode][n].get_or_init(|| program.abbreviate(n, &[])))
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
        // matrix may be live alongside it, so cap the shared one at 32 MiB.
        if matches!(phase, Contexts | Predictors)
            && shared.as_ref().is_none_or(|(previous, _)| !common.can_reuse(previous))
        {
            let limit = (32 * 1024 * 1024) / (7 * common.columns() * size_of::<u16>());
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
            let mut masses = f.mix(&params);
            let mut page = html.render(input, &params, &masses, &f.quotes)?;
            // Reordering predictors changes floating-point addition order.
            // Compute the exact masses again before scoring the new decoder.
            if phase == Predictors && order(html, &page, &mut params, 114731 + i as u64, false).is_some() {
                masses = f.mix(&params);
                page = html.render(input, &params, &masses, &f.quotes)?;
            }
            let size = zopfli::compress(NonZeroU64::MIN, page.as_bytes()).len() + OVERHEAD;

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
        assert_eq!(seen.len(), 13 * FAMILIES.len());
    }
}
