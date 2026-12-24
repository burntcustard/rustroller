// Each round starts from the best complete page seen so far.

use crate::{
    Settings,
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
}

#[derive(Debug, Serialize)]
pub struct Round {
    pub phase: Phase,
    pub models: Vec<Settings>,
    pub sizes: Vec<usize>,
    pub winner: usize,
}

fn proposals(base: &Settings) -> Vec<Settings> {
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
            models.push(Settings {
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
    base: &Settings,
    input: Option<&Prepared>,
    threads: usize,
) -> Result<Vec<Settings>, String> {
    let n = input.map_or(0, |p| p.max_abbreviations);
    let abbr = |num_abbreviations| Settings { num_abbreviations, ..base.clone() };
    let mut models = Vec::new();

    match phase {
        Phase::Proposals => return Ok(proposals(base)),
        Phase::Contexts => {
            let code = &input.ok_or("missing initial proposal")?.code;
            for sparse_selectors in selectors::families(code.as_bytes(), base.recip_learning_rate, threads)? {
                models.push(Settings { sparse_selectors, ..base.clone() });
            }
        }
        Phase::Abbreviations => {
            models.extend([0, 1, 2, 4, 8, n / 2, n].map(abbr));
            models.push(Settings { dynamic_models: 0, ..base.clone() });
        }
        Phase::Confidence => {
            for surprise in [false, true] {
                for model_max_count in [4, 16, 32, 64] {
                    models.push(Settings { surprise, model_max_count, ..base.clone() });
                }
            }
        }
        Phase::Refine => {
            let p = base.precision;
            for precision in [p - 1, if p == 16 { 14 } else { p + 1 }] {
                models.push(Settings { precision, ..base.clone() });
            }

            for factor in [1, 3] {
                let change = |n: u32| (n * factor).div_ceil(2);
                models.extend([
                    Settings { recip_learning_rate: change(base.recip_learning_rate), ..base.clone() },
                    Settings { pair_recip_learning_rate: change(base.pair_recip_learning_rate), ..base.clone() },
                    Settings { model_recip_base_count: change(base.model_recip_base_count), ..base.clone() },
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
        }
    }

    Ok(models)
}

pub fn discover(
    source: &str,
    html: &Page<'_>,
    mut best: Settings,
    threads: usize,
) -> Result<(Settings, Prepared, Vec<Round>), String> {
    let key = |o: &Settings| (o.dynamic_models, o.num_abbreviations);
    let mut cost = usize::MAX;
    let mut seen = HashSet::new();
    let mut prepared = HashMap::new();
    let mut rounds = Vec::new();
    let predictors = std::sync::Mutex::new(Vec::<Predictor>::new());

    use Phase::*;
    for phase in [Proposals, Contexts, Abbreviations, Confidence, Refine, Neighbours] {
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

        let sizes = parallel(models.len(), threads, |i| {
            let o = &models[i];
            let input = &prepared[&key(o)];
            let mut predictor = predictors.lock().unwrap().pop().unwrap_or_default();
            let f = predictor.features(o, input.code.as_bytes())?;
            predictors.lock().unwrap().push(predictor);
            let page = html.render(input, o, &f.mix(o), &f.quotes)?;
            Ok(zopfli::compress(NonZeroU64::MIN, page.as_bytes()).len() + OVERHEAD)
        })?;

        let winner = (0..models.len()).min_by_key(|&i| sizes[i]).unwrap();
        if sizes[winner] < cost {
            cost = sizes[winner];
            best = models[winner].clone();
        }
        rounds.push(Round { phase, models, sizes, winner });
    }

    Ok((best.clone(), prepared.remove(&key(&best)).unwrap(), rounds))
}
