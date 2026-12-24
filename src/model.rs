// Predictor ported from Roadroller+ (burntcustard/roadroller at 85f46f2).

use crate::CompressionParams;

pub struct Contexts<'a> {
    data: &'a [u8],
    deltas: Vec<u32>,
    pub quotes: Vec<u8>,
}

impl<'a> Contexts<'a> {
    pub fn new(data: &'a [u8], dynamic: bool) -> Self {
        let mut quotes = Vec::new();
        let mut quote = 0;
        let mut deltas = vec![0; data.len()];

        if dynamic {
            for (&b, delta) in data.iter().zip(&mut deltas) {
                if quote != 0 {
                    *delta = 129;
                    if b == quote {
                        quote = 0;
                    }
                } else if matches!(b, 34 | 39 | 96) {
                    quote = b;
                    if !quotes.contains(&b) {
                        quotes.push(b);
                    }
                }
            }
            quotes.sort_unstable();
        }

        Self { data, deltas, quotes }
    }

    // A byte keeps a rolling history of its successors in 12-bit slots.
    // A pair keeps just its last successor. The decoder uses negative keys
    // for both tables so neither can overwrite decoded bytes.
    fn successors(&self, pair: bool) -> impl Iterator<Item = u32> + '_ {
        let mask = if pair { 16383 } else { 127 };
        let mut recent = vec![0u32; mask + 1];
        let mut prev = 0;

        self.data.iter().zip(&self.deltas).map(move |(&byte, delta)| {
            let h = recent[prev].wrapping_mul(997).wrapping_add(*delta);
            recent[prev] = if pair { u32::from(byte) } else { recent[prev] << 12 | u32::from(byte) };
            prev = (prev << 7 | byte as usize) & mask;
            h
        })
    }

    // Both the selector ranker and the exact predictor match JS 32-bit arithmetic.
    // None selects the rolling word hash instead of a byte-history mask.
    pub fn hashes(&self, mask: Option<u32>) -> impl Iterator<Item = u32> + '_ {
        self.history(mask, false)
    }

    fn history(&self, mask: Option<u32>, classes: bool) -> impl Iterator<Item = u32> + '_ {
        let distances: Vec<_> =
            (0..31).rev().filter(|i| mask.is_some_and(|m| m >> i & 1 != 0)).map(|i| i + 1).collect();
        let mut word = 0u32;

        self.data.iter().enumerate().map(move |(i, &byte)| {
            let mut h = 0u32;
            if mask.is_some() {
                for &d in &distances {
                    if i >= d {
                        let b = self.data[i - d];
                        let symbol = match b {
                            b'A'..=b'Z' | b'a'..=b'z' if classes => b & 96,
                            b'0'..=b'9' if classes => b'0',
                            _ => b,
                        };
                        h = h.wrapping_add(symbol as u32).wrapping_mul(997);
                    }
                }
            } else {
                h = word.wrapping_mul(997);
                // Start property names in a different context from other words.
                word =
                    if byte.is_ascii_alphabetic() { h.wrapping_add(u32::from(byte)) } else { u32::from(byte == b'.') };
            }
            h.wrapping_add(self.deltas[i])
        })
    }
}

// The mixer only needs the exact prediction index. Share one log-odds
// table instead of storing a floating-point value for every bit and model.
enum Predictions {
    Normal(Vec<u16>),
    Wide(Vec<u32>),
}

pub struct Features<'a> {
    input: &'a [u8],
    columns: Vec<Column>,
    values: Predictions,
    odds: Vec<f64>,
    pub quotes: Vec<u8>,
}

// Pack the common 16-bit prediction, 8-bit count and owner into four bytes.
// Wider values in saved parameters use the full tuple instead.
type Cell = (u32, u16, u16);

trait Slot: Copy + Default {
    fn read(self) -> Cell;

    fn write(cell: Cell) -> Self;
}

impl Slot for Cell {
    fn read(self) -> Cell {
        self
    }

    fn write(cell: Cell) -> Self {
        cell
    }
}

impl Slot for u32 {
    fn read(self) -> Cell {
        (self & 65535, (self >> 16) as u8 as u16, (self >> 24) as u16)
    }

    fn write((p, count, owner): Cell) -> Self {
        p | (count as u32) << 16 | (owner as u32) << 24
    }
}

fn zeros<T: Default + Clone>(n: usize) -> Result<Vec<T>, String> {
    let mut values = Vec::new();
    values.try_reserve_exact(n).map_err(|e| e.to_string())?;
    values.resize(n, T::default());
    Ok(values)
}

// Only a small fraction of the decoder's context space is touched in each
// column. Map its 32-cell pages into a dense, reusable table. Both a page and
// its cells carry the column tag, so assigning a new page needs no clearing.
const PAGE: usize = 32;

#[derive(Default)]
pub struct Predictor {
    table: Vec<u32>,
    pages: Vec<u32>,
    tag: u16,
}

impl Predictor {
    pub fn features<'a>(
        &mut self,
        params: &CompressionParams,
        input: &'a [u8],
        threads: usize,
    ) -> Result<Features<'a>, String> {
        if !input.is_ascii() {
            return Err("predictor input must be ASCII".into());
        }

        let columns: Vec<_> = params.predictors().collect();
        let len = input.len().checked_mul(7 * columns.len()).ok_or("input too long")?;
        let size = 1usize << params.context_bits;

        // The first five prefixes lie in 1..=31 and touch at most two 32-cell
        // pages, even across a wrap. Each remaining prefix can add one page.
        let cells = size.min(input.len().saturating_mul(4 * PAGE));
        let pages = if cells < size { size / PAGE } else { 0 };

        let contexts = Contexts::new(input, params.dynamic_models != 0);
        let values = if params.precision > 16 || params.model_max_count > 255 {
            let mut values = zeros(len)?;
            params
                .predict(&contexts, &columns, &mut zeros::<Cell>(cells)?, &mut zeros(pages)?, 0, |i, p| values[i] = p);
            Predictions::Wide(values)
        } else {
            let mut values = zeros(len)?;
            let fill = |predictor: &mut Self, group: &[Column], out: &mut [u16]| {
                if predictor.tag + group.len() as u16 > 255 {
                    predictor.pages.fill(0);
                    predictor.table.fill(0);
                    predictor.tag = 0;
                }
                if predictor.table.len() < cells {
                    predictor.table = vec![0; cells];
                }
                if predictor.pages.len() < pages {
                    predictor.pages = zeros(pages)?;
                }
                params.predict(
                    &contexts,
                    group,
                    &mut predictor.table,
                    &mut predictor.pages[..pages],
                    predictor.tag,
                    |i, p| out[i] = p as u16,
                );
                predictor.tag += group.len() as u16;
                Ok::<_, String>(())
            };
            // Search already uses its workers across candidates. For a saved build,
            // cap extra predictor tables at 64 MiB and avoid spawning for tiny inputs.
            let scratch = (cells + pages) * size_of::<u32>();
            let workers = threads.min(4).min(1 + (64 << 20) / scratch.max(1));
            if workers > 1 && columns.len() > 1 && input.len() >= 4096 {
                let width = columns.len().div_ceil(workers);
                let (local, rest) = values.split_at_mut(width * input.len() * 7);
                let mut chunks = columns[width..].chunks(width).zip(rest.chunks_mut(local.len()));
                // Write disjoint column ranges in mixer order, keeping the first
                // range on the calling thread. Each worker needs its own tags.
                std::thread::scope(|scope| {
                    let mut handles = Vec::new();
                    let mut result = chunks.try_for_each(|(group, out)| {
                        let worker = move || fill(&mut Self::default(), group, out);
                        handles
                            .push(std::thread::Builder::new().spawn_scoped(scope, worker).map_err(|e| e.to_string())?);
                        Ok(())
                    });
                    result = result.and_then(|_| fill(self, &columns[..width], local));
                    for handle in handles {
                        result = result.and(handle.join().unwrap_or_else(|_| Err("prediction thread failed".into())));
                    }
                    result
                })?;
            } else {
                fill(self, &columns, &mut values)?;
            }
            Predictions::Normal(values)
        };

        let scale = 1u32 << params.precision;
        let odds = (0..scale)
            .map(|p| {
                let f = p * 2 + 1;
                (f as f64 / (scale * 2 - f) as f64).ln()
            })
            .collect();
        Ok(Features { input, columns, values, odds, quotes: contexts.quotes })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Column {
    Classes(u32),
    ByteSuccessor,
    PairSuccessor,
    Sparse(u32),
    Word,
}

impl CompressionParams {
    // Keep this order aligned with the decoder's selector list.
    fn predictors(&self) -> impl Iterator<Item = Column> + '_ {
        use Column::*;
        crate::params::CLASS_MASKS
            .into_iter()
            .filter(move |_| self.class_models)
            .map(Classes)
            .chain(
                [self.byte_successor.then_some(ByteSuccessor), self.pair_successor.then_some(PairSuccessor)]
                    .into_iter()
                    .flatten(),
            )
            .chain(self.sparse_selectors.iter().copied().map(Sparse))
            .chain(self.word_model.then_some(Word))
    }

    // Reuse requires the same prepared input and the same updates to each
    // requested column. Dropping columns can change the resolved context width.
    pub(crate) fn can_reuse(&self, base: &Self) -> bool {
        self.context_bits == base.context_bits
            && self.dynamic_models == base.dynamic_models
            && self.miss_cap == base.miss_cap
            && self.model_max_count == base.model_max_count
            && self.model_recip_base_count == base.model_recip_base_count
            && self.num_abbreviations == base.num_abbreviations
            && self.precision == base.precision
            && self.surprise == base.surprise
            && self.predictors().all(|col| base.predictors().any(|other| col == other))
    }

    fn predict<S: Slot>(
        &self,
        contexts: &Contexts<'_>,
        columns: &[Column],
        table: &mut [S],
        pages: &mut [u32],
        first: u16,
        mut save: impl FnMut(usize, u32),
    ) {
        let base = 1. / self.model_recip_base_count as f64;
        let scale = 1u32 << self.precision;
        let shift = 29 - self.precision;
        let mask = (1usize << self.context_bits) - 1;

        // Truncate the floating quotient before the arithmetic shift, as in the decoder.
        let update = |p: u32, bit: u32, count: u16| {
            let delta = ((bit * scale) as i32 - p as i32) << shift;
            let change = (delta as f64 / (count as f64 + base)) as i32 >> shift;
            (p as i32 + change) as u32
        };
        // A new context always starts at 50% and reaches count one, even on a miss.
        let initial = [0, 1].map(|bit| update(scale / 2, bit, 1));

        let mut col = 0;
        let mut predict = |hashes: &mut dyn Iterator<Item = u32>| {
            let mut next = 0;
            let owner = first + col as u16 + 1;
            // Write each model contiguously instead of striding across the whole matrix.
            let mut index = col * contexts.data.len() * 7;
            col += 1;

            for (&byte, h) in contexts.data.iter().zip(hashes) {
                let symbol = 128 + u32::from(byte);
                for k in (0..7).rev() {
                    let bit = (byte >> k & 1) as u32;
                    let prefix = symbol >> (k + 1);
                    let mut address = h.wrapping_add(prefix) as usize & mask;
                    if !pages.is_empty() {
                        let page = &mut pages[address / PAGE];
                        // Eight tag bits and up to 2^21 page numbers (26 context bits).
                        if *page >> 24 != u32::from(owner) {
                            *page = (u32::from(owner) << 24) | next;
                            next += 1;
                        }
                        address = (*page as usize & 0xffffff) * PAGE + address % PAGE;
                    }

                    let slot = &mut table[address];
                    let (p, count, tag) = slot.read();
                    if tag != owner {
                        save(index, scale / 2);
                        index += 1;
                        *slot = S::write((initial[bit as usize], 1, owner));
                        continue;
                    }
                    save(index, p);
                    index += 1;

                    let miss = if self.surprise {
                        (bit * scale).abs_diff(p) > 3 * scale / 8
                    } else {
                        (p >= scale / 2) != (bit != 0)
                    };
                    let limit = if self.miss_cap != 0 && miss { self.miss_cap } else { self.model_max_count };
                    let count = (count + 1).min(limit);
                    *slot = S::write((update(p, bit, count), count, owner));
                }
            }
        };

        for &column in columns {
            match column {
                Column::Classes(mask) => predict(&mut contexts.history(Some(mask), true)),
                Column::ByteSuccessor => predict(&mut contexts.successors(false)),
                Column::PairSuccessor => predict(&mut contexts.successors(true)),
                Column::Sparse(mask) => predict(&mut contexts.hashes(Some(mask))),
                Column::Word => predict(&mut contexts.hashes(None)),
            }
        }
        debug_assert_eq!(col, columns.len());
    }
}

impl Features<'_> {
    pub fn mix(&self, params: &CompressionParams) -> Vec<i32> {
        // Specialize the common widths so LLVM can unroll the ordered sum.
        let columns = params.columns();
        match &self.values {
            Predictions::Normal(v) if columns == 16 => self.mix_width::<16>(params, v),
            Predictions::Normal(v) if columns == 23 => self.mix_width::<23>(params, v),
            Predictions::Normal(v) if columns == 20 => self.mix_width::<20>(params, v),
            Predictions::Normal(v) => self.mix_width::<0>(params, v),
            Predictions::Wide(v) => self.mix_width::<0>(params, v),
        }
    }

    fn mix_width<const WIDTH: usize>(&self, params: &CompressionParams, values: &[impl Copy + Into<u32>]) -> Vec<i32> {
        let m = if WIDTH == 0 { params.columns() } else { WIDTH };
        let mut chars = vec![0.; 128 * m];
        let mut pairs = vec![0.; 128 * 128 * m];
        let pair_cells = if params.lag3_pairs { 128 * 128 * m } else { m };
        // Give each pair involving the third byte back its own mixer weights.
        let mut skip_pairs = vec![0.; pair_cells];
        let mut old_pairs = vec![0.; pair_cells];
        let mut transitions = vec![0.; if params.transition_model { 128 * 128 * m } else { m }];
        let mut prefixes = vec![0.; 128 * m];
        let mut contextual = vec![0.; if params.history > 0 { 128 * m } else { m }];
        let mut output = Vec::with_capacity(self.input.len() * 7);

        let theta = 2i32 << params.precision;
        let lr = params.recip_learning_rate as f64;
        let ratio = lr / params.pair_recip_learning_rate as f64;
        let bias = if params.mixer_bias { 0.1 } else { 0. };
        let (mut prev, mut older) = (0, 0);
        let stride = self.input.len() * 7;
        let columns: Vec<_> = params
            .predictors()
            .map(|column| {
                let i = self.columns.iter().position(|&c| c == column).unwrap();
                &values[i * stride..][..stride]
            })
            .collect();
        debug_assert_eq!(columns.len(), m);
        let mut odds = vec![0.; m];

        for (position, &byte) in self.input.iter().enumerate() {
            let extra = if params.history == 0 || position < params.history as usize {
                0
            } else {
                self.input[position - params.history as usize] as usize * m
            };
            let global = &mut contextual[extra..extra + m];
            let third = if position < 3 { 0 } else { self.input[position - 3] as usize };
            let pair_start = |byte: usize| if params.lag3_pairs { (byte * 128 + third) * m } else { 0 };
            let skip = &mut skip_pairs[pair_start(prev)..][..m];
            let old = &mut old_pairs[pair_start(older)..][..m];
            let char_row = &mut chars[prev * m..][..m];
            let pair_row = &mut pairs[(prev * 128 + older) * m..][..m];

            let mut prefix = 1;
            for k in (0..7).rev() {
                let bit = (byte >> k) & 1;
                let prefix_row = &mut prefixes[prefix * m..][..m];
                let start = if params.transition_model { (prev * 128 + prefix) * m } else { 0 };
                let transition = &mut transitions[start..start + m];

                // Gather the odds once for both the ordered sum and the weight updates.
                let index = position * 7 + (6 - k);
                for (x, col) in odds.iter_mut().zip(&columns) {
                    *x = self.odds[col[index].into() as usize];
                }
                let mut logit = 0.;
                // Match the decoder's addition order exactly, including rounding.
                for (i, &x) in odds.iter().enumerate() {
                    let weight = global[i] + bias + char_row[i] + pair_row[i] + prefix_row[i];
                    logit -= (weight + (transition[i] + skip[i] + old[i])) * x;
                }

                let prob = (((theta - 1) as f64 / (1. + logit.exp())) as i32) | 1;
                output.push(if bit == 1 { prob } else { prob - theta });

                let error = bit as f64 - prob as f64 / theta as f64;
                for (i, &x) in odds.iter().enumerate() {
                    let delta = x / lr * error;
                    global[i] += delta;
                    char_row[i] += delta;
                    pair_row[i] += delta * ratio;
                    prefix_row[i] += delta;
                    if params.transition_model {
                        transition[i] += delta * 2.;
                    }
                    if params.lag3_pairs {
                        skip[i] += delta;
                        old[i] += delta;
                    }
                }
                prefix = prefix * 2 + bit as usize;
            }
            (older, prev) = (prev, byte as usize);
        }
        output
    }
}

#[test]
fn paged_predictions_match_dense_across_tag_wrap() {
    let input = b"let a='abc';a+=a;".repeat(8);
    let contexts = Contexts::new(&input, true);
    let mut predictor = Predictor::default();

    for (precision, runs) in [(8, 23), (17, 1)] {
        let params = CompressionParams { context_bits: 16, precision, ..CompressionParams::initial_search(1) };
        let mut expected = vec![0; input.len() * 7 * params.columns()];
        params.predict(
            &contexts,
            &params.predictors().collect::<Vec<_>>(),
            &mut vec![Cell::default(); 1 << 16],
            &mut [],
            0,
            |i, p| expected[i] = p,
        );

        for _ in 0..runs {
            match predictor.features(&params, &input, 1).unwrap().values {
                Predictions::Normal(v) => assert!(v.into_iter().map(u32::from).eq(expected.iter().copied())),
                Predictions::Wide(v) => assert_eq!(v, expected),
            }
        }
    }
}

#[test]
fn shared_columns_match_independent_predictions() {
    let data = b"let a='abc';a+=a;".repeat(256);
    let mut predictor = Predictor::default();
    let mut base = CompressionParams { context_bits: 20, ..CompressionParams::initial_search(1) };
    base.sparse_selectors.push(513); // Leave a partial group on the last worker.
    let shared = predictor.features(&base, &data, 1).unwrap();
    for threads in [2, 4] {
        let parallel = predictor.features(&base, &data, threads).unwrap();
        let (Predictions::Normal(a), Predictions::Normal(b)) = (&shared.values, parallel.values) else {
            panic!("expected normal predictions");
        };
        assert_eq!(*a, b);
    }
    let subset = CompressionParams {
        byte_successor: false,
        class_models: false,
        history: 0,
        mixer_bias: false,
        recip_learning_rate: 1000,
        sparse_selectors: vec![6, 1, 0],
        ..base.clone()
    };
    assert!(subset.can_reuse(&base));
    assert!(!base.can_reuse(&subset));
    assert_eq!(shared.mix(&subset), predictor.features(&subset, &data, 1).unwrap().mix(&subset));

    let wider = CompressionParams { context_bits: base.context_bits + 1, ..subset.clone() };
    let other_rule = CompressionParams { surprise: !base.surprise, ..subset };
    assert!(!wider.can_reuse(&base));
    assert!(!other_rule.can_reuse(&base));
}
