//! Explore promising models together, starting from the context round.
//! Use estimated costs to explore, then rebuild contenders exactly as a saved build.

use crate::{
    BuildOptions, BuildResult, CompressionParams as Params, Optimization, Page, Phase, Round,
    archive::OVERHEAD,
    model::{Column, FOLDED, Features, GROUPS, Predictor},
    optimize::{Finalist, Search, estimate, order, predictors},
    pack::offsets,
    prepare::{Prepared, Program},
    rans::encode_many,
    render::render,
    score::parallel,
};
use std::{
    collections::{HashSet, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    sync::atomic::Ordering,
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
    fn next(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
        (self.0 >> 32) as usize % n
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
    tried: Trials,
    last_gain: usize,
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

const THOROUGH_BATCHES: usize = 96;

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
        Self { parents: Vec::new(), tried: Trials::default(), last_gain: 0, rng: Random(114731), broad }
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

    // Revisit the best verified ZIP so a misleading estimate cannot steer
    // the entire search. Vary the counts together with the learning rate.
    fn proposals(&mut self, best: &Params, round: usize) -> Vec<Params> {
        let p = if !self.broad {
            if self.rng.next(3) == 0 { self.parent() } else { canonical(best.clone()) }
        } else if round < 6 || round.is_multiple_of(3) {
            canonical(best.clone())
        } else {
            self.parent()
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
        let mut swaps = f.substitutions(p, &from, &columns, threads)?;
        // The mixer itself depends on these three columns. Changing them
        // requires a separate prediction table with updated history rows.
        if contexts {
            swaps.retain(|&(i, _)| i > 1 && i != 3);
        }
        let replace = |q: &mut Params, i: usize, v: usize| {
            if contexts {
                q.context_selectors[i] = pool[v];
            } else {
                q.sparse_selectors[i + 4] = u32::from(pool[v]);
            }
        };
        let mut trials = Vec::new();
        let singles = if !contexts {
            16
        } else if self.broad {
            32
        } else {
            20
        };
        let limit = if self.broad { 48 } else { 32 };
        for &(i, v) in &swaps {
            let mut q = p.clone();
            replace(&mut q, i, v);
            q.sparse_selectors.sort_unstable();
            if self.tried.insert(&q) {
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
                if self.tried.insert(&q) {
                    trials.push(q);
                }
                if trials.len() == limit {
                    return Ok(trials);
                }
            }
        }
        Ok(trials)
    }
}

// The payload and closing HTML form separate DEFLATE blocks. For equal
// predictions their cheapest terminal state works for every decoder order.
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
    let mut html = page.wrap(&render(input, p, &payloads[0], &f.quotes)?)?;
    if let Some((_, mut tail)) = zopfli::payload(html.as_bytes()) {
        for (offset, body) in states.into_iter().zip(payloads).skip(1) {
            let candidate = page.wrap(&render(input, p, &body, &f.quotes)?)?;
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
    ) -> Result<Vec<(u64, Params)>, String> {
        let trial = self.trial(best, round);
        let contexts = matches!(trial, Trial::Contexts);
        let influence = matches!(trial, Trial::Contexts | Trial::Histories);
        let extended = self.broad && round >= 48;
        let mut trials = match trial {
            Trial::Contexts | Trial::Histories => vec![],
            Trial::Dictionary => self.dictionaries(best, program.word_count(), extended),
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
            evaluate::<N>(page, &input, &f, trials[*id].clone(), masses)
        })
    }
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
    let mut candidates = parallel(trials.len(), threads.min(8), |i| {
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
    let mut finalists = parallel(orders, threads, |i| {
        let mut params = base.clone();
        if i > 0 {
            let mut rng = Random((pass * orders + i) as u64);
            for _ in 0..i {
                let n = params.sparse_selectors.len();
                params.sparse_selectors.swap(rng.next(n), rng.next(n));
                let folded = [2, 4, 5, 6, 7];
                params.context_selectors.swap(folded[rng.next(5)], folded[rng.next(5)]);
                params.context_selectors.swap(8 + rng.next(9), 8 + rng.next(9));
            }
            let decoder = page.render(&input, &params, &[], &f.quotes)?;
            order(page, &decoder, &mut params, true);
            // The tuned mixer follows predictor hashes when a selector moves.
            for (slot, &old) in base.transition_selectors.iter().enumerate() {
                let key = base.predictors().nth(old as usize).unwrap();
                let new = params.predictors().position(|c| c == key).unwrap();
                params.transition_selectors[slot] = new as u8;
            }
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
            let (_, tail) = best_payload(page, &input, &f, &mut params, masses, group)?;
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

// A good predictor can also tell the mixer when to trust the others.
// Try its hash as a second transition key, then combine the best keys.
// Each extra key learns at half the original key's rate and shares its
// table. It needs no new predictions or additional decoder allocation.
fn remix(page: &Page<'_>, program: &Program, base: &Params, threads: usize) -> Result<BuildResult, String> {
    let input = program.abbreviate(base.num_abbreviations, &base.dictionary_order);
    let f = Predictor::default().features(base, input.code.as_bytes(), threads)?;
    let rank = |keys: Vec<Vec<u8>>, percent: u32| {
        let rate = (base.recip_learning_rate * percent + 50) / 100;
        let mut ranked = parallel(keys.len(), threads, |i| {
            let mut params = base.clone();
            params.recip_learning_rate = rate;
            params.pair_recip_learning_rate = rate;
            params.transition_selectors = keys[i].clone();
            let masses = f.mix(&params);
            let loss = masses.iter().map(|m| u64::from(LOSS[m.unsigned_abs() as usize])).sum::<u64>();
            Ok((loss, Finalist { params, masses, quotes: f.quotes.clone(), input: input.clone() }))
        })?;
        ranked.sort_by_key(|x| x.0);
        Ok::<_, String>(ranked.into_iter().map(|(_, f)| f).take(6).collect::<Vec<_>>())
    };
    let mut finalists = rank((1..base.columns() as u8).map(|i| vec![i, 0]).collect(), 108)?;
    let mut pairs = Vec::new();
    for (i, a) in finalists.iter().enumerate() {
        for b in &finalists[..i] {
            let mut slots = [a.params.transition_selectors[0], b.params.transition_selectors[0]];
            slots.sort_unstable();
            pairs.push(vec![slots[0], slots[1], 0]);
        }
    }
    finalists.extend(rank(pairs, 115)?);
    // Even a single transition can benefit from the tuned cache layout.
    let params = Params { transition_selectors: vec![0], ..base.clone() };
    finalists.push(Finalist { masses: f.mix(&params), params, quotes: f.quotes, input });
    page.finish::<129>(Search { finalists, rounds: vec![] }, threads)
}

impl Round {
    // A new population can start above the previous winner. Use complete
    // ZIP sizes across both, retaining the earliest result on a tie.
    fn record(&mut self, result: &BuildResult) {
        if result.zip.len() < self.sizes[self.winner] {
            self.winner = self.sizes.len();
        }
        self.params.push(result.params.clone());
        self.sizes.push(result.zip.len());
    }
}

pub(crate) fn search(
    page: &Page<'_>,
    options: &BuildOptions,
    threads: usize,
    search: Search,
    start: Instant,
) -> Result<BuildResult, String> {
    let Search { finalists, mut rounds } = search;
    let mut population = Population::new(false);

    // Branch from two distinct pages with the same quote model, so all
    // dictionary edits use the same word ranks and available markers.
    let mode = finalists[0].params.dynamic_models;
    let program = Program::new(&page.source, mode != 0)?;
    let models = finalists
        .iter()
        .filter(|f| f.params.dynamic_models == mode)
        .take(2)
        .flat_map(|f| predictors(&f.params))
        .flat_map(|p| [p.tuned(50, 8, 200), p.tuned(50, 10, 200)])
        .collect::<Vec<_>>();
    let anchor = finalists[0].params.clone();
    drop(finalists);
    let seeds = independent::<5>(page, &program, &models, threads)?;
    // Rank by bits before rounding the estimates for the score report.
    let winner = (0..seeds.len()).min_by_key(|&i| seeds[i].0).unwrap();
    let mut best = page.rebuild(seeds[winner].1.clone(), threads)?;
    let mut batch = Round { phase: Phase::Predictors, params: vec![], sizes: vec![], winner };
    for (cost, p) in seeds {
        batch.params.push(p.clone());
        batch.sizes.push(cost.div_ceil(8) as usize);
        population.remember(cost, p);
    }
    rounds.push(batch);
    let mut refinement =
        Round { phase: Phase::Refine, params: vec![best.params.clone()], sizes: vec![best.zip.len()], winner: 0 };
    let mut ordered = zopfli::payload(best.html.as_bytes()).is_some();
    // Use the opening sweep to budget for the first batch, then leave
    // enough time even for the slowest batch seen so far.
    let mut reserve = start.elapsed();
    let mut local_start = 0;
    let mut round = 0;
    let mut next_order = ORDER_INTERVAL;
    let mut reordered = None;
    let mut ties = Vec::new();
    // Keep the tuned mixer separate. It can produce a smaller ZIP even
    // when the underlying model is larger, and vice versa.
    let mut mixed = None::<BuildResult>;
    let mut mixed_size = usize::MAX;
    let timed = options.optimization == Optimization::Thorough;
    while !options.stop.load(Ordering::Relaxed) {
        let done = if timed {
            // Leave a second batch's worth of time for comparing tied pages.
            let remaining = if ties.is_empty() { reserve } else { reserve * 2 };
            round >= THOROUGH_BATCHES || start.elapsed() + remaining >= Duration::from_secs(20)
        } else {
            // Give this population two more sweeps only if at least half
            // of the first sweep's batches found a contender worth zipping.
            round >= 3 * THOROUGH_BATCHES || round >= THOROUGH_BATCHES && refinement.sizes.len() <= THOROUGH_BATCHES / 2
        };
        if done && !population.broad {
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
                    if options.stop.load(Ordering::Relaxed)
                        || timed && start.elapsed() + reserve >= Duration::from_secs(20)
                    {
                        break;
                    }
                    refinement.record(&polish(page, &program, params, threads, if timed { 32 } else { 16 }, 0)?);
                }
            }
            if timed
                && ordered
                && !options.stop.load(Ordering::Relaxed)
                && start.elapsed() + reserve / 2 < Duration::from_secs(20)
            {
                let result = remix(page, &program, &refinement.params[refinement.winner], threads)?;
                refinement.record(&result);
                if !options.stop.load(Ordering::Relaxed) && start.elapsed() + reserve * 2 / 3 < Duration::from_secs(20)
                {
                    refinement.record(&polish(page, &program, &result.params, threads, 16, 0)?);
                }
            }
            if timed || options.stop.load(Ordering::Relaxed) {
                break;
            }
            best = restart(page, &anchor, &program, threads)?;
            reordered = None;
            ordered = zopfli::payload(best.html.as_bytes()).is_some();
            population = Population::new(true);
            population.remember(best.zip.len() as u64 * 8, best.params.clone());
            local_start = refinement.sizes.len();
            refinement.record(&best);
            round = 0;
            continue;
        }
        // Bound the history of an open-ended search. Keep the current
        // population and both verified endpoints when recycling trials.
        if refinement.params.len() >= 4096 {
            local_start = 0;
            let winner = refinement.winner;
            if winner > 0 {
                refinement.params.swap(1, winner);
                refinement.sizes.swap(1, winner);
                refinement.winner = 1;
            }
            refinement.params.truncate(refinement.winner + 1);
            refinement.sizes.truncate(refinement.winner + 1);
        }
        if population.broad && ordered && refinement.sizes[refinement.winner] < mixed_size {
            mixed_size = refinement.sizes[refinement.winner];
            let result = remix(page, &program, &refinement.params[refinement.winner], threads)?;
            if mixed.as_ref().is_none_or(|old| result.zip.len() < old.zip.len()) {
                mixed = Some(result);
            }
            continue;
        }
        // Keep exploring the smallest verified page even while the new
        // population works its way down from a larger starting ZIP.
        if population.broad && ordered && population.tried.count >= next_order {
            let winner = &refinement.params[refinement.winner];
            let pass = next_order / ORDER_INTERVAL;
            refinement.record(&polish(page, &program, winner, threads, 16, pass)?);
            if let Some(tuned) = &mut mixed
                && !options.stop.load(Ordering::Relaxed)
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
            population.batch::<9>(page, &best.params, round, &program, threads)?
        } else {
            population.batch::<5>(page, &best.params, round, &program, threads)?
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
        // At -O2, save estimated ties for the final order comparison.
        // An improvement can rule them all out without a single rebuild.
        let contender = trials.iter().find(|(_, p)| !refinement.params[local_start..].contains(p) && !ties.contains(p));
        if let Some((estimate, params)) = contender
            && timed
            && ordered
            && estimate.div_ceil(8) == best.zip.len() as u64
        {
            ties.push(params.clone());
        } else if let Some((estimate, params)) = contender
            && (!ordered || *estimate <= best.zip.len() as u64 * 8)
        {
            let candidate = page.rebuild(params.clone(), threads)?;
            refinement.record(&candidate);
            // A tie can compress better after reordering. Keep the
            // original parent on ties so this comparison is independent.
            if population.broad
                && ordered
                && candidate.zip.len() == refinement.sizes[refinement.winner]
                && !options.stop.load(Ordering::Relaxed)
            {
                refinement.record(&polish(page, &program, &candidate.params, threads, 16, 0)?);
            }
            if candidate.zip.len() < best.zip.len() {
                best = candidate;
                population.last_gain = population.tried.count;
                reordered = None;
                ties.clear();
            }
        }
        for (cost, p) in trials {
            population.remember(cost, p);
        }
        reserve = reserve.max(before.elapsed());
        round += 1;
    }
    if let Some(result) = mixed {
        refinement.record(&result);
    }
    let winner = &refinement.params[refinement.winner];
    if &best.params != winner || best.scores.screen.is_some() {
        best = page.rebuild(winner.clone(), threads)?;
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
    // Exercise the late batches directly without running the full search.
    let mut population = Population::new(true);
    population.remember(0, best.clone());
    // The initial context sweep takes priority even if the dictionary is empty.
    assert!(matches!(population.trial(&best, 17), Trial::Contexts));
    let counts = population.batch::<9>(&page, &best, 53, &program, 1).unwrap();
    for count in [40, 50, 60, 63] {
        assert!(counts.iter().any(|(_, p)| p.model_max_count == count));
    }
    let histories = population.batch::<9>(&page, &best, 74, &program, 1).unwrap();
    assert_eq!(histories.len(), 27);
    for slot in [0, 1, 3] {
        for lag in 0..9 {
            let mut expected = best.context_selectors.clone();
            expected[slot] ^= 1 << lag;
            assert!(histories.iter().any(|(_, p)| p.context_selectors == expected));
        }
    }
    let more = population.batch::<9>(&page, &best, 102, &program, 1).unwrap();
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
