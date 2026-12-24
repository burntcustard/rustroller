// Each round starts from the best complete page seen so far.

use crate::{
    CompressionParams,
    archive::OVERHEAD,
    html::Page,
    model::Predictor,
    prepare::{Prepared, prepare},
    score::parallel,
    selectors,
};
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet, hash_map::Entry},
    num::NonZeroU64,
    sync::{Mutex, OnceLock},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Proposals,
    Contexts,
    Abbreviations,
    Confidence,
    Refine,
    Neighbours,
    Predictors,
    Tune,
}

#[derive(Debug, Serialize)]
pub struct Round {
    pub phase: Phase,
    /// Compression parameters for each candidate, in the same order as the sizes.
    pub params: Vec<CompressionParams>,
    pub sizes: Vec<usize>,
    pub winner: usize,
}

fn proposals(base: &CompressionParams) -> Vec<CompressionParams> {
    let mut candidates = Vec::with_capacity(8);

    // Compare both miss rules before choosing contexts. Pair the ordinary
    // rule with a larger prior (1/10 vs 1/20), then test both rules again
    // at the winning prior during the confidence round.
    for (surprise, model_recip_base_count) in [(true, 20), (false, 10)] {
        for (rate, count, precision, abbrs) in
            [(800, 16, 14, 0), (1000, 32, 15, 8), (1000, 64, 14, 32), (1200, 32, 15, 32)]
        {
            candidates.push(CompressionParams {
                recip_learning_rate: rate,
                pair_recip_learning_rate: rate / 2,
                model_max_count: count,
                precision,
                num_abbreviations: abbrs,
                surprise,
                model_recip_base_count,
                ..base.clone()
            });
        }
    }

    candidates
}

fn variations(
    phase: Phase,
    base: &CompressionParams,
    input: Option<&Prepared>,
    threads: usize,
) -> Result<Vec<CompressionParams>, String> {
    let n = input.map_or(0, |p| p.max_abbreviations);
    let abbr = |num_abbreviations| CompressionParams { num_abbreviations, ..base.clone() };
    let mut candidates = Vec::new();

    match phase {
        Phase::Proposals => return Ok(proposals(base)),
        Phase::Contexts => {
            let code = &input.ok_or("missing initial proposal")?.code;
            for sparse_selectors in selectors::families(code.as_bytes(), base.recip_learning_rate, threads)? {
                candidates.push(CompressionParams { sparse_selectors, ..base.clone() });
            }
        }
        Phase::Abbreviations => {
            candidates.extend([0, 1, 2, 4, 8, n / 2, n].map(abbr));
            candidates.push(CompressionParams { dynamic_models: 0, ..base.clone() });
        }
        Phase::Confidence => {
            for surprise in [false, true] {
                for model_max_count in [16, 32, 64] {
                    candidates.push(CompressionParams { surprise, model_max_count, ..base.clone() });
                }
            }
        }
        Phase::Refine => {
            let p = base.precision;
            for precision in [p - 1, if p == 16 { 14 } else { p + 1 }] {
                candidates.push(CompressionParams { precision, ..base.clone() });
            }

            for factor in [1, 3] {
                let change = |n: u32| (n * factor).div_ceil(2);
                candidates.extend([
                    CompressionParams { recip_learning_rate: change(base.recip_learning_rate), ..base.clone() },
                    CompressionParams {
                        pair_recip_learning_rate: change(base.pair_recip_learning_rate),
                        ..base.clone()
                    },
                    CompressionParams { model_recip_base_count: change(base.model_recip_base_count), ..base.clone() },
                ]);
            }
        }
        Phase::Neighbours => {
            let k = base.num_abbreviations.min(n);
            for d in [-1, 1, -2, 2] {
                if let Some(i) = k.checked_add_signed(d).filter(|&i| i <= n) {
                    candidates.push(abbr(i));
                }
            }

            // A different dictionary can change the best prediction count.
            for model_max_count in [32, 64] {
                for d in [-1, 1] {
                    if let Some(i) = k.checked_add_signed(d).filter(|&i| i <= n) {
                        candidates.push(CompressionParams { model_max_count, ..abbr(i) });
                    }
                }
            }
        }
        Phase::Tune => {
            for sparse_selectors in selectors::neighbours(&base.sparse_selectors) {
                let parent = CompressionParams { sparse_selectors, ..base.clone() };
                // A wider family can change the context width. Try that
                // on its own before also changing the learning rates.
                if parent.sparse_selectors.len() > base.sparse_selectors.len() {
                    candidates.push(parent.clone());
                }
                // These combinations of confidence and precision worked well
                // together in a wider search. Equal rates save a multiplication
                // in the decoder.
                for (rate, miss_cap, model_recip_base_count, precision) in [(800, 3, 5, 15), (900, 2, 10, 16)] {
                    candidates.push(CompressionParams {
                        recip_learning_rate: rate,
                        pair_recip_learning_rate: rate,
                        miss_cap,
                        model_recip_base_count,
                        precision,
                        surprise: false,
                        model_max_count: 64,
                        ..parent.clone()
                    });
                }
            }
        }
        Phase::Predictors => {
            candidates.extend([
                CompressionParams { word_model: !base.word_model, ..base.clone() },
                CompressionParams { class_models: !base.class_models, ..base.clone() },
                CompressionParams { byte_successor: !base.byte_successor, ..base.clone() },
                CompressionParams { pair_successor: !base.pair_successor, ..base.clone() },
                CompressionParams { mixer_bias: !base.mixer_bias, ..base.clone() },
                CompressionParams { transition_model: !base.transition_model, ..base.clone() },
                CompressionParams { lag3_pairs: !base.lag3_pairs, ..base.clone() },
                CompressionParams { history: if base.history == 0 { 2 } else { 0 }, ..base.clone() },
                CompressionParams { miss_cap: if base.miss_cap == 0 { 2 } else { 0 }, surprise: false, ..base.clone() },
                CompressionParams { dynamic_models: 1 - base.dynamic_models, ..base.clone() },
                // The initial bias can be less helpful with a shared history row.
                CompressionParams { mixer_bias: false, history: 0, ..base.clone() },
                CompressionParams { byte_successor: false, pair_successor: false, ..base.clone() },
                CompressionParams { transition_model: false, lag3_pairs: false, ..base.clone() },
            ]);

            // Small scripts can save more bytes in the decoder than in the payload.
            if input.is_some_and(|p| p.code.len() > 4096) {
                return Ok(candidates);
            }
            for sparse_selectors in [vec![0], vec![0, 1], vec![0, 1, 3]] {
                candidates.push(CompressionParams {
                    sparse_selectors,
                    num_abbreviations: 0,
                    dynamic_models: 0,
                    max_memory_mb: base.max_memory_mb,
                    ..CompressionParams::default()
                });
            }
        }
    }

    Ok(candidates)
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
    let key = |params: &CompressionParams| (params.dynamic_models, params.num_abbreviations);
    let mut seen = HashSet::new();
    let mut prepared = HashMap::new();
    let mut rounds = Vec::new();
    let predictors = Mutex::new(Vec::<Predictor>::new());
    let mut ranked = Mutex::new(Vec::with_capacity(4));

    use Phase::*;
    // When a smaller decoder displaced the class models, toggle predictors
    // around the new winner instead of extending its sparse histories.
    for phase in [Proposals, Contexts, Abbreviations, Confidence, Refine, Neighbours, Predictors, Tune] {
        let phase = if phase == Tune && !best.class_models { Predictors } else { phase };
        let mut candidates = variations(phase, &best, prepared.get(&key(&best)), threads)?;

        // Different model counts can change how many context bits fit in memory.
        for params in &mut candidates {
            params.context_bits = 0;
            params.resolve()?;
            if let Entry::Vacant(e) = prepared.entry(key(params)) {
                e.insert(prepare(source, params.dynamic_models != 0, params.num_abbreviations)?);
            }
        }

        candidates.retain(|params| seen.insert(params.clone()));
        if candidates.is_empty() {
            continue;
        }

        let mut common = best.clone();
        if threads == 1 && phase == Contexts {
            // In a serial search, predict the union of the selector families only once.
            // Retain the original context width even though this temporary set is larger.
            common.sparse_selectors = candidates
                .iter()
                .filter(|params| params.context_bits == best.context_bits)
                .flat_map(|params| params.sparse_selectors.iter().copied())
                .collect();
            common.sparse_selectors.sort_unstable();
            common.sparse_selectors.dedup();
        }
        let shared = OnceLock::new();
        // A shared matrix can stay live alongside a private one. Bound the
        // extra allocation on large inputs, especially in WebAssembly. Search
        // models use one u16 prediction per bit in each seven-bit symbol.
        let share_limit = (32 * 1024 * 1024) / (7 * common.columns() * size_of::<u16>());
        let sizes = parallel(candidates.len(), threads, |i| {
            let params = &candidates[i];
            let input = &prepared[&key(params)];
            let compute = |params: &CompressionParams| {
                let mut predictor = predictors.lock().unwrap().pop().unwrap_or_default();
                let f = predictor.features(params, input.code.as_bytes(), 1);
                predictors.lock().unwrap().push(predictor);
                f
            };
            let own;
            // Changes to mixer weights or disabling individual predictors can
            // reuse the same input and prediction columns throughout a round.
            let f = if input.code.len() <= share_limit && params.can_reuse(&common) {
                shared.get_or_init(|| compute(&common)).as_ref().map_err(Clone::clone)?
            } else {
                own = compute(params)?;
                &own
            };
            let masses = f.mix(params);
            let page = html.render(input, params, &masses, &f.quotes)?;
            let size = zopfli::compress(NonZeroU64::MIN, page.as_bytes()).len() + OVERHEAD;

            // Different dictionary limits or unused quote models can produce
            // identical pages. Keep the earliest probe for each distinct page.
            let rank = (size, rounds.len(), i);
            let mut ranked = ranked.lock().unwrap();
            let at = ranked.partition_point(|(key, _, _)| *key < rank);
            if at < 4 {
                if let Some(previous) = ranked.iter().position(|(_, _, html)| *html == page) {
                    if previous < at {
                        return Ok(size);
                    }
                    ranked.remove(previous);
                }
                let candidate =
                    Finalist { params: params.clone(), input: input.clone(), masses, quotes: f.quotes.clone() };
                ranked.insert(at, (rank, candidate, page));
                ranked.truncate(4);
            }
            Ok(size)
        })?;

        let winner = (0..candidates.len()).min_by_key(|&i| sizes[i]).unwrap();
        best = ranked.get_mut().unwrap()[0].1.params.clone();
        rounds.push(Round { phase, params: candidates, sizes, winner });
    }

    let finalists = ranked.into_inner().unwrap().into_iter().map(|(_, finalist, _)| finalist).collect();
    Ok(Search { finalists, rounds })
}

#[test]
fn tune_keeps_the_ranked_width_limit_and_rechecks_memory() {
    let mut base = CompressionParams::initial_search(1024);
    base.resolve().unwrap();
    assert_eq!(base.context_bits, 24);

    let candidates = variations(Phase::Tune, &base, None, 1).unwrap();
    assert!(candidates.len() <= 8);
    let mut widened = false;
    for mut params in candidates {
        let selectors = &params.sparse_selectors;
        assert!(selectors.windows(2).all(|w| w[0] < w[1]));
        assert!(params.columns() <= 23);
        params.context_bits = 0;
        params.resolve().unwrap();
        assert!(params.context_bytes() <= 1_024_000_000);
        if params.columns() == 23 {
            assert_eq!(params.context_bits, 23);
            widened = true;
        }
    }
    assert!(widened);
}
