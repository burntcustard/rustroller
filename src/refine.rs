//! Explore promising models together, continuing from the best complete ZIP.
//! Use estimated costs to explore, then rebuild contenders exactly as a saved build.

use crate::{
    BuildOptions, BuildResult, CompressionParams as Params, Optimization, Page, Phase, Round,
    archive::OVERHEAD,
    model::{Column, FOLDED, Features, GROUPS, Predictor},
    optimize::{
        Finalist, HISTORIES, Random, Search, combinations, dictionary as markers, estimate, loss, mixer_trials, order,
        predictors, reorder,
    },
    pack::offsets,
    prepare::{Prepared, Program},
    rans::encode_many,
    score::parallel,
};
use std::{
    collections::{HashSet, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

fn canonical(mut p: Params) -> Params {
    p.sparse_selectors.sort_unstable();
    p.ans_offset = Params::default().ans_offset;
    p
}

// Keep several distinct sets alive so a lucky ordering cannot crowd out
// a model that might benefit more from a different learning rate.
struct Population {
    parents: Vec<(u64, Params)>,
    tried: Trials,
    last_gain: usize,
    visits: markers::Visits,
    rng: Random,
    broad: bool,
}

// Only the search uses these fingerprints. A collision can skip a
// proposal but can never select a ZIP or affect a saved build.
#[derive(Default)]
struct Trials {
    current: HashSet<u64>,
    previous: HashSet<u64>,
    count: usize,
}

const GENERATION: usize = 65_536;
const ORDER_INTERVAL: usize = 4096;

impl Trials {
    // Double the probability every 32K new candidates, from 1/256 to 1/8.
    fn explore(&self, rng: &mut Random) -> bool {
        let exponent = (self.count as f64 / 32_768.).min(5.);
        (rng.next(65_536) as f64) < 256. * exponent.exp2()
    }

    fn insert(&mut self, p: &Params) -> bool {
        let mut hash = DefaultHasher::new();
        p.hash(&mut hash);
        let key = hash.finish();
        if self.previous.contains(&key) || !self.current.insert(key) {
            return false;
        }
        self.count = self.count.saturating_add(1);
        if self.current.len() == GENERATION {
            std::mem::swap(&mut self.current, &mut self.previous);
            self.current.clear();
        }
        true
    }
}

// Give the unlimited search ten full cycles of the 16-batch schedule
// before tuning the best models and switching to a larger population.
const INITIAL_BATCHES: usize = 160;

enum Sweep {
    Initial,
    Words,
    Counts,
    Bases(u32),
    Perturb(usize),
    Rates,
    Combine,
}

enum Trial {
    Contexts,
    Histories,
    Dictionary,
    Mixer,
    Tuning,
}

impl Population {
    fn new(broad: bool) -> Self {
        Self {
            parents: Vec::new(),
            tried: Trials::default(),
            last_gain: 0,
            visits: markers::Visits::default(),
            rng: Random(114731),
            broad,
        }
    }

    // A second population can keep improving locally for a long time
    // before it beats the overall winner. Give it room to catch up.
    fn stalled(&self) -> bool {
        self.broad && self.tried.count >= GENERATION && self.tried.count - self.last_gain >= GENERATION / 4
    }

    fn remember(&mut self, cost: u64, params: Params) {
        let p = canonical(params);
        if let Some(i) = self.parents.iter().position(|(_, q)| {
            q.sparse_selectors == p.sparse_selectors
                && q.context_selectors == p.context_selectors
                && (self.broad || q.num_abbreviations == p.num_abbreviations)
                && q.dictionary_order == p.dictionary_order
        }) {
            if self.parents[i].0 <= cost {
                return;
            }
            self.parents.remove(i);
        }
        let at = self.parents.partition_point(|(z, _)| *z <= cost);
        self.parents.insert(at, (cost, p));
        self.parents.truncate(if self.broad { 20 } else { 10 });
    }

    fn parent(&mut self) -> Params {
        let n = self.rng.next(self.parents.len()) + 1;
        self.parents[self.rng.next(n)].1.clone()
    }

    // Revisit the best scoring page so a misleading estimate cannot steer
    // the entire search. Vary the counts together with the learning rate.
    fn proposals(&mut self, best: &Params, round: usize) -> Vec<Params> {
        let p = if (!self.broad || round >= 6) && self.other_parent(round) {
            self.parent()
        } else {
            canonical(best.clone())
        };
        let sweep = if self.broad {
            match round {
                0 => Sweep::Initial,
                1 if (1..25).contains(&p.num_abbreviations) => Sweep::Words,
                _ if round % 7 == 4 => Sweep::Counts,
                _ if round >= 10 && round % 7 == 6 => Sweep::Bases(if round >= 48 { 16 } else { 6 }),
                _ if round >= 15 && round.is_multiple_of(7) => Sweep::Perturb(7),
                _ if matches!(round % 7, 2 | 5) => Sweep::Rates,
                _ => Sweep::Combine,
            }
        } else {
            match round % 16 {
                2 => Sweep::Bases(14),
                6 => Sweep::Counts,
                10 => Sweep::Rates,
                _ => Sweep::Perturb(8),
            }
        };
        let count = p.model_max_count;
        let base = p.model_recip_base_count;
        let rate = p.recip_learning_rate;
        let mut trials = Vec::new();
        match sweep {
            Sweep::Initial => {
                for (c, b) in [(50, 7), (50, 8), (50, 10), (63, 8)] {
                    for r in [180, 190, 200, 210] {
                        trials.push(p.tuned(c, b, r));
                    }
                }
            }
            Sweep::Words => {
                for n in [0, 4, 5, 6, 7, 8, 9, 10, 12, 16, 20, 24, 30, 32] {
                    trials.push(Params { num_abbreviations: n, ..p.clone() });
                }
            }
            Sweep::Counts => {
                for c in [40, 50, 60, 63] {
                    for r in [rate - 8, rate - 4, rate, rate + 4] {
                        trials.push(p.tuned(c, base, r));
                    }
                }
            }
            Sweep::Bases(step) => {
                // A different base can favour a learning rate well outside
                // the local sweep. Move both at once in the longer search.
                for b in [6, 7, 8, 9, 10, 11] {
                    for r in [rate - step, rate, rate + step] {
                        trials.push(p.tuned(count, b, r));
                    }
                }
            }
            Sweep::Perturb(radius) => {
                for _ in 0..16 {
                    let c = (count + self.rng.next(11) as u16 - 5).clamp(28, 63);
                    trials.push(p.tuned(c, base, rate + self.rng.next(2 * radius + 1) as u32 - radius as u32));
                }
            }
            Sweep::Rates => {
                for r in rate - 8..=rate + 8 {
                    trials.push(p.tuned(count, base, r));
                }
            }
            Sweep::Combine => {}
        }
        trials.retain(|q| self.tried.insert(q));
        // When progress stalls, replace half of the fallback history
        // combinations with wider count and learning rate searches.
        if self.stalled() && trials.is_empty() && round.is_multiple_of(2) {
            for _ in 0..16 {
                let q = if self.tried.explore(&mut self.rng) {
                    p.tuned(24 + self.rng.next(40) as u16, 5 + self.rng.next(8) as u32, 120 + self.rng.next(141) as u32)
                } else {
                    p.tuned(
                        (count + self.rng.next(17) as u16 - 8).clamp(24, 63),
                        base,
                        rate + self.rng.next(33) as u32 - 16,
                    )
                };
                if self.tried.insert(&q) {
                    trials.push(q);
                }
            }
        }
        // Combine overlapping sets, mutating an occasional lag. Leave the
        // four shortest histories intact and never introduce a duplicate.
        if self.broad && trials.is_empty() && round > 1 {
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
                let mut q = p.tuned(
                    count,
                    base,
                    if round < 8 || self.rng.next(3) == 0 { rate } else { rate + self.rng.next(19) as u32 - 9 },
                );
                q.sparse_selectors = a;
                if self.tried.insert(&q) {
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
        let best = canonical(best.clone());
        for _ in 0..96 {
            // Mix a promising dictionary with the winning predictors, or
            // edit either model directly to keep alternative paths alive.
            let mut q = if self.broad {
                if self.rng.next(3) == 0 { best.clone() } else { self.parent() }
            } else {
                let mut p = self.parent();
                if self.rng.next(2) == 0 {
                    p = best.clone();
                } else if self.rng.next(2) == 0 {
                    p.sparse_selectors.clone_from(&best.sparse_selectors);
                    p.context_selectors.clone_from(&best.context_selectors);
                }
                p
            };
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
                    action if self.broad || words.len() < count => {
                        // Sample once in the broad search, allowing a marker
                        // to stay put when several are being edited together.
                        let mut w = self.rng.next(count) as u8;
                        while words.contains(&w) && !self.broad {
                            w = self.rng.next(count) as u8;
                        }
                        if words.contains(&w) {
                            continue;
                        }
                        if action == 4 {
                            words[i] = w;
                        } else {
                            words.insert(i, w);
                        }
                    }
                    _ => {
                        let w = words.remove(i);
                        words.insert(j, w);
                    }
                }
            }
            q.num_abbreviations = words.len();
            if self.tried.insert(&q) {
                trials.push(q);
            }
            if trials.len() == 16 {
                break;
            }
        }
        trials
    }

    fn contexts(&mut self, p: &Params) -> Vec<u16> {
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
        let mut candidate = |changes: &[combinations::Swap]| {
            let mut q = p.clone();
            for &(i, v) in changes {
                if contexts {
                    q.context_selectors[i] = pool[v];
                } else {
                    q.sparse_selectors[i + 4] = u32::from(pool[v]);
                }
            }
            q.sparse_selectors.sort_unstable();
            self.tried.insert(&q).then_some(q)
        };
        let mut trials = Vec::new();
        let mut ranked = f.substitutions(p, &f.mix(p), &from, &columns, threads)?;
        // The mixer itself depends on these three columns. Changing them
        // requires a separate prediction table with updated history rows.
        if contexts {
            ranked.retain(|&(_, (i, _))| i > 1 && i != 3);
        }

        let singles = if !contexts {
            16
        } else if self.broad {
            32
        } else {
            20
        };
        let limit = if self.broad { 48 } else { 32 };
        trials.extend(ranked.iter().filter_map(|&(_, edit)| candidate(&[edit])).take(singles));
        let swaps = ranked.iter().map(|&(_, change)| change).collect::<Vec<_>>();
        let remaining = limit - trials.len();
        trials.extend(combinations::pairs(&swaps, 20).filter_map(|pair| candidate(&pair)).take(remaining));
        // Keep pairs ahead of larger edits. Fall back to combinations
        // only if too many pairs have already been tried.
        if trials.len() < limit {
            let remaining = limit - trials.len();
            trials.extend(
                combinations::shortlist(&ranked, 64).iter().filter_map(|edits| candidate(edits)).take(remaining),
            );
        }
        Ok(trials)
    }
}

// For identical predictions, estimate the cheapest terminal state once
// and share it across decoder orders before exact ZIP scoring.
fn best_payload<const N: usize>(
    page: &Page<'_>,
    input: &Prepared,
    f: &Features<'_>,
    p: &mut Params,
    masses: &[i32],
    states: [u32; N],
) -> Result<(String, Option<u64>), String> {
    let payloads = encode_many(masses, p.precision, states);
    p.ans_offset = states[0];
    let render = page.renderer(input, p, &f.quotes)?;
    let mut html = render(&payloads[0]);
    if let Some((_, mut tail)) = zopfli::payload(html.as_bytes()) {
        for (offset, body) in states.into_iter().zip(payloads).skip(1) {
            let candidate = render(&body);
            if let Some((_, cost)) = zopfli::payload(candidate.as_bytes())
                && cost < tail
            {
                html = candidate;
                p.ans_offset = offset;
                tail = cost;
            }
        }
        return Ok((html, Some(tail)));
    }
    Ok((html, None))
}

fn evaluate<const N: usize>(
    page: &Page<'_>,
    input: &Prepared,
    f: &Features<'_>,
    mut p: Params,
    masses: &[i32],
) -> Result<(u64, Params), String> {
    let states = offsets::<N>(p.ans_offset);
    let (html, tail) = best_payload(page, input, f, &mut p, masses, states)?;
    if let Some(tail) = tail
        && let Some(bits) = order(page, &html, &mut p, false)
    {
        return Ok((bits + tail, p));
    }
    let size = zopfli::estimate(html.as_bytes()) + OVERHEAD;
    Ok((size as u64 * 8, p))
}

impl Population {
    fn other_parent(&mut self, round: usize) -> bool {
        if self.broad { !round.is_multiple_of(3) } else { self.rng.next(3) == 0 }
    }

    fn trial(&self, best: &Params, round: usize) -> Trial {
        use Trial::*;
        let dictionary = best.num_abbreviations > 0;
        if !self.broad {
            return match round % 8 {
                _ if round % 16 == 1 || dictionary && round % 2 == 1 => Dictionary,
                4 | 5 => Contexts,
                0 | 7 => Histories,
                _ if round % 32 == 30 => Mixer,
                _ => Tuning,
            };
        }
        // First establish byte histories and learning rates. Leave room
        // for count sweeps between the larger dictionary edits.
        match round {
            12..18 => Contexts,
            _ if self.stalled() && round % 8 == 4 => Tuning,
            _ if round >= 18 && round.is_multiple_of(4) => Contexts,
            2 | 5 | 8 => Histories,
            _ if round >= 18 && round % 28 == 10 => Histories,
            _ if !dictionary && round % 8 == 1 => Dictionary,
            _ if dictionary && round >= 18 && round % 2 == 1 && (round < 48 || round % 7 != 4) => Dictionary,
            _ if round % 28 == 18 => Mixer,
            _ => Tuning,
        }
    }

    fn batch<const N: usize>(
        &mut self,
        page: &Page<'_>,
        best: &Params,
        round: usize,
        program: &Program,
        threads: usize,
        stop: &std::sync::atomic::AtomicBool,
    ) -> Result<Vec<(u64, Params)>, String> {
        let trial = self.trial(best, round);
        let contexts = matches!(trial, Trial::Contexts);
        let influence = matches!(trial, Trial::Contexts | Trial::Histories);
        let extended = self.broad && round >= 48;
        let mut trials = match trial {
            Trial::Contexts | Trial::Histories => vec![],
            Trial::Dictionary => {
                let mut trials = Vec::new();
                for p in self.visits.revisit(self.tried.count, program, best) {
                    let p = canonical(p);
                    // Rate changes share the same prediction columns.
                    for dr in [0, -8, 8] {
                        let rate = p.recip_learning_rate.saturating_add_signed(dr);
                        let candidate = p.tuned(p.model_max_count, p.model_recip_base_count, rate);
                        if self.tried.insert(&candidate) {
                            trials.push(candidate);
                        }
                    }
                }
                if trials.is_empty() { self.dictionaries(best, program.word_count(), extended) } else { trials }
            }
            Trial::Tuning => self.proposals(best, round),
            Trial::Mixer => {
                // Change the three folded histories that also index the mixer rows.
                let mut trials = Vec::new();
                let mut base = canonical(best.clone());
                base.init_contexts();
                for i in [0, 1, 3] {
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
                        if self.tried.insert(&p) {
                            trials.push(p);
                        }
                    }
                }
                if extended && trials.is_empty() {
                    // Explore independently so an exhausted mixer sweep
                    // doesn't change which parents the other sweeps draw.
                    let mut rng = Random(round as u64);
                    for _ in 0..8 {
                        let mut q = base.clone();
                        let slot = [0, 1, 3][rng.next(3)];
                        let v = &mut q.context_selectors[slot];
                        let lag = rng.next(9);
                        *v ^= 1 << lag;
                        if self.tried.explore(&mut rng) {
                            *v = FOLDED | rng.next(9 * 512) as u16;
                        } else if rng.next(2) == 0 {
                            *v ^= 1 << ((lag + 1 + rng.next(8)) % 9);
                        } else {
                            *v = FOLDED | (rng.next(9) as u16) << 9 | *v & 511;
                        }
                        if self.tried.insert(&q) {
                            trials.push(q);
                        }
                    }
                }
                trials
            }
        };
        if !influence && trials.is_empty() {
            return Ok(Vec::new());
        }
        let p = if let Some(q) = trials.first() {
            q.clone()
        } else if round > 5 && self.other_parent(round) {
            self.parent()
        } else {
            canonical(best.clone())
        };
        let mut pool = Vec::new();
        if contexts {
            pool = self.contexts(&p);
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
        if !trials.iter().all(|q| q.can_reuse(&common)) {
            return independent::<N>(page, program, &trials, threads);
        }
        let input = program.abbreviate(p.num_abbreviations, &p.dictionary_order);
        let mut predictor = Predictor::default();
        let f = predictor.features(&common, input.code.as_bytes(), threads)?;
        if influence {
            if stop.load(Ordering::Relaxed) {
                return Ok(Vec::new());
            }
            trials = self.substitutions(&p, &f, &pool, contexts, threads)?;
        }
        // Rank in thousandths of a bit, allowing 2.1 bits per selector digit
        // in the decoder, before testing actual payloads and selector orders.
        let mut costs = parallel(trials.len(), threads, |i| {
            let p = &trials[i];
            let masses = f.mix(p);
            let cost = loss(&masses) + selector_cost(p);
            Ok((cost, i, masses))
        })?;
        costs.sort_by_key(|t| t.0);
        costs.truncate(16);
        parallel(costs.len(), threads, |i| {
            let (_, id, masses) = &costs[i];
            evaluate::<N>(page, &input, &f, trials[*id].clone(), masses)
        })
    }
}

fn selector_cost(p: &Params) -> u64 {
    p.sparse_selectors.iter().map(|m| m.count_ones() as u64).sum::<u64>() * 2100
        + p.context_selectors
            .iter()
            .map(|&v| {
                let c = Column::context(v);
                (c.properties.len() + c.lags().count()) as u64
            })
            .sum::<u64>()
            * 2900
}

// Count sweeps try several learning rates with identical predictions.
// Keep adjacent trials together so ties still follow the original order.
fn independent<const N: usize>(
    page: &Page<'_>,
    program: &Program,
    trials: &[Params],
    threads: usize,
) -> Result<Vec<(u64, Params)>, String> {
    let groups = trials.chunk_by(|a, b| b.can_reuse(a)).collect::<Vec<_>>();
    let workers = (threads / groups.len()).max(1);
    let batches = parallel(groups.len(), threads, |i| {
        let group = groups[i];
        let q = &group[0];
        let input = program.abbreviate(q.num_abbreviations, &q.dictionary_order);
        let f = Predictor::default().features(q, input.code.as_bytes(), workers)?;
        parallel(group.len(), workers, |i| {
            let p = &group[i];
            evaluate::<N>(page, &input, &f, p.clone(), &f.mix(p))
        })
    })?;
    Ok(batches.into_iter().flatten().collect())
}

// Restart from the simple mixer histories. Rank by decoder order before
// choosing a terminal state to avoid steering both searches to the same model.
fn restart(page: &Page<'_>, base: &Params, program: &Program, threads: usize) -> Result<BuildResult, String> {
    let trials: Vec<_> = predictors(base)
        .into_iter()
        .take(3)
        .flat_map(|p| [(63, 8, 200), (50, 8, 200), (50, 10, 190), (50, 10, 200)].map(|(c, b, r)| p.tuned(c, b, r)))
        .collect();
    let input = program.abbreviate(base.num_abbreviations, &[]);
    let mut candidates = parallel(trials.len(), threads, |i| {
        let mut params = trials[i].clone();
        let f = Predictor::default().features(&params, input.code.as_bytes(), 1)?;
        let (cost, masses, _) = estimate(page, &input, &f, &mut params, true)?;
        Ok((cost, Finalist { params, input: input.clone(), masses, quotes: f.quotes }))
    })?;
    candidates.sort_by_key(|v| v.0);
    let finalists = candidates.into_iter().take(4).map(|(_, f)| f).collect();
    page.finish::<33>(Search { finalists, rounds: vec![] }, threads)
}

// Keep the original order first. Different arrangements can compress
// better in the decoder and change rounding in the mixer, so remix each
// one before comparing terminal states with the ZIP writer.
fn polish(
    page: &Page<'_>,
    program: &Program,
    base: &Params,
    threads: usize,
    orders: usize,
    pass: usize,
) -> Result<BuildResult, String> {
    let input = program.abbreviate(base.num_abbreviations, &base.dictionary_order);
    let f = Predictor::default().features(base, input.code.as_bytes(), threads)?;
    polish_with(page, &input, &f, base, threads, orders, pass)
}

// Leave the three history columns in place. A permutation changes the
// decoder text and can change rounding in the exact mixer.
fn shuffle_columns(params: &mut Params, seed: usize, swaps: usize) {
    params.init_contexts();
    let mut rng = Random(seed as u64);
    for _ in 0..swaps {
        let n = params.sparse_selectors.len();
        params.sparse_selectors.swap(rng.next(n), rng.next(n));
        let folded = [2, 4, 5, 6, 7];
        params.context_selectors.swap(folded[rng.next(5)], folded[rng.next(5)]);
        params.context_selectors.swap(8 + rng.next(9), 8 + rng.next(9));
    }
}

fn polish_with(
    page: &Page<'_>,
    input: &Prepared,
    f: &Features<'_>,
    base: &Params,
    threads: usize,
    orders: usize,
    pass: usize,
) -> Result<BuildResult, String> {
    let mut finalists = parallel(orders, threads, |i| {
        let mut params = base.clone();
        if i > 0 {
            shuffle_columns(&mut params, pass * orders + i, i);
            reorder(page, input, &f.quotes, &mut params, base, true)?;
            // Alternate ordering sweeps with nearby learning rates for the
            // new mix. Trial zero always keeps the original rate and order.
            if !base.transition_selectors.is_empty() && pass % 2 == 1 {
                let step = i.div_ceil(2) as u32;
                let rate = base.recip_learning_rate;
                params.recip_learning_rate = (if i % 2 == 1 { rate + step } else { rate - step }).clamp(120, 320);
                params.pair_recip_learning_rate = params.recip_learning_rate;
            }
        }
        let masses = f.mix(&params);
        Ok(Finalist { params, masses, input: input.clone(), quotes: f.quotes.clone() })
    })?;
    // Split the shared stream across workers. Bounded groups keep rANS
    // lane comparisons cheap even with thousands of terminal states.
    let masses = &finalists[0].masses;
    if finalists.iter().all(|candidate| candidate.masses == *masses) {
        let states = offsets::<2048>(base.ans_offset);
        let choices = parallel(16, threads, |i| {
            let mut params = base.clone();
            let group = std::array::from_fn::<_, 128, _>(|j| states[i * 128 + j]);
            let (_, tail) = best_payload(page, input, f, &mut params, masses, group)?;
            Ok(tail.map(|bits| (bits, params.ans_offset)))
        })?;
        if let Some((_, offset)) = choices.into_iter().flatten().min_by_key(|&(bits, _)| bits) {
            // finish takes the initial terminal state from the first finalist.
            finalists[0].params.ans_offset = offset;
            return page.finish::<1>(Search { finalists, rounds: vec![] }, threads);
        }
    }
    page.finish::<33>(Search { finalists, rounds: vec![] }, threads)
}

fn remix(page: &Page<'_>, program: &Program, base: &Params, threads: usize) -> Result<BuildResult, String> {
    let input = program.abbreviate(base.num_abbreviations, &base.dictionary_order);
    let f = Predictor::default().features(base, input.code.as_bytes(), threads)?;
    remix_with(page, &input, &f, base, threads)
}

fn remix_with(
    page: &Page<'_>,
    input: &Prepared,
    f: &Features<'_>,
    base: &Params,
    threads: usize,
) -> Result<BuildResult, String> {
    let mut finalists = mixer_trials(base, input, f, threads, 1..base.columns() as u8, 6)?;
    // Even a single transition can benefit from the tuned cache layout.
    let params = Params { transition_selectors: vec![0], ..base.clone() };
    finalists.push(Finalist { masses: f.mix(&params), params, quotes: f.quotes.clone(), input: input.clone() });
    page.finish::<129>(Search { finalists, rounds: vec![] }, threads)
}

// The local parent can change on a restart or an improvement in a new
// population. Only the overall winner needs to retain its ZIP and scores.
struct Parent {
    params: Params,
    html: String,
    size: usize,
}

impl From<&BuildResult> for Parent {
    fn from(result: &BuildResult) -> Self {
        Self { params: result.params.clone(), html: result.html.clone(), size: result.zip.len() }
    }
}

impl Round {
    // Keep the earliest verified ZIP on ties, including the thread count
    // and checkpoint of the pass that produced it.
    fn record(&mut self, winner: &mut BuildResult, result: BuildResult) {
        self.params.push(result.params.clone());
        self.sizes.push(result.zip.len());
        if result.zip.len() < winner.zip.len() {
            self.winner = self.sizes.len() - 1;
            *winner = result;
        }
    }
}

pub(crate) fn search(
    page: &Page<'_>,
    options: &BuildOptions,
    threads: usize,
    opening: BuildResult,
    start: Instant,
) -> Result<BuildResult, String> {
    let timed = options.optimization == Optimization::Thorough;
    let stopped = || options.stop.load(Ordering::Relaxed);
    let mut population = Population::new(false);
    // Keep the opening ZIP. Explore changes to the underlying model
    // with the single transition row used by the substitution estimates.
    // Extra mixer keys depend on predictor order, so choose them again
    // after changing columns.
    let mut anchor = opening.params.clone();
    anchor.init_contexts();
    anchor.set_transitions(Vec::new());
    let program = Program::new(&page.source, anchor.dynamic_models != 0)?;
    let mut winner = page.rebuild(anchor.clone(), threads)?;
    let mut best = Parent::from(&winner);
    population.remember(best.size as u64 * 8, anchor.clone());
    // Reuse the earlier estimates as alternative parents. Keep the quote
    // mode fixed so dictionary edits use the same word ranks and markers.
    for round in &opening.scores.rounds {
        for (p, &size) in round.params.iter().zip(&round.sizes) {
            if p.dynamic_models == anchor.dynamic_models
                && p.max_memory_mib == anchor.max_memory_mib
                && p.fast_decode == anchor.fast_decode
            {
                let mut p = p.clone();
                p.init_contexts();
                p.transition_selectors.clear();
                population.remember(size as u64 * 8, p);
            }
        }
    }
    anchor.dictionary_order.clear();
    let mut refinement =
        Round { phase: Phase::Refine, params: vec![best.params.clone()], sizes: vec![best.size], winner: 0 };
    let mut ordered = zopfli::payload(best.html.as_bytes()).is_some();
    let mut reserve = Duration::from_millis(200);
    const BUDGET: Duration = Duration::from_millis(19850);
    let mut local_start = 0;
    let mut round = 0;
    let mut next_order = ORDER_INTERVAL;
    let mut reordered = None;
    let mut ties = Vec::new();
    // Keep the tuned mixer separate. It can produce a smaller ZIP even
    // when the underlying model is larger, and vice versa.
    let mut mixed = None::<BuildResult>;
    let mut mixed_size = usize::MAX;
    let time_left = |cost| !timed || start.elapsed() + cost < BUDGET;
    while !stopped() {
        // Only the timed search needs to reserve time for the final tuning.
        let done = if timed { !time_left(reserve * if ordered { 6 } else { 1 }) } else { round >= INITIAL_BATCHES };
        if !population.broad && done {
            // Only sweep offsets when they can share the compressed decoder.
            // Otherwise each would need a separate full-page compression.
            if ordered {
                // A different selector list offers new opportunities to
                // compress the decoder. Try those ties before rate changes.
                ties.sort_by_key(|p: &Params| {
                    p.sparse_selectors == best.params.sparse_selectors
                        && p.context_selectors == best.params.context_selectors
                });
                for params in std::iter::once(&best.params).chain(&ties) {
                    if stopped() || !time_left(reserve * 4) {
                        break;
                    }
                    let result = polish(page, &program, params, threads, 32, 0)?;
                    refinement.record(&mut winner, result);
                }
            }
            let can_polish = |reserve| !stopped() && time_left(reserve);
            if ordered && can_polish(reserve) {
                let result = remix(page, &program, &winner.params, threads)?;
                // The earlier mixer can still be better. Spend any remaining
                // batches on its order and rate as well as the new mix.
                let mut size = result.zip.len();
                let mut tuned = result.params.clone();
                refinement.record(&mut winner, result);
                if opening.zip.len() < size {
                    tuned = opening.params.clone();
                    tuned.init_contexts();
                    size = opening.zip.len();
                }
                // Removing the dictionary also removes its expansion code.
                // Only extend markers when a dictionary already paid for it.
                if !tuned.fast_decode && tuned.num_abbreviations != 0 {
                    for pass in [1, 3] {
                        if !can_polish(reserve * 2) {
                            break;
                        }
                        let finalists = markers::extensions(&program, &tuned, threads)?;
                        if finalists.is_empty() || stopped() {
                            break;
                        }
                        let mut result = page.finish::<257>(Search { finalists, rounds: vec![] }, threads)?;
                        if can_polish(reserve) {
                            let trial = polish(page, &program, &result.params, threads, 16, pass)?;
                            if trial.zip.len() < result.zip.len() {
                                result = trial;
                            }
                        }
                        if result.zip.len() >= size {
                            break;
                        }
                        size = result.zip.len();
                        tuned = result.params.clone();
                        refinement.record(&mut winner, result);
                    }
                }
                let mut pass = 0;
                while (timed || pass < 4) && can_polish(reserve) {
                    let before = Instant::now();
                    let result = polish(page, &program, &tuned, threads, 16, pass)?;
                    if result.zip.len() < size {
                        size = result.zip.len();
                        tuned = result.params.clone();
                    }
                    refinement.record(&mut winner, result);
                    reserve = reserve.max(before.elapsed());
                    pass += 1;
                }
            }
            if timed || stopped() {
                break;
            }
            let previous = best;
            let result = restart(page, &anchor, &program, threads)?;
            best = Parent::from(&result);
            reordered = None;
            ordered = zopfli::payload(best.html.as_bytes()).is_some();
            ties.clear();
            population = Population::new(true);
            population.remember(best.size as u64 * 8, best.params.clone());
            // The restart deliberately resets the markers. Retain the
            // verified dictionary for crossover with the fresh population.
            population.remember(previous.size as u64 * 8, previous.params);
            local_start = refinement.sizes.len();
            refinement.record(&mut winner, result);
            round = 0;
            continue;
        }
        // Bound the history of an infinite search. Keep the current
        // population and both leading candidates when recycling trials.
        if refinement.params.len() >= 4096 {
            local_start = 0;
            if refinement.winner > 0 {
                refinement.params.swap(1, refinement.winner);
                refinement.sizes.swap(1, refinement.winner);
                refinement.winner = 1;
            }
            refinement.params.truncate(refinement.winner + 1);
            refinement.sizes.truncate(refinement.winner + 1);
        }
        if population.broad && ordered && winner.zip.len() < mixed_size {
            mixed_size = winner.zip.len();
            let result = remix(page, &program, &winner.params, threads)?;
            if mixed.as_ref().is_none_or(|old| result.zip.len() < old.zip.len()) {
                mixed = Some(result);
            }
            continue;
        }
        // Keep exploring the best scoring page even while the new
        // population works its way down from a larger starting ZIP.
        if population.broad && ordered && population.tried.count >= next_order {
            let pass = next_order / ORDER_INTERVAL;
            let result = polish(page, &program, &winner.params, threads, 16, pass)?;
            refinement.record(&mut winner, result);
            if let Some(tuned) = &mut mixed
                && !stopped()
            {
                let result = polish(page, &program, &tuned.params, threads, 16, pass)?;
                if result.zip.len() < tuned.zip.len() {
                    *tuned = result;
                }
            }
            next_order += ORDER_INTERVAL;
            continue;
        }
        let before = Instant::now();
        let mut trials = if population.broad {
            population.batch::<9>(page, &best.params, round, &program, threads, &options.stop)?
        } else {
            population.batch::<5>(page, &best.params, round, &program, threads, &options.stop)?
        };
        let period = if population.broad { 7 } else { 8 };
        if round % period == 3 {
            // This estimate is deterministic until the local winner changes.
            // Keep it in the ranking without repeating the same order search.
            let estimate = reordered.get_or_insert_with(|| {
                let mut p = best.params.clone();
                let (_, tail) = zopfli::payload(best.html.as_bytes())?;
                let cost = order(page, &best.html, &mut p, true)?;
                Some((cost + tail, p))
            });
            trials.extend(estimate.clone());
        }
        trials.sort_by_key(|x| x.0);
        // Defer equal estimates for the same ordering sweep at both levels.
        let contender = trials.iter().find(|(_, p)| !refinement.params[local_start..].contains(p) && !ties.contains(p));
        if let Some((estimate, params)) = contender
            && !population.broad
            && ordered
            && estimate.div_ceil(8) == best.size as u64
        {
            ties.push(params.clone());
        } else if let Some((estimate, params)) = contender
            && (!ordered || *estimate <= best.size as u64 * 8)
        {
            let candidate = page.rebuild(params.clone(), threads)?;
            // A tie can compress better after reordering. Keep the
            // original parent on ties so this comparison is independent.
            if candidate.zip.len() < best.size {
                best = Parent::from(&candidate);
                population.last_gain = population.tried.count;
                reordered = None;
                ties.clear();
            }
            let reorder = population.broad && ordered && candidate.zip.len() <= winner.zip.len();
            refinement.record(&mut winner, candidate);
            if reorder && !stopped() {
                let params = refinement.params.last().unwrap();
                let result = polish(page, &program, params, threads, 16, 0)?;
                refinement.record(&mut winner, result);
            }
        }
        for (cost, p) in trials {
            population.remember(cost, p);
        }
        reserve = reserve.max(before.elapsed());
        round += 1;
    }
    if let Some(result) = mixed {
        refinement.record(&mut winner, result);
    }
    Ok(finish(opening, winner, refinement))
}

fn finish(mut opening: BuildResult, winner: BuildResult, mut refinement: Round) -> BuildResult {
    let mut rounds = std::mem::take(&mut opening.scores.rounds);
    // Report the opening last, but prefer it on ties so extending a
    // search preserves the original build unless it saves bytes.
    refinement.params.push(opening.params.clone());
    refinement.sizes.push(opening.zip.len());
    let mut result = if opening.zip.len() <= winner.zip.len() {
        refinement.winner = refinement.sizes.len() - 1;
        opening
    } else {
        winner
    };
    rounds.push(refinement);
    result.scores.rounds = rounds;
    result
}

#[test]
fn infinite_search_revisits_counts_and_mixer_histories() {
    let page = Page::parse_inline("<script>let x=1;x++</script>").unwrap();
    let program = Program::new(&page.source, true).unwrap();
    let mut best = Params { precision: 14, lag3_pairs: false, num_abbreviations: 0, ..Params::initial_search(32) };
    best.init_contexts();
    best.resolve().unwrap();
    // Keep the first verified ZIP when the next pass ties.
    let opening = page.rebuild(best.clone(), 1).unwrap();
    let candidate = page.rebuild(best.clone(), 1).unwrap();
    let round = || Round {
        phase: Phase::Refine,
        sizes: vec![candidate.zip.len()],
        params: vec![candidate.params.clone()],
        winner: 0,
    };
    let next = round();
    let result = finish(opening, candidate, next);
    assert_eq!(result.scores.rounds.len(), 1);
    let history = &result.scores.rounds[0];
    assert_eq!(history.params.len(), history.sizes.len());
    assert_eq!(history.params[history.winner], result.params);
    assert_eq!(history.sizes[history.winner], result.zip.len());
    assert_eq!(history.winner, 1);

    // Exercise the late batches directly without running the full search.
    let mut population = Population::new(true);
    population.remember(0, best.clone());
    // The initial context sweep takes priority even if the dictionary is empty.
    assert!(matches!(population.trial(&best, 17), Trial::Contexts));
    let counts = population.batch::<9>(&page, &best, 53, &program, 1, &false.into()).unwrap();
    for count in [40, 50, 60, 63] {
        assert!(counts.iter().any(|(_, p)| p.model_max_count == count));
    }
    let histories = population.batch::<9>(&page, &best, 74, &program, 1, &false.into()).unwrap();
    assert_eq!(histories.len(), 27);
    for slot in [0, 1, 3] {
        for lag in 0..9 {
            let mut expected = best.context_selectors.clone();
            expected[slot] ^= 1 << lag;
            assert!(histories.iter().any(|(_, p)| p.context_selectors == expected));
        }
    }
    let more = population.batch::<9>(&page, &best, 102, &program, 1, &false.into()).unwrap();
    assert!(!more.is_empty());
    for (_, p) in more {
        assert!(p.valid_contexts());
        assert!(!histories.iter().any(|(_, q)| p.context_selectors == q.context_selectors));
    }
    // Crossing the history boundary preserves recent trials. A local
    // gain switches the search back to its original mix of batches.
    population.tried = Trials::default();
    for i in 0..GENERATION {
        best.ans_offset = i as u32;
        assert!(population.tried.insert(&best));
    }
    assert!(!population.tried.insert(&best));
    assert!(matches!(population.trial(&best, 100), Trial::Tuning));
    population.last_gain = population.tried.count;
    assert!(matches!(population.trial(&best, 100), Trial::Contexts));
}
