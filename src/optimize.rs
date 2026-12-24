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
}

#[derive(Debug, Serialize)]
pub struct Round {
    pub phase: Phase,
    pub models: Vec<CompressionParams>,
    pub sizes: Vec<usize>,
    pub winner: usize,
}

fn proposals(base: &CompressionParams) -> Vec<CompressionParams> {
    let mut models = Vec::with_capacity(16);

    // Compare both miss rules before choosing contexts. Pair the ordinary
    // rule with a larger prior (1/10 vs 1/20), then test both rules again
    // at the winning prior during the confidence round.
    for (surprise, model_recip_base_count) in [(true, 20), (false, 10)] {
        for (rate, count, precision, abbrs) in [
            (800, 16, 14, 0),
            (1000, 32, 15, 8),
            (1000, 64, 14, 16),
            (1000, 64, 14, 32),
            (1000, 64, 14, 64),
            (1200, 32, 15, 32),
            (1200, 32, 15, 64),
            (1500, 16, 13, 8),
        ] {
            models.push(CompressionParams {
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

    models
}

fn variations(
    phase: Phase,
    base: &CompressionParams,
    input: Option<&Prepared>,
    threads: usize,
) -> Result<Vec<CompressionParams>, String> {
    let n = input.map_or(0, |p| p.max_abbreviations);
    let abbr = |num_abbreviations| CompressionParams { num_abbreviations, ..base.clone() };
    let mut models = Vec::new();

    match phase {
        Phase::Proposals => return Ok(proposals(base)),
        Phase::Contexts => {
            let code = &input.ok_or("missing initial proposal")?.code;
            for sparse_selectors in selectors::families(code.as_bytes(), base.recip_learning_rate, threads)? {
                models.push(CompressionParams { sparse_selectors, ..base.clone() });
            }
        }
        Phase::Abbreviations => {
            models.extend([0, 1, 2, 4, 8, n / 2, n].map(abbr));
            models.push(CompressionParams { dynamic_models: 0, ..base.clone() });
        }
        Phase::Confidence => {
            for surprise in [false, true] {
                for model_max_count in [4, 16, 32, 64] {
                    models.push(CompressionParams { surprise, model_max_count, ..base.clone() });
                }
            }
        }
        Phase::Refine => {
            let p = base.precision;
            for precision in [p - 1, if p == 16 { 14 } else { p + 1 }] {
                models.push(CompressionParams { precision, ..base.clone() });
            }

            for factor in [1, 3] {
                let change = |n: u32| (n * factor).div_ceil(2);
                models.extend([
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
            for d in [-1, 1, -2, 2, -3, 3, -4, 4] {
                if let Some(i) = k.checked_add_signed(d).filter(|&i| i <= n) {
                    models.push(abbr(i));
                }
            }

            // A different dictionary can change the best prediction count.
            for model_max_count in [16, 32, 64] {
                for d in [-1, 1] {
                    if let Some(i) = k.checked_add_signed(d).filter(|&i| i <= n) {
                        models.push(CompressionParams { model_max_count, ..abbr(i) });
                    }
                }
            }
        }
        Phase::Predictors => {
            models.extend([
                CompressionParams { word_model: !base.word_model, ..base.clone() },
                CompressionParams { class_models: !base.class_models, ..base.clone() },
                CompressionParams { byte_successor: !base.byte_successor, ..base.clone() },
                CompressionParams { pair_successor: !base.pair_successor, ..base.clone() },
                CompressionParams { mixer_bias: !base.mixer_bias, ..base.clone() },
                CompressionParams { transition_model: !base.transition_model, ..base.clone() },
                CompressionParams { lag3_model: !base.lag3_model, ..base.clone() },
                CompressionParams { history: if base.history == 0 { 2 } else { 0 }, ..base.clone() },
                CompressionParams { miss_cap: if base.miss_cap == 0 { 2 } else { 0 }, surprise: false, ..base.clone() },
                CompressionParams { dynamic_models: 1 - base.dynamic_models, ..base.clone() },
                // The initial bias can be less helpful with a shared history row.
                CompressionParams { mixer_bias: false, history: 0, ..base.clone() },
                CompressionParams { byte_successor: false, pair_successor: false, ..base.clone() },
                CompressionParams { transition_model: false, lag3_model: false, ..base.clone() },
            ]);

            // Small scripts can save more bytes in the decoder than in the payload.
            for sparse_selectors in [vec![0], vec![0, 1], vec![0, 1, 3]] {
                models.push(CompressionParams {
                    sparse_selectors,
                    num_abbreviations: 0,
                    dynamic_models: 0,
                    max_memory_mb: base.max_memory_mb,
                    ..CompressionParams::default()
                });
            }
        }
    }

    Ok(models)
}

pub struct Finalist {
    pub model: CompressionParams,
    pub input: Prepared,
    pub masses: Vec<i32>,
    pub quotes: Vec<u8>,
}

pub struct Search {
    pub finalists: Vec<Finalist>,
    pub rounds: Vec<Round>,
}

pub fn discover(source: &str, html: &Page<'_>, mut best: CompressionParams, threads: usize) -> Result<Search, String> {
    let key = |o: &CompressionParams| (o.dynamic_models, o.num_abbreviations);
    let mut seen = HashSet::new();
    let mut prepared = HashMap::new();
    let mut rounds = Vec::new();
    let predictors = Mutex::new(Vec::<Predictor>::new());
    let mut ranked = Mutex::new(Vec::with_capacity(4));

    use Phase::*;
    // Repeat the toggles around an improved model. If nothing changed, the
    // seen set skips the second round without running any predictors.
    for phase in [Proposals, Contexts, Abbreviations, Confidence, Refine, Neighbours, Predictors, Predictors] {
        let mut models = variations(phase, &best, prepared.get(&key(&best)), threads)?;

        // Different model counts can change how many context bits fit in memory.
        for o in &mut models {
            o.context_bits = 0;
            o.resolve()?;
            if let Entry::Vacant(e) = prepared.entry(key(o)) {
                e.insert(prepare(source, o.dynamic_models != 0, o.num_abbreviations)?);
            }
        }

        models.retain(|o| seen.insert(o.clone()));
        if models.is_empty() {
            continue;
        }

        let mut common = best.clone();
        if threads == 1 && phase == Contexts {
            // In a serial search, predict the union of the selector families only once.
            // Retain the original context width even though this temporary set is larger.
            common.sparse_selectors = models
                .iter()
                .filter(|o| o.context_bits == best.context_bits)
                .flat_map(|o| o.sparse_selectors.iter().copied())
                .collect();
            common.sparse_selectors.sort_unstable();
            common.sparse_selectors.dedup();
        }
        let shared = OnceLock::new();
        // A shared matrix can stay live alongside a private one. Bound the
        // extra allocation on large inputs, especially in WebAssembly. Search
        // models use one u16 prediction per bit in each seven-bit symbol.
        let share_limit = (32 * 1024 * 1024) / (7 * common.columns() * size_of::<u16>());
        let sizes = parallel(models.len(), threads, |i| {
            let o = &models[i];
            let input = &prepared[&key(o)];
            let compute = |s: &CompressionParams| {
                let mut predictor = predictors.lock().unwrap().pop().unwrap_or_default();
                let f = predictor.features(s, input.code.as_bytes());
                predictors.lock().unwrap().push(predictor);
                f
            };
            let own;
            // Changes to mixer weights or disabling individual predictors can
            // reuse the same input and prediction columns throughout a round.
            let f = if input.code.len() <= share_limit && o.can_reuse(&common) {
                shared.get_or_init(|| compute(&common)).as_ref().map_err(Clone::clone)?
            } else {
                own = compute(o)?;
                &own
            };
            let masses = f.mix(o);
            let page = html.render(input, o, &masses, &f.quotes)?;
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
                let candidate = Finalist { model: o.clone(), input: input.clone(), masses, quotes: f.quotes.clone() };
                ranked.insert(at, (rank, candidate, page));
                ranked.truncate(4);
            }
            Ok(size)
        })?;

        let winner = (0..models.len()).min_by_key(|&i| sizes[i]).unwrap();
        best = ranked.get_mut().unwrap()[0].1.model.clone();
        rounds.push(Round { phase, models, sizes, winner });
    }

    let finalists = ranked.into_inner().unwrap().into_iter().map(|(_, model, _)| model).collect();
    Ok(Search { finalists, rounds })
}
