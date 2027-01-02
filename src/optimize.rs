// Screen candidate models before choosing how to spend the final ZIP searches.

pub(crate) mod combinations;
pub(crate) mod dictionary;

use crate::{
    CompressionParams,
    archive::OVERHEAD,
    html::Page,
    model::{Column, Features, MATRIX_BYTES_PER_WORKER, Predictor, Property},
    prepare::{Prepared, Program},
    rans::encode,
    score::parallel,
};
use serde::Serialize;
use std::sync::{Mutex, OnceLock};

pub(crate) struct Random(pub(crate) u64);

impl Random {
    pub(crate) fn next(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
        (self.0 >> 32) as usize % n
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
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

// Frequent individual histories from searches on the six benchmark games.
// Later rounds also sample all masks that fit the decoder's single-digit lags.
pub(crate) const HISTORIES: &[u16] = &[
    29, 7, 14, 15, 11, 401, 13, 402, 227, 201, 255, 49, 305, 27, 53, 101, 121, 225, 4, 226, 330, 423, 291, 354, 453,
    483, 10, 58, 42, 25, 113, 117, 241, 5, 248, 457, 120, 12, 59, 314, 21, 465, 306, 91, 456, 46, 61, 355, 391, 405,
    433, 105, 242, 406, 438, 497, 28, 39, 52, 62, 234, 243, 346, 369, 419, 20, 125, 231, 372, 404, 466,
];

// These short and long histories were selected by ranking complete ZIPs.
const FAMILIES: [&[u32]; 6] = [
    &[0, 1, 2, 3, 7, 14, 15, 25, 227, 255, 306, 405],
    &[0, 1, 2, 3, 11, 14, 29, 39, 113, 226, 354, 457],
    &[0, 1, 2, 3, 4, 15, 29, 42, 121, 346, 401, 423],
    &[0, 1, 2, 3, 7, 11, 15, 29, 58, 241, 291, 330],
    &[0, 1, 2, 3, 5, 14, 15, 27, 29, 227, 248, 369],
    &[0, 1, 2, 3, 7, 14, 15, 29, 227, 248, 401, 402],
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
    // Keep a comparable effective learning rate when adding mixer keys.
    pub(crate) fn set_transitions(&mut self, keys: Vec<u8>) {
        let scale = |n| match n {
            3 => 115,
            2 => 108,
            _ => 100,
        };
        let previous = scale(self.transition_selectors.len());
        let rate = (self.recip_learning_rate * scale(keys.len()) + previous / 2) / previous;
        self.transition_selectors = keys;
        self.recip_learning_rate = rate;
        self.pair_recip_learning_rate = rate;
    }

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

fn proposal(base: &CompressionParams, num_abbreviations: usize, dynamic_models: u8) -> CompressionParams {
    CompressionParams {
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
    }
}

fn longer_history(p: &CompressionParams) -> CompressionParams {
    let mut longer = p.tuned(50, 11, 190);
    longer.context_selectors[1] = Column::classes(&[], 15).code();
    longer
}

fn variations(phase: Phase, base: &CompressionParams) -> Vec<CompressionParams> {
    match phase {
        Phase::Refine => unreachable!("refinement uses its own candidate batches"),
        // Quote handling changes the normalized program and the available dictionary markers.
        Phase::Proposals => [0, 10, 30, 32]
            .into_iter()
            .flat_map(|num_abbreviations| {
                [1, 0].map(|dynamic_models| proposal(base, num_abbreviations, dynamic_models))
            })
            .collect(),
        Phase::Contexts => contexts(base),
        Phase::Predictors => predictors(base)
            .into_iter()
            .flat_map(|p| {
                // Extend the class history feeding the mixer from three bytes to four.
                let longer = longer_history(&p);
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
    // The zero terminating the final word stays outside the permutation.
    let end = script.find("0`")?;
    let start = script[..end].rfind('`')? + 1;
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
        let render = html.renderer(input, params, &f.quotes)?;
        order(html, &render(""), params, true)
    } else {
        None
    };
    let masses = f.mix(params);
    let render = html.renderer(input, params, &f.quotes)?;
    let page = render(&encode(&masses, params.precision, params.ans_offset));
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

// At 14-bit precision rANS represents probabilities as odd multiples of 1/32768.
// Rank prediction streams in thousandths of a bit before paying for full ZIPs.
pub(crate) fn loss(masses: &[i32]) -> u64 {
    static LOSS: std::sync::LazyLock<Vec<u32>> = std::sync::LazyLock::new(|| {
        (0..32768).map(|x| ((15. - (x.max(1) as f64).log2()) * 1000.).round() as u32).collect()
    });
    let costs = &*LOSS;
    masses.iter().map(|m| u64::from(costs[m.unsigned_abs() as usize])).sum()
}

// Run two independent stages concurrently, dividing the same worker
// limit between them. A small thread budget keeps the stages serial.
pub(crate) fn overlap<A: Send, B>(
    threads: usize,
    left_threads: usize,
    left: impl FnOnce(usize) -> Result<A, String> + Send,
    right: impl FnOnce(usize) -> Result<B, String>,
) -> Result<(A, B), String> {
    if left_threads == 0 || left_threads >= threads {
        return Ok((left(threads)?, right(threads)?));
    }
    std::thread::scope(|scope| {
        let job =
            std::thread::Builder::new().spawn_scoped(scope, move || left(left_threads)).map_err(|e| e.to_string())?;
        let other = right(threads - left_threads);
        let first = job.join().unwrap_or_else(|_| Err("search thread failed".into()))?;
        Ok((first, other?))
    })
}

// A good predictor can also tell the mixer when to trust the others.
// Try its hash as a second transition key, then combine the best keys.
// Each extra key learns at half the original key's rate and shares its
// table. It needs no new predictions or additional decoder allocation.
fn mixer_trials_with<T>(
    base: &CompressionParams,
    input: &Prepared,
    f: &Features<'_>,
    threads: usize,
    slots: std::ops::Range<u8>,
    keep: usize,
    other: impl FnOnce(usize) -> Result<T, String>,
) -> Result<(Vec<Finalist>, T), String> {
    let rank = |keys: Vec<Vec<u8>>, threads| {
        let mut ranked = parallel(keys.len(), threads, |i| {
            let mut params = base.clone();
            params.set_transitions(keys[i].clone());
            let masses = f.mix(&params);
            let loss = loss(&masses);
            Ok((loss, params, masses))
        })?;
        ranked.sort_by_key(|x| x.0);
        Ok::<_, String>(
            ranked
                .into_iter()
                .take(keep)
                .map(|(_, params, masses)| Finalist { params, masses, quotes: f.quotes.clone(), input: input.clone() })
                .collect::<Vec<_>>(),
        )
    };
    let mut finalists = rank(slots.map(|i| vec![i, 0]).collect(), threads)?;
    let mut pairs = Vec::new();
    for (i, a) in finalists.iter().enumerate() {
        for b in &finalists[..i] {
            let mut slots = [a.params.transition_selectors[0], b.params.transition_selectors[0]];
            slots.sort_unstable();
            pairs.push(vec![slots[0], slots[1], 0]);
        }
    }
    // Only three pairs survive the fast search. The history estimates
    // depend on the original mixer, so start them with the spare workers.
    let workers = if threads >= 2 * pairs.len() { pairs.len() } else { 0 };
    let (pairs, result) = overlap(threads, workers, |n| rank(pairs, n), other)?;
    finalists.extend(pairs);
    Ok((finalists, result))
}

pub(crate) fn mixer_trials(
    base: &CompressionParams,
    input: &Prepared,
    f: &Features<'_>,
    threads: usize,
    slots: std::ops::Range<u8>,
    keep: usize,
) -> Result<Vec<Finalist>, String> {
    mixer_trials_with(base, input, f, threads, slots, keep, |_| Ok(())).map(|(trials, ())| trials)
}

// Measure how much ten words save on the normalized source. Start every
// search with a few layouts from the same families used in later rounds.
fn opening(initial: &CompressionParams, plain: &Prepared, short: &Prepared) -> Result<Vec<CompressionParams>, String> {
    let len = plain.code.len() as u64;
    let saved = len.saturating_sub(short.code.len() as u64);

    // Dictionary limit, quote handling, context family, predictor layout
    // and extra mixer keys. Pair successors work well alongside either
    // short class histories or the enclosing delimiter and next byte.
    let layouts: &[(usize, bool, usize, usize, &[u8])] = if short.max_abbreviations > 10 && saved * 100 >= len * 15 {
        &[(30, true, 2, 6, &[13, 16]), (32, true, 25, 0, &[13])]
    } else if saved * 16 < len {
        &[(0, true, 9, 5, &[6, 13]), (0, false, 11, 4, &[1, 13])]
    } else {
        &[(10, true, 22, 3, &[7, 13]), (0, false, 11, 4, &[1, 13]), (10, false, 12, 8, &[])]
    };
    let contexts = contexts(&proposal(initial, 0, 1));
    layouts
        .iter()
        .map(|&(n, quotes, context, predictor, keys)| {
            let p = &predictors(&contexts[context])[predictor];
            let mut params = if n >= 30 { longer_history(p) } else { p.tuned(63, 8, 200) };
            params.num_abbreviations = n;
            params.dynamic_models = u8::from(quotes);
            params.set_transitions(keys.iter().copied().chain([0]).collect());
            resolve_candidate(&mut params)?;
            Ok(params)
        })
        .collect()
}

// Follow the mixer's original predictor hashes when reordering a decoder.
pub(crate) fn reorder(
    page: &Page<'_>,
    input: &Prepared,
    quotes: &[u8],
    p: &mut CompressionParams,
    base: &CompressionParams,
    deep: bool,
) -> Result<(), String> {
    let render = page.renderer(input, p, quotes)?;
    order(page, &render(""), p, deep);
    for (slot, &old) in base.transition_selectors.iter().enumerate() {
        let key = base.predictors().nth(old as usize).unwrap();
        let new = p.predictors().position(|c| c == key).unwrap();
        p.transition_selectors[slot] = new as u8;
    }
    Ok(())
}

// A cheap ZIP estimate accounts for the decoder as well as the payload.
// Use it only to choose which models enter the full offset search.
fn page_cost(
    page: &Page<'_>,
    input: &Prepared,
    quotes: &[u8],
    params: &CompressionParams,
    masses: &[i32],
) -> Result<usize, String> {
    let render = page.renderer(input, params, quotes)?;
    let html = render(&encode(masses, params.precision, params.ans_offset));
    Ok(zopfli::estimate(html.as_bytes()))
}

// Rank sparse history changes with one transition key, then try the best
// changes with a tuned mixer.
// Keep slots 0..16 intact until the final reorder so all mixer keys survive.
pub(crate) fn refine_fast(page: &Page<'_>, choices: &[Finalist], threads: usize) -> Result<Vec<Finalist>, String> {
    let mut lead = &choices[0];
    // Include grouped dictionaries when pricing the seed for selector edits.
    // Every opening layout still competes in the complete ZIP comparison.
    let mut best = usize::MAX;
    for trial in choices {
        let p = &trial.params;
        let cost = page_cost(page, &trial.input, &trial.quotes, p, &trial.masses)?;
        if cost < best {
            best = cost;
            lead = trial;
        }
    }
    let mut single;
    let converted = lead.params.transition_selectors.len() > 1;
    let base = if converted {
        single = lead.params.clone();
        single.set_transitions(vec![0]);
        &single
    } else {
        &lead.params
    };
    // Limit the extra matrix to about 24 MiB on the chart inputs. The
    // minimum pool still offers more than 14 distinct substitutions.
    let width = lead.input.code.len() * 7 * size_of::<u16>();
    let count = ((24 << 20) / width).clamp(4, 48);
    let mut union = base.clone();
    let pool: Vec<_> =
        HISTORIES.iter().copied().map(u32::from).filter(|v| !base.sparse_selectors.contains(v)).take(count).collect();
    union.sparse_selectors.extend_from_slice(&pool);
    let f = Predictor::default().features(&union, lead.input.code.as_bytes(), threads)?;
    // Converting the leader to one transition key rescales its learning
    // rates, so its masses no longer describe the converted base.
    let remixed = converted.then(|| f.mix(base));
    let masses = remixed.as_ref().unwrap_or(&lead.masses);
    // The selector order is already optimized, so the four shortest
    // histories may be anywhere in the list.
    let mut slots: Vec<_> = (0..base.sparse_selectors.len()).filter(|&i| base.sparse_selectors[i] > 3).collect();
    // Keep the short histories in the single edits. The CPU can also
    // trade masks 2 and 3 for better combinations with other changes.
    let original = slots.len();
    slots.extend((0..base.sparse_selectors.len()).filter(|&i| matches!(base.sparse_selectors[i], 2 | 3)));

    let old: Vec<_> = slots.iter().map(|&i| Column::context(base.sparse_selectors[i] as u16)).collect();
    let new: Vec<_> = pool.iter().map(|&v| Column::context(v as u16)).collect();
    let mut combined = Vec::new();
    let (mut extra, swaps) = mixer_trials_with(base, &lead.input, &f, threads, 1..17, 3, |n| {
        let ranked = f.substitutions(base, masses, &old, &new, n)?;
        combined = combinations::shortlist(&ranked, 4);
        Ok(ranked.into_iter().filter_map(|(_, change)| (change.0 < original).then_some(change)).collect::<Vec<_>>())
    })?;
    let mixer = &extra.iter().min_by_key(|x| loss(&x.masses)).unwrap().params;
    let multiple = 14 - combined.len()..14;
    let mut trials = parallel(16, threads, |i| {
        let mut params = mixer.clone();
        if multiple.contains(&i) {
            for &(slot, replacement) in &combined[i - multiple.start] {
                params.sparse_selectors[slots[slot]] = pool[replacement];
            }
        } else if i < 14 {
            let (slot, replacement) = swaps[i];
            params.sparse_selectors[slots[slot]] = pool[replacement];
        } else {
            // Start two ordering searches from different permutations of
            // the original columns. Neither changes the predictor set.
            // An initial proposal can win with the default columns implicit.
            params.init_contexts();
            let [(a, b), (c, d), (e, f)] = if i == 14 { [(2, 4), (8, 11), (0, 3)] } else { [(4, 5), (9, 16), (1, 10)] };
            params.context_selectors.swap(a, b);
            params.context_selectors.swap(c, d);
            params.sparse_selectors.swap(e, f);
        }
        reorder(page, &lead.input, &lead.quotes, &mut params, mixer, true)?;
        let masses = f.mix(&params);
        Ok((loss(&masses), params, masses))
    })?;
    trials.sort_by_key(|x| x.0);
    extra.extend(trials.into_iter().take(6).map(|(_, params, masses)| Finalist {
        params,
        masses,
        quotes: lead.quotes.clone(),
        input: lead.input.clone(),
    }));
    Ok(extra)
}

pub struct Search {
    pub finalists: Vec<Finalist>,
    pub rounds: Vec<Round>,
}

// Pool by input and update rule, independently of the three mixer
// history slots. In the predictor round this turns 45 full matrices
// into five unions, each reused by nine different layouts.
pub(crate) fn prediction_groups(candidates: &[CompressionParams]) -> Vec<(CompressionParams, Vec<usize>)> {
    let mut groups: Vec<(CompressionParams, Vec<usize>)> = Vec::new();
    for (i, params) in candidates.iter().enumerate() {
        // Fresh searches always use the full model. The histories draw on all
        // three successor tables and the word predictor stays last.
        debug_assert!(params.class_models && params.word_model && params.byte_successor && params.pair_successor);
        let Some((group, members)) = groups.iter_mut().find(|(g, _)| params.same_prediction_rules(g)) else {
            let mut group = params.clone();
            group.init_contexts();
            groups.push((group, vec![i]));
            continue;
        };
        // A later member can still use the implicit default layout.
        for code in params.predictors().take(17).map(Column::code) {
            if !group.context_selectors.contains(&code) {
                group.context_selectors.push(code);
            }
        }
        for &mask in &params.sparse_selectors {
            if !group.sparse_selectors.contains(&mask) {
                group.sparse_selectors.push(mask);
            }
        }
        members.push(i);
    }

    groups
}

fn matrix_bytes(input_len: usize, params: &CompressionParams) -> usize {
    input_len.saturating_mul(7 * params.columns() * size_of::<u16>())
}

// Shared unions stay live throughout the batch. Allow one independent
// prediction to make progress even when it exceeds the remaining budget.
fn matrix_slots(threads: usize, shared_bytes: usize, largest: usize) -> usize {
    if largest == 0 {
        return threads;
    }
    let available = threads.saturating_mul(MATRIX_BYTES_PER_WORKER).saturating_sub(shared_bytes);
    (available / largest).clamp(1, threads)
}

pub fn discover(html: &Page<'_>, mut best: CompressionParams, threads: usize) -> Result<(Search, bool), String> {
    best.transition_selectors.push(0);
    // Each quote mode has at most 128 seven-bit dictionary markers.
    // Keep prepared inputs stable so predictions can span search rounds.
    let programs = [const { OnceLock::new() }; 2];
    let prepared = [const { [const { OnceLock::new() }; 129] }; 2];
    let program = |mode: usize| {
        programs[mode].get_or_init(|| Program::new(&html.source, mode != 0)).as_ref().map_err(Clone::clone)
    };
    let prepare = |params: &CompressionParams| {
        let mode = params.dynamic_models as usize;
        let program = program(mode)?;
        let n = params.num_abbreviations.min(128);
        let orders = prepared[mode][n].get_or_init(|| {
            let mut orders = vec![(Vec::new(), OnceLock::new())];
            if n >= 5 {
                orders.extend(dictionary_orders(n).map(|order| (order, OnceLock::new())));
            }
            orders
        });
        let (order, input) =
            orders.iter().find(|(order, _)| *order == params.dictionary_order).ok_or("unknown dictionary order")?;
        Ok::<_, String>(input.get_or_init(|| program.abbreviate(n, order)))
    };
    let predictors = Mutex::new(Vec::<Predictor>::new());
    let ranked = Mutex::new(Vec::with_capacity(4));

    fn compute<'a>(
        predictors: &Mutex<Vec<Predictor>>,
        params: &CompressionParams,
        input: &'a Prepared,
        workers: usize,
    ) -> Result<Features<'a>, String> {
        let mut predictor = predictors.lock().unwrap().pop().unwrap_or_default();
        let features = predictor.features(params, input.code.as_bytes(), workers);
        predictors.lock().unwrap().push(predictor);
        features
    }

    let layouts = opening(&best, prepare(&proposal(&best, 0, 1))?, prepare(&proposal(&best, 10, 1))?)?;
    let exact = |base: &CompressionParams, input: &Prepared, workers| {
        let f = compute(&predictors, base, input, workers)?;
        let mut params = base.clone();
        reorder(html, input, &f.quotes, &mut params, base, !base.dictionary_order.is_empty())?;
        let masses = f.mix(&params);
        Ok(Finalist { params, masses, quotes: f.quotes, input: input.clone() })
    };
    let probe = |phase: Phase, candidates: Vec<CompressionParams>, threads: usize| {
        let measure = |i: usize, input: &Prepared, shared: Option<&Features<'_>>, workers| -> Result<_, String> {
            let params = &candidates[i];
            let own;
            let f = match shared {
                Some(features) => features,
                None => {
                    own = compute(&predictors, params, input, workers)?;
                    &own
                }
            };
            let mut params = params.clone();
            let (size, masses, page) = estimate(html, input, f, &mut params, phase == Predictors)?;
            // Different dictionary limits or unused quote models can produce
            // identical pages. Keep the earliest probe for each distinct page.
            let rank = (size, phase, i);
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
        };

        // Preserve the original indices for ranking and diagnostics,
        // irrespective of the scheduling order.
        let mut measured = Vec::with_capacity(candidates.len());
        let groups = prediction_groups(&candidates);
        for batch in groups.chunks(threads) {
            let mut unions = Vec::new();
            let mut tasks = Vec::new();
            let mut shared_bytes = 0usize;
            let mut largest = 0;
            for (group, members) in batch {
                let input = prepare(group)?;
                let bytes = matrix_bytes(input.code.len(), group);
                let union = if members.len() > 1 && bytes <= MATRIX_BYTES_PER_WORKER {
                    shared_bytes = shared_bytes.saturating_add(bytes);
                    unions.push((group, input));
                    Some(unions.len() - 1)
                } else {
                    None
                };
                for &i in members {
                    if union.is_none() {
                        largest = largest.max(matrix_bytes(input.code.len(), &candidates[i]));
                    }
                    tasks.push((i, input, union));
                }
            }
            let shared = parallel(unions.len(), threads, |index| {
                let (group, input) = unions[index];
                compute(&predictors, group, input, threads / unions.len())
            })?;
            let slots = matrix_slots(threads, shared_bytes, largest);
            let workers = threads / slots.min(tasks.len());
            measured.extend(parallel(tasks.len(), slots, |task| {
                let (i, input, union) = tasks[task];
                let result = measure(i, input, union.map(|g| &shared[g]), workers)?;
                Ok((i, result))
            })?);
        }
        measured.sort_unstable_by_key(|v| v.0);

        let (candidates, sizes): (Vec<_>, Vec<_>) = measured.into_iter().map(|(_, result)| result).unzip();
        let winner = (0..candidates.len()).min_by_key(|&i| sizes[i]).unwrap();
        Ok::<_, String>(Round { phase, params: candidates, sizes, winner })
    };

    use Phase::*;
    let mut candidates = variations(Proposals, &best);
    if layouts.iter().all(|p| p.num_abbreviations >= 30) {
        // A strong dictionary saving makes the unabridged program both
        // expensive and unlikely to win. Still compare a shorter one.
        candidates.retain(|p| p.num_abbreviations > 0);
    }
    for params in &mut candidates {
        resolve_candidate(params)?;
    }
    // Opening layouts and proposals depend only on the input. Divide workers
    // evenly among proposals and use the remainder for the opening layouts.
    // If the two sets cannot fit in a single batch, run them in sequence.
    let mut largest = 0;
    for params in &layouts {
        largest = largest.max(matrix_bytes(prepare(params)?.code.len(), params));
    }
    let open = |threads: usize| {
        let slots = matrix_slots(threads, 0, largest).min(layouts.len());
        parallel(layouts.len(), slots, |i| exact(&layouts[i], prepare(&layouts[i])?, threads / slots))
    };
    let jobs = layouts.len() + candidates.len();
    let workers = threads - candidates.len() * (threads / jobs);
    let workers = if matrix_slots(workers, 0, largest) < layouts.len() { threads } else { workers };
    let (first, proposals) = overlap(threads, workers, open, |n| probe(Proposals, candidates, n))?;
    let mut rounds = vec![proposals];
    let seed = first.iter().min_by_key(|f| loss(&f.masses)).unwrap();
    let large = seed.input.code.len() > 40_000;
    // The later selector search covers combinations of histories. Keep
    // representatives of each family here, independent of worker count.
    let shortlist =
        seed.input.code.len() <= 60_000 && zopfli::payload(ranked.lock().unwrap()[0].2.as_bytes()).is_some();
    for phase in [Contexts, Predictors] {
        let mut candidates = variations(phase, &ranked.lock().unwrap()[0].1.params);
        if phase == Contexts {
            for params in &mut candidates {
                resolve_candidate(params)?;
            }
        }
        if phase == Predictors && large {
            // Keep all nine layouts, but defer dictionary permutations to
            // the extended search on long programs.
            candidates.retain(|p| p.dictionary_order.is_empty());
        }
        if shortlist {
            // Contexts are grouped by successor pair, then by the six
            // history families. Probe all six and both forms of the pair.
            // Predictor groups contain five tunings per layout. Longer
            // inputs already skip dictionary permutations.
            let indices: &[usize] = match phase {
                Contexts => &[0, 1, 2, 6, 9, 10, 11, 12, 15, 22, 24, 25, 26, 33, 36, 46],
                Predictors if large && candidates.len() == 18 => {
                    &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 12, 13, 14, 15, 16, 17]
                }
                Predictors if !large => &[0, 1, 2, 3, 4, 13, 15, 16, 17, 20, 25, 28, 37, 40, 43, 44],
                _ => &[],
            };
            if !indices.is_empty() {
                candidates = indices.iter().map(|&i| candidates[i].clone()).collect();
            }
        } else if phase == Contexts && large {
            // Cross the opening leader with every context layout. Test the
            // other families only with the plain pair successor.
            let pair = Column::new(&[Property::Pair], 0).code();
            let mut histories = seed.params.sparse_selectors.clone();
            histories.sort_unstable();
            candidates.retain(|p| p.sparse_selectors == histories || p.context_selectors[13] == pair);
        }
        rounds.push(probe(phase, candidates, threads)?);
    }

    // Keep the opening layouts alongside the best estimates for complete ZIP scoring.
    let ranked = ranked.into_inner().unwrap();
    let separate_payload = zopfli::payload(ranked[0].2.as_bytes()).is_some();
    // Keep the original shortlist intact. Each additional dictionary gets
    // the same complete ZIP comparison as the other opening candidates.
    let mut finalists: Vec<_> = ranked.into_iter().map(|(_, finalist, _)| finalist).chain(first).collect();
    let program = program(1)?;
    // This mode reserves all quote bytes. Dictionary substitutions
    // cannot change the sequence of quotes seen by the decoder.
    let quotes = &finalists.iter().find(|f| f.params.dynamic_models != 0).unwrap().quotes;
    let trials = dictionary::grouped(html, program, &best, quotes)?;
    if !trials.is_empty() {
        let workers = (threads / trials.len()).max(1);
        finalists.extend(parallel(trials.len(), threads, |i| {
            let p = &trials[i];
            let input = program.abbreviate(p.num_abbreviations, &p.dictionary_order);
            exact(p, &input, workers)
        })?);
    }
    Ok((Search { finalists, rounds }, separate_payload))
}

#[test]
fn independent_predictions_share_the_matrix_budget() {
    let params = proposal(&CompressionParams::initial_search(32), 0, 1);
    let bytes = matrix_bytes(500_000, &params);
    assert_eq!(bytes, 210_000_000);
    assert_eq!(matrix_slots(24, 0, bytes), 5);
    assert_eq!(matrix_slots(24, 0, MATRIX_BYTES_PER_WORKER), 24);
    assert_eq!(matrix_slots(4, MATRIX_BYTES_PER_WORKER, MATRIX_BYTES_PER_WORKER), 3);
    assert_eq!(matrix_slots(1, 0, bytes), 1);
    assert_eq!(matrix_slots(24, 0, 0), 24);
}

#[test]
fn context_families_recheck_memory() {
    for limit in [32, 64, 128, 256, 512, 1024, 2048] {
        let initial = CompressionParams::initial_search(limit);
        let base = variations(Phase::Proposals, &initial).remove(0);
        let mut seen = std::collections::HashSet::new();
        for mut params in std::iter::once(base.clone()).chain(contexts(&base)) {
            let selectors = &params.sparse_selectors;
            assert!(selectors.windows(2).all(|w| w[0] < w[1]));
            assert_eq!(selectors.len(), 12);
            resolve_candidate(&mut params).unwrap();
            assert_eq!(params.sparse_selectors.len(), 12);
            assert_eq!(params.context_bits, 14 + limit.ilog2() as u8);
            assert!(params.table_bytes() <= crate::params::MAX_ARRAY_BYTES);
            assert!(seen.insert(params));
        }
        assert_eq!(seen.len(), 1 + 8 * FAMILIES.len());
    }
}

#[test]
fn predictor_unions_preserve_every_mix() {
    let source = "let a='abc';a+=a;foo({x:a,b:x[2]});".repeat(25);
    let program = Program::new(&source, true).unwrap();
    let mut predictor = Predictor::default();
    for n in [0, 10] {
        let mut base = CompressionParams::initial_search(32);
        base.lag3_pairs = false;
        base.num_abbreviations = n;
        base.transition_selectors.push(0);
        resolve_candidate(&mut base).unwrap();
        let trials = variations(Phase::Predictors, &base);
        let groups = prediction_groups(&trials);
        assert_eq!(groups.len(), 5);
        for (common, members) in groups {
            assert_eq!(members.len(), 9);
            let input = program.abbreviate(n, &common.dictionary_order);
            let data = input.code.as_bytes();
            let shared = predictor.features(&common, data, 1).unwrap();
            for i in members {
                let p = &trials[i];
                assert_eq!(p.dictionary_order, common.dictionary_order);
                let own = predictor.features(p, data, 1).unwrap();
                assert_eq!(shared.mix(p), own.mix(p), "trial {i}");
            }
        }
    }

    // A proposal can reach refinement before any explicit layout wins.
    // Rebuild all of its refinements without the extra prediction columns.
    let html = format!("<script>{source}</script>");
    let page = Page::parse_inline(&html).unwrap();
    let mut params = proposal(&CompressionParams::initial_search(32), 10, 1);
    params.transition_selectors.push(0);
    resolve_candidate(&mut params).unwrap();
    assert!(params.context_selectors.is_empty());
    let input = program.abbreviate(10, &[]);
    let features = predictor.features(&params, input.code.as_bytes(), 1).unwrap();
    let lead = Finalist { masses: features.mix(&params), quotes: features.quotes, params, input };
    // A multi-key leader must rank the same substitutions as its single-key
    // equivalent, even though the original prediction errors are different.
    let mut multi = lead.params.clone();
    multi.set_transitions(vec![0, 1]);
    let masses = predictor.features(&multi, lead.input.code.as_bytes(), 1).unwrap().mix(&multi);
    assert_ne!(masses, lead.masses);
    let converted = Finalist { params: multi, masses, quotes: lead.quotes.clone(), input: lead.input.clone() };
    let from_multi = refine_fast(&page, &[converted], 2).unwrap();
    let trials = refine_fast(&page, &[lead], 2).unwrap();
    assert_eq!(from_multi.len(), trials.len());
    for (a, b) in from_multi.iter().zip(&trials) {
        assert_eq!(a.params, b.params);
    }
    assert_eq!(trials.len(), 12);
    for trial in trials {
        let own = predictor.features(&trial.params, trial.input.code.as_bytes(), 1).unwrap();
        assert_eq!(trial.masses, own.mix(&trial.params));
    }
}
