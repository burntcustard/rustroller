//! Longer searches start with the fast build and can only reduce its ZIP size.
//! Use estimated costs to explore, then rebuild contenders exactly as a saved build.

use crate::{
    BuildOptions, BuildResult, CompressionParams as Params, Optimization, Page, Phase, Round,
    archive::OVERHEAD,
    model::{Column, FOLDED, Features, GROUPS, Predictor},
    optimize::order,
    pack::offsets,
    prepare::{Prepared, Program},
    rans::encode_many,
    render::render,
    score::parallel,
};
use std::{
    collections::HashSet,
    num::NonZeroU64,
    time::{Duration, Instant},
};

// Frequent individual histories from searches on the six benchmark games.
// Later rounds also sample all masks that fit the decoder's single-digit lags.
const HISTORIES: &[u16] = &[
    29, 7, 14, 15, 11, 401, 13, 402, 227, 201, 255, 49, 305, 27, 53, 101, 121, 225, 4, 226, 330, 423, 291, 354, 453,
    483, 10, 58, 42, 25, 113, 117, 241, 5, 248, 457, 120, 12, 59, 314, 21, 465, 306, 91, 456, 46, 61, 355, 391, 405,
    433, 105, 242, 406, 438, 497, 28, 39, 52, 62, 234, 243, 346, 369, 419, 20, 125, 231, 372, 404, 466,
];

// At 14-bit precision the encoder represents probabilities as odd multiples of 1/32768.
static LOSS: std::sync::LazyLock<Vec<u32>> = std::sync::LazyLock::new(|| {
    (0..32768).map(|x| ((15. - (x.max(1) as f64).log2()) * 1000.).round() as u32).collect()
});

struct Random(u64);

impl Random {
    fn advance(&mut self) -> u64 {
        let seed = self.0;
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
        seed
    }

    fn next(&mut self, n: usize) -> usize {
        self.advance();
        (self.0 >> 32) as usize % n
    }
}

fn tune(p: &Params, count: u16, base: u32, rate: u32) -> Params {
    let rate = rate.clamp(120, 260);
    Params {
        model_max_count: count,
        model_recip_base_count: base,
        recip_learning_rate: rate,
        pair_recip_learning_rate: rate,
        ..p.clone()
    }
}

fn canonical(mut p: Params) -> Params {
    p.sparse_selectors.sort_unstable();
    p.ans_offset = Params::default().ans_offset;
    p
}

// Keep several distinct sets alive so a lucky ordering cannot crowd out
// a model that might benefit more from a different learning rate.
struct Population {
    parents: Vec<(u64, Params)>,
    tried: HashSet<Params>,
    rng: Random,
}

const THOROUGH_BATCHES: usize = 48;

impl Population {
    fn remember(&mut self, cost: u64, params: Params) {
        let p = canonical(params);
        if let Some(i) = self.parents.iter().position(|(_, q)| {
            q.sparse_selectors == p.sparse_selectors
                && q.context_selectors == p.context_selectors
                && q.dictionary_order == p.dictionary_order
        }) {
            if self.parents[i].0 <= cost {
                return;
            }
            self.parents.remove(i);
        }
        let at = self.parents.partition_point(|(z, _)| *z <= cost);
        self.parents.insert(at, (cost, p));
        self.parents.truncate(20);
    }

    fn parent(&mut self) -> Params {
        let n = self.rng.next(self.parents.len()) + 1;
        self.parents[self.rng.next(n)].1.clone()
    }

    fn proposals(&mut self, best: &Params, round: usize) -> Vec<Params> {
        // Start near the fast winner. Return to the best verified ZIP every
        // third batch so a misleading estimate cannot steer the entire search.
        let p = if round < 6 || round.is_multiple_of(3) { canonical(best.clone()) } else { self.parent() };
        let count = p.model_max_count;
        let base = p.model_recip_base_count;
        let rate = p.recip_learning_rate;
        let mut trials = Vec::new();
        match round {
            0 => {
                for b in [6, 7, 8, 10] {
                    for r in [160, 180, 190, rate] {
                        trials.push(tune(&p, 50, b, r));
                    }
                }
            }
            1 if p.num_abbreviations > 0 && p.num_abbreviations < 25 => {
                for n in [0, 4, 5, 6, 7, 8, 9, 10, 12, 16, 20, 24, 30, 32] {
                    trials.push(Params { num_abbreviations: n, ..p.clone() });
                }
            }
            _ if round % 7 == 4 => {
                for c in [40, 50, 60, 63] {
                    for r in [rate - 8, rate - 4, rate, rate + 4] {
                        trials.push(tune(&p, c, base, r));
                    }
                }
            }
            _ if round >= 10 && round % 7 == 6 => {
                // A different base can favour a learning rate well outside
                // the local sweep. Move both at once in the longer search.
                let step = if round >= THOROUGH_BATCHES { 16 } else { 6 };
                for b in [6, 7, 8, 9, 10, 11] {
                    for r in [rate - step, rate, rate + step] {
                        trials.push(tune(&p, count, b, r));
                    }
                }
            }
            _ if round >= 15 && round.is_multiple_of(7) => {
                for _ in 0..16 {
                    let c = (count + self.rng.next(11) as u16 - 5).clamp(28, 63);
                    trials.push(tune(&p, c, base, rate + self.rng.next(15) as u32 - 7));
                }
            }
            _ if round % 7 == 2 || round % 7 == 5 => {
                for r in rate - 8..=rate + 8 {
                    trials.push(tune(&p, count, base, r));
                }
            }
            _ => {}
        }
        trials.retain(|q| self.tried.insert(q.clone()));
        // Combine overlapping sets, mutating an occasional lag. Leave the
        // four shortest histories intact and never introduce a duplicate.
        if trials.is_empty() && round > 1 {
            for _ in 0..160 {
                let mut a =
                    if self.rng.next(2) == 0 { p.sparse_selectors.clone() } else { self.parent().sparse_selectors };
                let b = self.parent().sparse_selectors;
                for v in b {
                    if !a.contains(&v) && self.rng.next(2) == 0 {
                        let i = 4 + self.rng.next(a.len() - 4);
                        a[i] = v;
                    }
                }
                let i = 4 + self.rng.next(a.len() - 4);
                let v = match self.rng.next(4) {
                    0 => a[i],
                    1 => a[i] ^ (1 << self.rng.next(9)),
                    _ => u32::from(HISTORIES[self.rng.next(HISTORIES.len())]),
                };
                if !a.contains(&v) {
                    a[i] = v;
                }
                a.sort_unstable();
                let mut q = tune(
                    &p,
                    count,
                    base,
                    if round < 8 || self.rng.next(3) == 0 { rate } else { rate + self.rng.next(19) as u32 - 9 },
                );
                q.sparse_selectors = a;
                if self.tried.insert(q.clone()) {
                    trials.push(q);
                }
                if trials.len() == 48 {
                    break;
                }
            }
        }
        trials
    }

    // Test new dictionary members as well as different marker assignments for
    // the same words. A rank is relative to this input's frequency table.
    fn dictionaries(&mut self, best: &Params, count: usize, wide: bool) -> Vec<Params> {
        let mut trials = Vec::new();
        if count == 0 {
            return trials;
        }
        for _ in 0..96 {
            let mut q = if self.rng.next(3) == 0 { canonical(best.clone()) } else { self.parent() };
            let words = &mut q.dictionary_order;
            if words.is_empty() {
                let n = if q.num_abbreviations == 0 { 3 + self.rng.next(18) } else { q.num_abbreviations };
                words.extend(0..count.min(n) as u8);
            }
            // The longer search also changes several markers together.
            let extra =
                if wide && self.rng.next(3) == 0 { 2 + self.rng.next(5) } else { usize::from(self.rng.next(3) == 0) };
            for _ in 0..=extra {
                let i = self.rng.next(words.len());
                let j = self.rng.next(words.len());
                match self.rng.next(6) {
                    0..=2 => words.swap(i, j),
                    3 if words.len() > 3 => {
                        words.remove(i);
                    }
                    action => {
                        let w = self.rng.next(count) as u8;
                        if !words.contains(&w) {
                            if action == 4 {
                                words[i] = w;
                            } else {
                                words.insert(i, w);
                            }
                        }
                    }
                }
            }
            q.num_abbreviations = words.len();
            if self.tried.insert(q.clone()) {
                trials.push(q);
            }
            if trials.len() == 16 {
                break;
            }
        }
        trials
    }

    fn contexts(&mut self, p: &mut Params) -> Vec<u16> {
        p.init_contexts();
        let mut pool = Vec::new();
        // Try simple combinations often. Sample across the full range of lags
        // too, so even late batches can introduce previously unseen histories.
        for group in 0..GROUPS.len() as u16 {
            let raw = group << 9;
            for mask in [
                0,
                1,
                [2, 3, 5, 6, 7, 11, 14, 15, 29, 31, 63, 127, 255, 511][self.rng.next(14)],
                self.rng.next(512) as u16,
            ] {
                if group != 0 {
                    pool.push(raw | mask);
                }
                if group < 9 {
                    pool.push(FOLDED | raw | mask);
                }
            }
        }
        pool.retain(|v| !p.context_selectors.contains(v));
        pool.sort_unstable();
        pool.dedup();
        pool
    }

    fn substitutions(
        &mut self,
        p: &Params,
        f: &Features<'_>,
        pool: &[u16],
        contexts: bool,
        threads: usize,
    ) -> Result<Vec<Params>, String> {
        let from = if contexts {
            p.context_selectors.iter().copied().map(Column::context).collect()
        } else {
            p.sparse_selectors[4..].iter().map(|&m| Column::context(m as u16)).collect::<Vec<_>>()
        };
        let columns = pool.iter().copied().map(Column::context).collect::<Vec<_>>();
        let mut swaps = f.substitutions(p, &from, &columns, threads)?;
        // The mixer itself depends on these two columns. Changing them
        // requires a separate prediction table with updated history rows.
        if contexts {
            swaps.retain(|&(i, _)| i != 1 && i != 3);
        }
        let replace = |q: &mut Params, i: usize, v: usize| {
            if contexts {
                q.context_selectors[i] = pool[v];
            } else {
                q.sparse_selectors[i + 4] = u32::from(pool[v]);
            }
        };
        let mut trials = Vec::new();
        let singles = if contexts { 32 } else { 16 };
        for &(i, v) in &swaps {
            let mut q = p.clone();
            replace(&mut q, i, v);
            q.sparse_selectors.sort_unstable();
            if self.tried.insert(q.clone()) {
                trials.push(q);
            }
            if trials.len() == singles {
                break;
            }
        }
        for (slot, &(i, v)) in swaps.iter().take(20).enumerate() {
            for &(j, w) in swaps.iter().take(slot) {
                if i == j || v == w {
                    continue;
                }
                let mut q = p.clone();
                replace(&mut q, i, v);
                replace(&mut q, j, w);
                q.sparse_selectors.sort_unstable();
                if self.tried.insert(q.clone()) {
                    trials.push(q);
                }
                if trials.len() == 48 {
                    return Ok(trials);
                }
            }
        }
        Ok(trials)
    }
}

fn evaluate(
    page: &Page<'_>,
    input: &Prepared,
    f: &Features<'_>,
    mut p: Params,
    masses: &[i32],
    seed: u64,
) -> Result<(u64, Params), String> {
    let mut html = page.render(input, &p, masses, &f.quotes)?;
    if let Some((_, mut tail)) = zopfli::payload(html.as_bytes()) {
        let mut states = offsets(p.ans_offset).skip(1);
        let states = std::array::from_fn::<_, 8, _>(|_| states.next().unwrap());
        for (offset, body) in states.into_iter().zip(encode_many(masses, p.precision, states)) {
            let candidate = page.wrap(&render(input, &p, &body, &f.quotes)?)?;
            if let Some((_, cost)) = zopfli::payload(candidate.as_bytes())
                && cost < tail
            {
                html = candidate;
                p.ans_offset = offset;
                tail = cost;
            }
        }
        if let Some(bits) = order(page, &html, &mut p, seed, false) {
            return Ok((bits, p));
        }
    }
    let size = zopfli::compress(NonZeroU64::MIN, html.as_bytes()).len() + OVERHEAD;
    Ok((size as u64 * 8, p))
}

impl Population {
    fn batch(
        &mut self,
        page: &Page<'_>,
        best: &Params,
        round: usize,
        program: &Program,
        threads: usize,
    ) -> Result<Vec<(u64, Params)>, String> {
        let seed = self.rng.advance();
        // First establish byte histories and learning rates. Then alternate
        // dictionary changes and structured predictors with further tuning.
        let contexts = (12..18).contains(&round) || (round >= 18 && round.is_multiple_of(4));
        // Leave room for the count sweep in proposals. If the best page
        // uses no dictionary, revisit abbreviations every eighth batch.
        let extended = round >= THOROUGH_BATCHES;
        let dictionary = if extended && best.num_abbreviations == 0 {
            round % 8 == 1
        } else {
            round >= 18 && round % 2 == 1 && (!extended || round % 7 != 4)
        };
        let histories = matches!(round, 2 | 5 | 8) || (round >= 18 && round % 28 == 10);
        let influence = contexts || histories;
        let mut trials = if influence {
            vec![]
        } else if dictionary {
            self.dictionaries(best, program.word_count(), extended)
        } else if round % 28 == 18 {
            // Change the two folded histories that also index the mixer rows.
            let mut trials = Vec::new();
            let mut base = canonical(best.clone());
            base.init_contexts();
            for i in [1, 3] {
                // Start with existing columns. Later toggle each possible
                // lag directly, including histories absent from the model.
                for j in 0..9 {
                    let mut p = base.clone();
                    if extended {
                        p.context_selectors[i] ^= 1 << j;
                    } else if j < 8 && i != j && j != 1 {
                        p.context_selectors.swap(i, j);
                    } else {
                        continue;
                    }
                    if self.tried.insert(p.clone()) {
                        trials.push(p);
                    }
                }
            }
            trials
        } else {
            self.proposals(best, round)
        };
        if !influence && trials.is_empty() {
            return Ok(Vec::new());
        }
        let mut p = if let Some(q) = trials.first() {
            q.clone()
        } else if round > 5 && !round.is_multiple_of(3) {
            self.parent()
        } else {
            canonical(best.clone())
        };
        let mut pool = Vec::new();
        if contexts {
            pool = self.contexts(&mut p);
        } else if influence {
            pool.extend_from_slice(HISTORIES);
            if round > 12 {
                pool.extend((0..48).map(|_| 4 + self.rng.next(508) as u16));
            }
            pool.retain(|&v| !p.sparse_selectors.contains(&u32::from(v)));
            pool.sort_unstable();
            pool.dedup();
        }
        let mut common = p.clone();
        if contexts {
            common.context_selectors.extend_from_slice(&pool);
        } else {
            common.sparse_selectors.extend(pool.iter().copied().map(u32::from));
        }
        for q in &trials {
            common.sparse_selectors.extend_from_slice(&q.sparse_selectors);
        }
        common.sparse_selectors.sort_unstable();
        common.sparse_selectors.dedup();
        // The union is only a cache of predictions. Keep the context width
        // of the individual model, even if the union would not fit the decoder.
        // The shared prediction table uses an eight-bit owner tag per column.
        // 20 parents, up to eight variable histories each, plus 48 mutations,
        // the incumbent and the 22 fixed columns fit in a single table.
        debug_assert!(common.columns() <= 255);
        if trials.iter().all(|q| q.can_reuse(&common)) {
            let input = program.abbreviate(p.num_abbreviations, &p.dictionary_order);
            let f = Predictor::default().features(&common, input.code.as_bytes(), threads)?;
            if influence {
                trials = self.substitutions(&p, &f, &pool, contexts, threads)?;
            }
            // Rank in thousandths of a bit, allowing 2.1 bits per selector digit
            // in the decoder, before testing actual payloads and selector orders.
            let mut costs = parallel(trials.len(), threads, |i| {
                let p = &trials[i];
                let masses = f.mix(p);
                let cost = masses.iter().map(|v| LOSS[v.unsigned_abs() as usize] as u64).sum::<u64>()
                    + p.sparse_selectors.iter().map(|m| m.count_ones() as u64).sum::<u64>() * 2100
                    + p.context_selectors
                        .iter()
                        .map(|&v| {
                            let c = Column::context(v);
                            (c.properties.len() + c.lags().count()) as u64
                        })
                        .sum::<u64>()
                        * 2900;
                Ok((cost, i, masses))
            })?;
            costs.sort_by_key(|t| t.0);
            costs.truncate(16);
            parallel(costs.len(), threads, |i| {
                let (_, id, masses) = &costs[i];
                evaluate(page, &input, &f, trials[*id].clone(), masses, seed.wrapping_add(i as u64))
            })
        } else {
            parallel(trials.len(), threads.min(8), |i| {
                let q = &trials[i];
                let input = program.abbreviate(q.num_abbreviations, &q.dictionary_order);
                let f = Predictor::default().features(q, input.code.as_bytes(), 1)?;
                evaluate(page, &input, &f, q.clone(), &f.mix(q), seed.wrapping_add(i as u64))
            })
        }
    }
}

pub(crate) fn search(page: &Page<'_>, options: &BuildOptions, threads: usize) -> Result<BuildResult, String> {
    let start = Instant::now();
    let mut best = page.build(options, threads)?;
    let threads = threads.min(16);
    let mut population = Population { parents: Vec::new(), tried: HashSet::new(), rng: Random(114731) };
    population.remember(best.zip.len() as u64 * 8, best.params.clone());
    let mut rounds = std::mem::take(&mut best.scores.rounds);
    let mut refinement =
        Round { phase: Phase::Refine, params: vec![best.params.clone()], sizes: vec![best.zip.len()], winner: 0 };
    let (limit, budget) = match options.optimization {
        Optimization::Thorough => (THOROUGH_BATCHES, Duration::from_secs(18)),
        Optimization::Max => (usize::MAX, Duration::from_secs(300)),
        Optimization::Fast => unreachable!(),
    };
    // Every refinement keeps the fast search's choice of quote model.
    let program = Program::new(&page.source, best.params.dynamic_models != 0)?;
    let ordered = zopfli::payload(best.html.as_bytes()).is_some();
    // Leave room for another batch as slow as the slowest one so far.
    let mut reserve = start.elapsed();
    for round in 0..limit {
        if start.elapsed() + reserve >= budget {
            break;
        }
        let before = Instant::now();
        let mut trials = population.batch(page, &best.params, round, &program, threads)?;
        if round % 7 == 3 {
            let mut p = best.params.clone();
            if let Some(cost) = order(page, &best.html, &mut p, population.rng.0, true) {
                trials.push((cost, p));
            }
        }
        trials.sort_by_key(|x| x.0);
        // Keep a 12-bit margin because a full ZIP can beat the estimated bit cost.
        if let Some((estimate, params)) = trials.iter().find(|(_, p)| *p != best.params)
            && (!ordered || *estimate <= best.zip.len() as u64 * 8 + 12)
        {
            let candidate = page.build(&BuildOptions { params: Some(params.clone()), ..options.clone() }, threads)?;
            refinement.params.push(candidate.params.clone());
            refinement.sizes.push(candidate.zip.len());
            if candidate.zip.len() < best.zip.len() {
                refinement.winner = refinement.sizes.len() - 1;
                best = candidate;
            }
        }
        for (cost, p) in trials {
            population.remember(cost, p);
        }
        reserve = reserve.max(before.elapsed());
    }
    rounds.push(refinement);
    best.scores.rounds = rounds;
    Ok(best)
}

#[test]
fn extended_search_revisits_counts_and_mixer_histories() {
    let page = Page::parse_inline("<script>let x=1;x++</script>").unwrap();
    let program = Program::new(&page.source, true).unwrap();
    let mut best = Params { precision: 14, lag3_pairs: false, num_abbreviations: 0, ..Params::initial_search(1) };
    best.init_contexts();
    best.resolve().unwrap();
    let mut population = Population { parents: Vec::new(), tried: HashSet::new(), rng: Random(114731) };
    population.remember(0, best.clone());

    // Exercise the late batches directly without waiting for a five-minute search.
    let counts = population.batch(&page, &best, 53, &program, 1).unwrap();
    for count in [40, 50, 60, 63] {
        assert!(counts.iter().any(|(_, p)| p.model_max_count == count));
    }
    let histories = population.batch(&page, &best, 74, &program, 1).unwrap();
    assert_eq!(histories.len(), 18);
    for slot in [1, 3] {
        for lag in 0..9 {
            let mut expected = best.context_selectors.clone();
            expected[slot] ^= 1 << lag;
            assert!(histories.iter().any(|(_, p)| p.context_selectors == expected));
        }
    }
}
