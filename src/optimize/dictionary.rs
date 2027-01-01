//! Group JavaScript words by usage so related dictionary markers share high bits.
mod markers;

use super::{
    Column, CompressionParams as Params, Finalist, Page, Predictor, Prepared, Program, Property, Random, contexts,
    parallel, predictors, proposal, reorder, resolve_candidate,
};

fn model(p: &Params, order: &[u8]) -> Params {
    let mut params = p.clone();
    params.num_abbreviations = order.len();
    params.dictionary_order = order.to_vec();
    params.sparse_selectors = vec![0, 1, 2, 3, 5, 12, 15, 27, 29, 227, 369, 453];
    params.set_transitions(vec![7, 13, 0]);
    params.tuned(60, 8, 242)
}

const PREFIX: usize = 4;

// Keep the leading markers fixed and shuffle words within each prefix.
fn orders(lead: &Params, program: &Program) -> Vec<Params> {
    let mut grouped = lead.clone();
    program.group_calls(&mut grouped.dictionary_order);
    let mut rng = Random(1);
    let mut shuffle = |words: &mut [u8]| {
        for j in (1..words.len()).rev() {
            words.swap(j, rng.next(j + 1));
        }
    };
    let mut orders = vec![grouped; 4];
    for p in &mut orders[1..] {
        let order = &mut p.dictionary_order;
        for block in order[PREFIX..16].chunks_mut(4) {
            shuffle(block);
        }
        shuffle(&mut order[16..]);
    }
    orders
}

fn layout(base: &Params) -> Params {
    use Property::*;
    let mut p = base.tuned(48, 6, 210);
    for code in &mut p.context_selectors {
        if *code == Column::new(&[Open, Word], 0).code() {
            *code = Column::new(&[Open, Word], 1).code();
        } else if *code == Column::new(&[Byte, Word], 1).code() {
            *code = Column::new(&[Byte, Triple], 1).code();
        }
    }
    p.sparse_selectors = vec![0, 1, 2, 3, 5, 12, 15, 387, 29, 227, 369, 120];
    p
}

// Score the grouped order and three variations with the same model.
pub(super) fn grouped(
    page: &Page<'_>,
    program: &Program,
    initial: &Params,
    quotes: &[u8],
) -> Result<Vec<Params>, String> {
    let Some(words) = program.group_dictionary() else { return Ok(Vec::new()) };
    let contexts = contexts(&proposal(initial, 0, 1));
    let mut base = model(&predictors(&contexts[22])[3], &words);
    resolve_candidate(&mut base, page.source.len())?;
    // Preserve the decoder's predictor order when changing the histories.
    let input = program.abbreviate(words.len(), &words);
    let mut ordered = base.clone();
    reorder(page, &input, quotes, &mut ordered, &base, true)?;
    let mut trial = layout(&ordered);
    resolve_candidate(&mut trial, page.source.len())?;
    Ok(orders(&trial, program))
}

// Count mixer trials between visits, never the cheap marker permutations or
// the terminal states of a single model. Visit only at batch boundaries.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
pub(crate) struct Visits {
    last: usize,
    pass: usize,
}

#[cfg(not(target_arch = "wasm32"))]
impl Visits {
    fn due(&mut self, trials: usize) -> Option<usize> {
        if trials.saturating_sub(self.last) < 512 {
            return None;
        }
        self.last = trials;
        // First reconsider the newly tuned leader with the opening score.
        // Then vary the preceding context even if the leader stays put.
        let widths = [2, 1, 3, 4];
        let width = widths[self.pass];
        self.pass = (self.pass + 1) % widths.len();
        Some(width)
    }

    pub(crate) fn revisit(&mut self, trials: usize, program: &Program, best: &Params) -> Vec<Params> {
        let Some(width) = self.due(trials) else { return Vec::new() };
        let input = program.abbreviate(best.num_abbreviations, &best.dictionary_order);
        let orders = marker_orders(program, &input, width, 3);
        orders
            .into_iter()
            .map(|order| Params { num_abbreviations: order.len(), dictionary_order: order, ..best.clone() })
            .collect()
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn visits_follow_completed_batches() {
    let mut visits = Visits::default();
    assert_eq!(visits.due(511), None);
    assert_eq!(visits.due(529), Some(2));
    assert_eq!(visits.due(1024), None);
    assert_eq!(visits.due(1041), Some(1));
    // A large batch earns one visit, without accumulating a backlog.
    assert_eq!(visits.due(5000), Some(3));
    assert_eq!(visits.due(5000), None);
    assert_eq!(visits.due(5512), Some(4));
    assert_eq!(visits.due(6024), Some(2));
}

// Rank every reassignment of four distinct markers.
fn marker_orders(program: &Program, input: &Prepared, width: usize, keep: usize) -> Vec<Vec<u8>> {
    if !(10..=36).contains(&input.abbrs.len()) {
        return Vec::new();
    }
    let bytes: Vec<_> = input.abbrs.iter().map(|&(_, marker)| marker).collect();
    let similarity = input.marker_similarity(width);
    let best = markers::rank(&bytes, &similarity, keep);
    let order = program.marker_order(input);
    let mut orders = Vec::new();
    for indices in best {
        let candidate: Vec<_> = indices.into_iter().map(|i| order[i]).collect();
        if !orders.contains(&candidate) {
            orders.push(candidate);
        }
    }
    orders
}

pub(crate) fn context_dictionaries(
    program: &Program,
    lead: &Finalist,
    threads: usize,
) -> Result<Vec<Finalist>, String> {
    let orders = program.context_orders(&lead.input);
    let mut finalists = check_orders(program, &orders, &lead.params, threads)?;
    // Compare dictionaries under the same model. Reserve a second path
    // for a close alternative, including the original assignment.
    let mut parents: Vec<_> =
        std::iter::once(lead).chain(&finalists).map(|f| (super::loss(&f.masses), &f.input)).collect();
    parents.sort_by_key(|p| p.0);
    let limit = parents[0].0 + 12 * 8000;
    let original = program.marker_order(&lead.input);
    let mut extra = Vec::new();
    for (i, (cost, input)) in parents.into_iter().take(2).enumerate() {
        if cost > limit {
            break;
        }
        for candidate in marker_orders(program, input, 2, if i == 0 { 3 } else { 1 }) {
            if candidate != original && !orders.contains(&candidate) && !extra.contains(&candidate) {
                extra.push(candidate);
            }
        }
    }
    finalists.extend(check_orders(program, &extra, &lead.params, threads)?);
    Ok(finalists)
}

// A frequent suffix can be useful only with the tuned model. Keep each
// prediction stream for the final ZIP checks to avoid mixing it twice.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn extensions(program: &Program, base: &Params, threads: usize) -> Result<Vec<Finalist>, String> {
    let input = program.abbreviate(base.num_abbreviations, &base.dictionary_order);
    let orders = program.extended_orders(&input);
    let mut finalists = check_orders(program, &orders, base, threads)?;
    finalists.sort_by_cached_key(|f| super::loss(&f.masses));
    finalists.truncate(16);
    Ok(finalists)
}

// Every new assignment changes the input. Predict independent dictionaries
// in parallel and preserve their order when comparing complete ZIPs.
fn check_orders(program: &Program, orders: &[Vec<u8>], base: &Params, threads: usize) -> Result<Vec<Finalist>, String> {
    let workers = (threads / orders.len().max(1)).max(1);
    parallel(orders.len(), threads, |i| {
        let mut params = base.clone();
        params.dictionary_order.clone_from(&orders[i]);
        params.num_abbreviations = orders[i].len();
        let input = program.abbreviate(params.num_abbreviations, &params.dictionary_order);
        let f = Predictor::default().features(&params, input.code.as_bytes(), workers)?;
        let masses = f.mix(&params);
        Ok(Finalist { params, masses, quotes: f.quotes, input })
    })
}
