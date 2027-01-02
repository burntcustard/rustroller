// Predictor ported from Roadroller+ (burntcustard/roadroller at 85f46f2).

use crate::CompressionParams;

#[cfg(target_arch = "x86_64")]
mod fast;
mod influence;

// Keep adjacent seven-bit symbols close, then leave room for bit prefixes
// and the quote offset. Both multipliers were chosen by measuring ZIPs.
// Reusing 137 and 97 elsewhere in the decoder also helps compression.
pub(crate) const HASH_MULTIPLIER: u32 = 137;
pub(crate) const WORD_MULTIPLIER: u32 = 97;
pub(crate) const QUOTE_OFFSET: u32 = 999_999;
pub(crate) const MATRIX_BYTES_PER_WORKER: usize = 48 << 20;

struct History {
    word: u32,
    punctuation: u32,
    open: u16,
    closed: u16,
    successors: [u8; 3],
    quoted: bool,
}

struct Contexts<'a> {
    data: &'a [u8],
    history: Vec<History>,
    classes: Vec<u8>,
}

impl<'a> Contexts<'a> {
    fn new(data: &'a [u8], params: &CompressionParams) -> (Self, Vec<u8>) {
        let mut history = Vec::with_capacity(data.len());
        let mut quotes = Vec::new();
        let mut quote = 0;
        let mut stack = Vec::new();
        let (mut word, mut punctuation, mut closed) = (0, 0, 0);
        let table = |enabled, bits| if enabled { vec![0; 1usize << bits] } else { Vec::new() };
        let mut recent =
            [table(params.byte_successor, 7), table(params.pair_successor, 14), table(params.pair_successor, 21)];
        let mut prev = 0usize;
        for &byte in data {
            // Read the last successor before remembering the new one. Each
            // table keys on the low seven, fourteen or twenty-one bits.
            let mut successors = [0; 3];
            for (table, value) in recent.iter_mut().zip(&mut successors) {
                if !table.is_empty() {
                    let key = prev & (table.len() - 1);
                    *value = std::mem::replace(&mut table[key], byte);
                }
            }
            let open = stack.last().map_or(0, |&(tag, _)| tag);
            history.push(History { word, punctuation, open, closed, successors, quoted: quote != 0 });

            if params.dynamic_models != 0 {
                if quote == byte {
                    quote = 0;
                } else if quote == 0 && matches!(byte, 34 | 39 | 96) {
                    quote = byte;
                    if !quotes.contains(&byte) {
                        quotes.push(byte);
                    }
                }
            }
            word = next_word(word, byte);
            if !byte.is_ascii_alphanumeric() {
                punctuation = punctuation << 7 | u32::from(byte);
            }
            // Remember the preceding byte and delimiter type at each opener.
            // Restore the outer punctuation history at each closer.
            match byte {
                b'(' | b'[' | b'{' => {
                    let tag = ((prev as u16 & 127) | 128) << 2 | u16::from(byte >> 5);
                    stack.push((tag, punctuation));
                    punctuation = 0;
                }
                b')' | b']' | b'}' => (closed, punctuation) = stack.pop().unwrap_or_default(),
                _ => {}
            }
            prev = prev << 7 | byte as usize;
        }
        quotes.sort_unstable();
        let classes = data.iter().map(|&byte| class(byte) as u8).collect();
        (Self { data, history, classes }, quotes)
    }

    fn mixer_rows(&self, params: &CompressionParams) -> Vec<[u16; 3]> {
        if params.class_models {
            let [pair, class, bracket] = params.history_columns();
            self.hashes(pair)
                .zip(self.hashes(class))
                .zip(self.hashes(bracket))
                .map(|((pair, class), bracket)| [pair as u16, (class & 8191) as u16, (bracket & 4095) as u16])
                .collect()
        } else {
            Vec::new()
        }
    }

    fn hashes(&self, column: Column) -> impl Iterator<Item = u32> + '_ {
        let mut hashes = vec![0; self.data.len()];
        self.fill_hashes(column, &mut hashes);
        hashes.into_iter()
    }

    // Sweep each lag over the full input. The work for adjacent positions
    // is independent, so the compiler can vectorize the hash recurrence.
    fn fill_hashes(&self, column: Column, hashes: &mut [u32]) {
        hashes.fill(0);
        for &property in column.properties {
            for (h, history) in hashes.iter_mut().zip(&self.history) {
                use Property::*;
                let value = match property {
                    Open => u32::from(history.open),
                    Kind => u32::from(history.open & 3),
                    Closed => u32::from(history.closed),
                    Punctuation => history.punctuation,
                    Word => history.word,
                    Byte => u32::from(history.successors[0]),
                    Pair => u32::from(history.successors[1]),
                    Triple => u32::from(history.successors[2]),
                };
                *h = append(*h, value);
            }
        }
        let data = if column.classes { &self.classes[..] } else { self.data };
        for lag in column.lags() {
            // Adding an absent lag in JS resets the accumulator to zero.
            let (missing, rest) = hashes.split_at_mut((lag as usize).min(data.len()));
            missing.fill(0);
            for (h, &byte) in rest.iter_mut().zip(data) {
                *h = append(*h, u32::from(byte));
            }
        }
        for (h, history) in hashes.iter_mut().zip(&self.history) {
            *h = append(*h, if history.quoted { QUOTE_OFFSET } else { 0 });
        }
    }
}

fn append(hash: u32, value: u32) -> u32 {
    hash.wrapping_mul(HASH_MULTIPLIER).wrapping_add(value)
}

fn class(byte: u8) -> u32 {
    u32::from(match byte {
        b'A'..=b'Z' | b'a'..=b'z' => byte & 96,
        b'0'..=b'9' => b'0',
        _ => byte,
    })
}

// Keep letters after a dot or digit distinct from ordinary word starts.
fn next_word(word: u32, byte: u8) -> u32 {
    if byte.is_ascii_alphabetic() {
        word.wrapping_mul(WORD_MULTIPLIER).wrapping_add(u32::from(byte.to_ascii_lowercase()))
    } else if byte.is_ascii_digit() {
        48
    } else {
        u32::from(byte == b'.')
    }
}

// The predictor learns at a different resolution from the final rANS
// probability. Ten bits leave six for the observation count in the decoder.
pub(crate) const SCALE: u32 = 1024;
// In units of 10,000 to match the decoder's compact exponent notation.
// A near-total miss keeps two observations and an even prediction keeps six.
pub(crate) const SURPRISE_LIMIT: u32 = 137;

// Rust and JavaScript math libraries can disagree by a few ULPs. At 1e9
// adjacent doubles are 2^-23 apart. Round the odds and the input to exp
// to this grid in both languages before computing the integer rANS mass.
fn rounded(x: f64) -> f64 {
    x + 1e9 - 1e9
}

// Share half-log-odds across columns. Absorbing the factor of two into
// the learning rates and bias saves a multiplication in the decoder.
// The decoder computes the same values lazily.
static ODDS: std::sync::LazyLock<[f64; SCALE as usize]> = std::sync::LazyLock::new(|| {
    let half = f64::from(SCALE / 2);
    std::array::from_fn(|p| rounded(((p as f64 - half) / half).atanh()))
});

pub struct Features<'a> {
    contexts: Contexts<'a>,
    columns: Vec<Column>,
    values: Vec<u16>,
    history_columns: [Column; 3],
    history_rows: Vec<[u16; 3]>,
    pub quotes: Vec<u8>,
}

fn zeros<T: Default + Clone>(n: usize) -> Result<Vec<T>, String> {
    let mut values = Vec::new();
    values.try_reserve_exact(n).map_err(|e| e.to_string())?;
    values.resize(n, T::default());
    Ok(values)
}

// Map each column's sparse context space into 128-cell pages. Tag each
// page once and initialize all 128 predictions together on its first use.
// The low 24 bits hold the page index, at most 2^19 for 26 context bits.
const PAGE: usize = 128;

#[derive(Default)]
struct Table<T> {
    cells: Vec<T>,
    pages: Vec<u32>,
    tag: u16,
}

impl<T: Default + Clone> Table<T> {
    fn prepare(&mut self, cells: usize, pages: usize, columns: usize) -> Result<(), String> {
        if self.tag + columns as u16 > u16::from(u8::MAX) {
            self.pages.fill(0);
            self.tag = 0;
        }
        self.cells.clear();
        self.cells.try_reserve_exact(cells).map_err(|e| e.to_string())?;
        if self.pages.len() != pages {
            self.pages = zeros(pages)?;
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct Predictor {
    compact: Table<u16>,
    wide: Table<u32>,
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

        // Adjacent repeats in saved sparse selectors can share predictions.
        let mut columns: Vec<_> = params.predictors().collect();
        columns.dedup();
        let len = input.len().checked_mul(7 * columns.len()).ok_or("input too long")?;
        let size = 1usize << params.context_bits;

        // All seven prefixes lie in 1..=127 and touch at most two pages,
        // even when the context wraps around the end of the table.
        let cells = size.min(input.len().saturating_mul(2 * PAGE));
        // Reserving room for a whole column does not mean we touch it.
        // For large tables, initialize only the pages actually visited.
        let pages = if cells < size || size > (1 << 21) { size / PAGE } else { 0 };

        let (contexts, quotes) = Contexts::new(input, params);
        // A six-bit count and ten-bit prediction have just 65,536 states.
        // Share their exact transitions between all columns and workers.
        // Larger counts and short inputs use the same calculation directly.
        let base = 1. / f64::from(params.model_recip_base_count);
        let updates = if params.context_bytes_per_entry() == 2 && len >= 2 * 65536 {
            params.update_table(base)
        } else {
            Vec::new()
        };
        // Let the OS fault in zero pages on the workers that write them.
        // Keep fallible allocation beyond the search's 48 MiB matrix limit.
        let mut values = if len <= MATRIX_BYTES_PER_WORKER / size_of::<u16>() { vec![0; len] } else { zeros(len)? };
        let mut jobs = columns.iter().copied().zip(values.chunks_mut((input.len() * 7).max(1)));
        let fill = |predictor: &mut Self, group: &mut dyn Iterator<Item = (Column, &mut [u16])>| {
            if updates.is_empty() {
                let table = &mut predictor.wide;
                table.prepare(cells, pages, columns.len())?;
                params.predict(&contexts, group, table, SCALE / 2, |state, bit| params.update(state, bit, base));
            } else {
                let table = &mut predictor.compact;
                table.prepare(cells, pages, columns.len())?;
                let updates = updates.as_array::<65536>().unwrap();
                let update = |state: u32, bit: u32| updates[state as usize][bit as usize];
                params.predict(&contexts, group, table, (SCALE / 2) as u16, update);
            }
            Ok::<_, String>(())
        };
        // Limit extra scratch tables to 128 MiB and avoid spawning for tiny inputs.
        let cell_bytes = if updates.is_empty() { size_of::<u32>() } else { size_of::<u16>() };
        let scratch = cells * cell_bytes + pages * size_of::<u32>();
        let workers = threads.min(columns.len()).min(1 + (128 << 20) / scratch.max(1));
        if workers > 1 && input.len() >= 4096 {
            // Sparse histories can touch many more pages than short ones.
            // Assign columns on demand, keeping their original output order.
            let jobs = std::sync::Mutex::new(jobs);
            let fill = |p: &mut Self| fill(p, &mut std::iter::from_fn(|| jobs.lock().unwrap().next()));
            std::thread::scope(|scope| {
                let mut handles = Vec::new();
                let mut result = (1..workers).try_for_each(|_| {
                    let worker = || fill(&mut Self::default());
                    handles.push(std::thread::Builder::new().spawn_scoped(scope, worker).map_err(|e| e.to_string())?);
                    Ok(())
                });
                result = result.and_then(|_| fill(self));
                for handle in handles {
                    result = result.and(handle.join().unwrap_or_else(|_| Err("prediction thread failed".into())));
                }
                result
            })?;
        } else {
            fill(self, &mut jobs)?;
        }
        // The decoder reuses these three hashes from the selector loop.
        // A candidate can share predictions but use a different mixer history.
        let history_rows = contexts.mixer_rows(params);
        Ok(Features { contexts, columns, values, history_columns: params.history_columns(), history_rows, quotes })
    }
}

// Each predictor hashes named properties of the output array, followed
// by byte lags in descending order. These names also appear in the decoder.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Property {
    Open = b'e',
    Kind = b'n',
    Closed = b't',
    Punctuation = b'x',
    Word = b'a',
    Byte = b'r',
    Pair = b'l',
    Triple = b'i',
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Column {
    pub properties: &'static [Property],
    mask: u32,
    pub classes: bool,
}

impl Column {
    pub(crate) const fn new(properties: &'static [Property], mask: u32) -> Self {
        Self { properties, mask, classes: false }
    }

    pub(crate) const fn classes(properties: &'static [Property], mask: u32) -> Self {
        Self { properties, mask, classes: true }
    }

    pub fn lags(self) -> impl Iterator<Item = u32> {
        (0..31).rev().filter(move |i| self.mask >> i & 1 != 0).map(|i| i + 1)
    }
}

// These columns also supply the mixer histories.
const PAIR_HISTORY: Column = Column::classes(&[], 3);
const CLASS_HISTORY: Column = Column::classes(&[], 7);
const BRACKET_HISTORY: Column = Column::classes(&[Property::Open], 1);

// A compact selector stores nine lag bits, a property group and a flag for
// character classes. Only the first nine groups are safe to fold: their
// values cannot be ASCII letters or digits.
pub(crate) const GROUPS: &[&[Property]] = {
    use Property::*;
    &[
        &[],
        &[Open],
        &[Kind],
        &[Closed],
        &[Punctuation],
        &[Closed, Open],
        &[Punctuation, Open],
        &[Punctuation, Kind],
        &[Closed, Kind],
        &[Byte],
        &[Pair],
        &[Triple],
        &[Word],
        &[Punctuation, Word],
        &[Kind, Word],
        &[Closed, Word],
        &[Byte, Word],
        &[Open, Triple],
        &[Open, Word],
        &[Pair, Word],
        &[Triple, Word],
        &[Pair, Open],
        &[Byte, Open],
        &[Kind, Triple],
        &[Closed, Triple],
        &[Punctuation, Triple],
        &[Pair, Triple],
        &[Byte, Triple],
        &[Byte, Kind],
        &[Pair, Kind],
    ]
};
pub(crate) const FOLDED: u16 = 1 << 15;

impl Column {
    pub(crate) fn context(code: u16) -> Self {
        let group = ((code & !FOLDED) >> 9) as usize;
        Self { properties: GROUPS[group], mask: (code & 511) as u32, classes: code >= FOLDED }
    }

    pub(crate) fn code(self) -> u16 {
        let group = GROUPS.iter().position(|&g| g == self.properties).unwrap() as u16;
        (if self.classes { FOLDED } else { 0 }) | (group << 9) | self.mask as u16
    }
}

impl CompressionParams {
    // Fresh searches always use the full model. Make its first 17 columns
    // explicit before replacing any of them or pooling their predictions.
    pub(crate) fn init_contexts(&mut self) {
        if self.context_selectors.is_empty() {
            self.context_selectors = self.predictors().take(17).map(Column::code).collect();
        }
    }

    pub(crate) fn valid_contexts(&self) -> bool {
        let keys = &self.context_selectors;
        keys.is_empty()
            || (self.class_models
                && self.word_model
                && self.byte_successor
                && self.pair_successor
                && keys.len() == 17
                && keys.iter().enumerate().all(|(i, &v)| {
                    if i < 8 { (FOLDED..FOLDED + 9 * 512).contains(&v) } else { usize::from(v >> 9) < GROUPS.len() }
                }))
    }

    fn history_columns(&self) -> [Column; 3] {
        match self.context_selectors.as_slice() {
            [pair, class, _, bracket, ..] => [*pair, *class, *bracket].map(Column::context),
            _ => [PAIR_HISTORY, CLASS_HISTORY, BRACKET_HISTORY],
        }
    }

    // One ordered list drives the Rust predictor and the JS selector string.
    // The mixer reads columns 0, 1 and 3 even when the search changes them.
    pub(crate) fn predictors(&self) -> impl Iterator<Item = Column> + '_ {
        use Property::*;
        let class = self.class_models;
        let words = class && self.word_model;
        let byte = self.byte_successor;
        let pair = self.pair_successor;
        [
            (class, PAIR_HISTORY),
            (class, CLASS_HISTORY),
            (class, Column::classes(&[], 255)),
            (class, BRACKET_HISTORY),
            (class, Column::classes(&[Open], 3)),
            (class, Column::classes(&[Open], 0)),
            (class, Column::classes(&[Closed, Open], 1)),
            (words, Column::classes(&[Punctuation, Open], 0)),
            (words, Column::new(&[Punctuation, Word], 1)),
            (words, Column::new(&[Kind, Word], 1)),
            (words, Column::new(&[Closed, Word], 1)),
            (byte, Column::new(&[Byte], 1)),
            (byte && self.word_model, Column::new(&[Byte, Word], 0)),
            (pair, Column::new(&[Pair], 0)),
            (pair, Column::new(&[Pair], 6)),
            (pair, Column::new(&[Triple], 1)),
            (pair && class, Column::new(&[Open, Triple], 0)),
        ]
        .into_iter()
        .filter_map(|(enabled, column)| enabled.then_some(column))
        .filter(|_| self.context_selectors.is_empty())
        .chain(self.context_selectors.iter().copied().map(Column::context))
        .chain(self.sparse_selectors.iter().map(|&mask| Column::new(&[], mask)))
        .chain(self.word_model.then_some(Column::new(&[Word], 0)))
    }

    // Reuse requires the same prepared input and the same updates to each
    // requested column. Dropping columns can change the resolved context width.
    pub(crate) fn same_prediction_rules(&self, base: &Self) -> bool {
        self.context_bits == base.context_bits
            && self.dynamic_models == base.dynamic_models
            && self.dictionary_order == base.dictionary_order
            && self.model_max_count == base.model_max_count
            && self.model_recip_base_count == base.model_recip_base_count
            && self.num_abbreviations == base.num_abbreviations
            && self.surprise == base.surprise
    }

    #[cfg(any(test, not(target_arch = "wasm32")))]
    pub(crate) fn can_reuse(&self, base: &Self) -> bool {
        let available: Vec<_> = base.predictors().collect();
        self.same_prediction_rules(base)
            && self.history_columns() == base.history_columns()
            && self.predictors().all(|col| available.contains(&col))
    }

    fn update_table(&self, base: f64) -> Vec<[u16; 2]> {
        debug_assert!(self.model_max_count <= 63);
        let states = (u32::from(self.model_max_count) + 1) * SCALE;
        // Cover the entire u16 index range so the inner loop does not
        // need a bounds check on each bit. Only reachable counts matter.
        let mut table = vec![[0; 2]; 65536];
        for (slot, state) in table.iter_mut().zip(0..states) {
            *slot = [0, 1].map(|bit| self.update(state, bit, base) as u16);
        }
        table
    }

    fn update(&self, state: u32, bit: u32, base: f64) -> u32 {
        let half = (SCALE / 2) as i32;
        let p = state & (SCALE - 1);
        let count = (state / SCALE) as u16;
        let delta = (bit * SCALE) as i32 - p as i32;
        // A large prediction error lowers the effective sample count,
        // so a confident mistake adapts faster than a near tie.
        let mut count = (count + 1).min(self.model_max_count);
        if self.surprise {
            let error = delta.unsigned_abs().pow(2).max(1);
            count = u32::from(count).min(1 + SURPRISE_LIMIT * 10_000 / error) as u16;
        }
        // The signed conversion rounds towards one half, just as in the decoder.
        let next = f64::from(p as i32 - half) + f64::from(delta) / (f64::from(count) + base);
        u32::from(count) * SCALE + (half + next as i32) as u32
    }

    fn predict<'a, T: Copy + Into<u32>>(
        &self,
        contexts: &Contexts<'_>,
        columns: impl Iterator<Item = (Column, &'a mut [u16])>,
        table: &mut Table<T>,
        initial: T,
        update: impl Fn(u32, u32) -> T,
    ) {
        let mask = (1usize << self.context_bits) - 1;
        let Table { cells, pages, tag } = table;
        let mut hashes = vec![0; contexts.data.len()];
        for (column, out) in columns {
            contexts.fill_hashes(column, &mut hashes);
            cells.clear();
            *tag += 1;
            let owner = u32::from(*tag);
            // Write each model contiguously instead of striding across the whole matrix.
            let (output, _) = out.as_chunks_mut::<7>();
            let positions = contexts.data.iter().zip(&hashes).zip(output);
            let observe = |slot: &mut T, bit: u8| {
                let state = (*slot).into();
                *slot = update(state, u32::from(bit));
                (state & (SCALE - 1)) as u16
            };
            if pages.is_empty() {
                cells.resize(mask + 1, initial);
                for ((&byte, &h), out) in positions {
                    let symbol = 128 + usize::from(byte);
                    for k in (0..7).rev() {
                        let prefix = symbol >> (k + 1);
                        let address = (h as usize).wrapping_add(prefix) & mask;
                        out[6 - k] = observe(&mut cells[address], byte >> k & 1);
                    }
                }
                continue;
            }
            for ((&byte, &h), out) in positions {
                let symbol = 128 + u32::from(byte);
                // Allocate pages for just the first and last actual prefix.
                let [lo, hi] = [h.wrapping_add(1), h.wrapping_add(symbol >> 1)].map(|key| {
                    let address = key as usize & mask;
                    let page = &mut pages[address / PAGE];
                    if *page >> 24 != owner {
                        *page = (owner << 24) | (cells.len() / PAGE) as u32;
                        cells.extend_from_slice(&[initial; PAGE]);
                    }
                    (*page as usize & 0xffffff) * PAGE
                });
                // Both bases include the low bits of the hash. A prefix
                // reaching the next page needs that page’s base minus PAGE.
                let offset = h as usize % PAGE;
                let lo = lo + offset;
                let hi = (hi + offset).wrapping_sub(PAGE);
                for k in (0..7).rev() {
                    let prefix = (symbol >> (k + 1)) as usize;
                    let start = if prefix < PAGE - offset { lo } else { hi };
                    out[6 - k] = observe(&mut cells[start.wrapping_add(prefix)], byte >> k & 1);
                }
            }
        }
    }
}

// Allocate the large mixer tables before prediction finishes on a rebuild.
// A fresh search creates many mixers and can leave untouched pages lazy.
pub(crate) struct MixerTables {
    pairs: Vec<f64>,
    transitions: Vec<f64>,
    contextual: Vec<f64>,
    stack_weights: Vec<f64>,
}

impl MixerTables {
    pub(crate) fn prepare(params: &CompressionParams) -> Result<Self, String> {
        debug_assert!(params.folded_transitions());
        let m = params.columns();
        Ok(Self {
            pairs: zeros(16384 * m)?,
            transitions: zeros(32768 * m)?,
            contextual: zeros(8192 * m)?,
            stack_weights: zeros(4096 * m)?,
        })
    }
}

impl Features<'_> {
    fn column(&self, column: Column) -> &[u16] {
        let pos = self.columns.iter().position(|&x| x == column).unwrap();
        let n = self.contexts.data.len() * 7;
        &self.values[pos * n..][..n]
    }

    pub fn mix(&self, params: &CompressionParams) -> Vec<i32> {
        // A three-key plan uses 100 bytes of row indices per input byte.
        // Limit each concurrent mix to 6,400 KiB of indices on long scripts.
        #[cfg(target_arch = "x86_64")]
        if params.folded_transitions()
            && params.pair_recip_learning_rate == params.recip_learning_rate
            && self.contexts.data.len() <= 65_536
        {
            return self.mix_fast(params);
        }
        self.mix_prepared(params, None)
    }

    pub(crate) fn mix_prepared(&self, params: &CompressionParams, tables: Option<MixerTables>) -> Vec<i32> {
        // Fixed widths let LLVM unroll the ordered sum.
        // Most large scripts use class history, transitions and a single
        // learning rate. Specialize that combination to elide the two
        // unused pair rows from both passes through the mixer.
        let compact = params.folded_transitions() && params.pair_recip_learning_rate == params.recip_learning_rate;
        match (params.columns(), compact, params.transition_selectors.len()) {
            (30, true, 2) => self.mix_width::<30, true, 2>(params, tables),
            (30, true, 3) => self.mix_width::<30, true, 3>(params, tables),
            (_, _, 2) => self.mix_width::<0, false, 2>(params, tables),
            (_, _, 3) => self.mix_width::<0, false, 3>(params, tables),
            (29, true, _) => self.mix_width::<29, true, 1>(params, tables),
            (30, true, _) => self.mix_width::<30, true, 1>(params, tables),
            (27, _, _) => self.mix_width::<27, false, 1>(params, tables),
            (28, _, _) => self.mix_width::<28, false, 1>(params, tables),
            (29, _, _) => self.mix_width::<29, false, 1>(params, tables),
            (30, _, _) => self.mix_width::<30, false, 1>(params, tables),
            _ => self.mix_width::<0, false, 1>(params, tables),
        }
    }

    fn mix_width<const WIDTH: usize, const COMPACT: bool, const ROWS: usize>(
        &self,
        params: &CompressionParams,
        tables: Option<MixerTables>,
    ) -> Vec<i32> {
        // Changing mixer slots does not invalidate any predictor. Regenerate
        // just the three row keys when borrowing a different layout's matrix.
        let other;
        let history_rows = if params.history_columns() == self.history_columns {
            &self.history_rows
        } else {
            other = self.contexts.mixer_rows(params);
            &other
        };
        let transition_model = COMPACT || params.transition_model;
        let lag3_pairs = !COMPACT && params.lag3_pairs;
        let half_log_odds = &*ODDS;
        let m = if WIDTH == 0 { params.columns() } else { WIDTH };
        let mut chars = vec![0.; 128 * m];
        let pair_cells = if lag3_pairs { 128 * 128 * m } else { m };
        // Give each pair involving the third byte back its own mixer weights.
        let mut skip_pairs = vec![0.; pair_cells];
        let mut old_pairs = vec![0.; pair_cells];
        let mut prefixes = vec![0.; 128 * m];
        let class_rows = COMPACT || params.history == 3 && params.class_models;
        let folded = class_rows && !lag3_pairs;
        let transition_rows = if folded { 32768 } else { 16384 };
        let rows = if class_rows {
            8192
        } else if params.history > 0 {
            128
        } else {
            1
        };
        let MixerTables { mut pairs, mut transitions, mut contextual, mut stack_weights } =
            tables.unwrap_or_else(|| MixerTables {
                pairs: vec![0.; 16384 * m],
                transitions: vec![0.; if transition_model { transition_rows * m } else { m }],
                contextual: vec![0.; rows * m],
                stack_weights: vec![0.; if class_rows { 4096 * m } else { m }],
            });
        let input = self.contexts.data;
        let mut output = Vec::with_capacity(input.len() * 7);

        let theta = 2i32 << params.precision;
        let lr = params.recip_learning_rate as f64;
        let ratio = if COMPACT { 1. } else { lr / params.pair_recip_learning_rate as f64 };
        let bias = if params.mixer_bias { 0.14 } else { 0. };
        let (mut prev, mut older) = (0, 0);
        let columns: Vec<_> = params.predictors().map(|c| self.column(c)).collect();
        assert_eq!(columns.len(), m);
        let mut odds = vec![0.; m];
        let mut combined = vec![0.; m];
        // These keys affect the mix, never the predictions. Derive them here
        // so every transition trial can use the same matrix of columns.
        let mut hashes = Vec::new();
        if ROWS > 1 || params.transition_selectors.first().is_some_and(|&x| x != 0) {
            let contexts = &self.contexts;
            hashes.resize(input.len(), [0u16; ROWS]);
            for (i, &slot) in params.transition_selectors.iter().enumerate() {
                let col = params.predictors().nth(slot as usize).unwrap();
                for (row, h) in hashes.iter_mut().zip(contexts.hashes(col)) {
                    row[i] = h as u16;
                }
            }
        }

        for (position, &byte) in input.iter().enumerate() {
            let lag = |n: usize| if position >= n { input[position - n] as usize } else { 0 };
            let (extra, stack_index, pair) = if class_rows {
                let [pair, class, bracket] = history_rows[position].map(usize::from);
                (class * m, bracket * m, pair)
            } else if params.history == 0 {
                (0, 0, 0)
            } else {
                (lag(params.history as usize) * m, 0, 0)
            };
            let global = &mut contextual[extra..][..m];
            let stack = &mut stack_weights[stack_index..][..m];
            let third = lag(3);
            let pair_start = |byte: usize| if lag3_pairs { (byte * 128 + third) * m } else { 0 };
            let skip = &mut skip_pairs[pair_start(prev)..][..m];
            let old = &mut old_pairs[pair_start(older)..][..m];
            let char_row = &mut chars[prev * m..][..m];
            let pair_row = &mut pairs[(prev * 128 + older) * m..][..m];

            // All seven bits use these same rows. Recompute their sum while
            // updating the weights, leaving only the prefix-dependent terms
            // in the ordered reduction. Keep the decoder's addition order.
            for i in 0..m {
                combined[i] = global[i] + stack[i] + bias + char_row[i] + pair_row[i];
            }
            // Folded transitions combine two character classes with the bits
            // decoded so far. With lag-three pairs, keep the upper half
            // of each 256-row group free for the extra pair weights.
            let base = if folded { pair } else { prev * 128 };
            let keys = if hashes.is_empty() { [base; ROWS] } else { hashes[position].map(usize::from) };
            // Validate the seven predictions for each fixed-width column once per byte.
            let predictions: [&[u16; 7]; WIDTH] =
                std::array::from_fn(|i| columns[i][position * 7..].first_chunk().unwrap());
            let mut prefix = 1;
            for k in (0..7).rev() {
                let bit = (byte >> k) & 1;
                let prefix_row = &mut prefixes[prefix * m..][..m];
                let rows = keys.map(|key| if transition_model { ((key + prefix) & 32767) * m } else { 0 });
                let start = rows[ROWS - 1];
                let weights = rows.map(|row| &transitions[row..][..m]);
                let transition = weights[ROWS - 1];

                // Gather the odds once for both the ordered sum and the weight updates.
                let index = position * 7 + (6 - k);
                let mut logit = 0.;
                let mut last = 0.;
                // Match the decoder's addition order exactly, including rounding.
                for (i, slot) in odds.iter_mut().enumerate() {
                    let p = if WIDTH == 0 { columns[i][index] } else { predictions[i][6 - k] };
                    let x = half_log_odds[p as usize & (SCALE as usize - 1)];
                    *slot = x;
                    let mut weight = combined[i] + prefix_row[i];
                    for &row in &weights[..ROWS - 1] {
                        weight += row[i];
                    }
                    last = (weight + if COMPACT { transition[i] } else { transition[i] + skip[i] + old[i] }) * x;
                    logit -= last;
                }

                // Increase the final word contribution, preserving the
                // decoder's floating-point rounding order.
                if params.word_model {
                    logit -= last * 3.;
                }
                let prob = (((theta - 1) as f64 / (1. + rounded(logit).exp())) as i32) | 1;
                output.push(if bit == 1 { prob } else { prob - theta });

                // Scaling by the power of two is exact and leaves only one division per bit.
                let error = (i32::from(bit) * theta - prob) as f64 / (f64::from(theta) * lr);
                // Update one whole row at a time so the compiler can vectorize
                // across columns. Keys can alias, so keep the decoder’s row order.
                for &row in &rows[..ROWS - 1] {
                    for (weight, &x) in transitions[row..][..m].iter_mut().zip(&odds) {
                        *weight += error * x;
                    }
                }
                let transition = &mut transitions[start..start + m];
                for (i, &x) in odds.iter().enumerate() {
                    let delta = error * x;
                    global[i] += delta;
                    if class_rows {
                        stack[i] += delta;
                    }
                    // The previous byte recurs more frequently than its pairs.
                    char_row[i] += delta / 2.;
                    pair_row[i] += delta * ratio;
                    combined[i] = global[i] + stack[i] + bias + char_row[i] + pair_row[i];
                    prefix_row[i] += delta;
                    if transition_model {
                        transition[i] += if folded { delta * 2. } else { delta };
                    }
                    if lag3_pairs {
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
    let mut input = b"let a='abc';a+=a;".repeat(48);
    // Vary the final prefix over its entire range, including 64 and 127.
    input.extend(0..=127);
    // Use a dense reference table and compute its updates directly.
    let (contexts, _) = Contexts::new(&input, &CompressionParams::initial_search(32));
    let mut predictor = Predictor::default();

    for (model_max_count, runs) in [(63, 23), (32767, 1)] {
        let params = CompressionParams { context_bits: 18, model_max_count, ..CompressionParams::initial_search(32) };
        let mut columns: Vec<_> = params.predictors().collect();
        columns.dedup();
        let mut expected = vec![0; input.len() * 7 * columns.len()];
        let mut table = Table::default();
        table.prepare(1 << 18, 0, columns.len()).unwrap();
        let base = 1. / f64::from(params.model_recip_base_count);
        params.predict(
            &contexts,
            columns.iter().copied().zip(expected.chunks_exact_mut(input.len() * 7)),
            &mut table,
            SCALE / 2,
            |state, bit| params.update(state, bit, base),
        );

        for _ in 0..runs {
            let actual = predictor.features(&params, &input, 1).unwrap();
            assert_eq!(actual.values, expected);
        }
    }
    assert!(!predictor.compact.pages.is_empty() && !predictor.wide.pages.is_empty());
}

#[test]
fn shared_columns_match_independent_predictions() {
    let data = b"let a='abc';a+=a;".repeat(256);
    let mut predictor = Predictor::default();
    let mut base = CompressionParams { context_bits: 20, ..CompressionParams::initial_search(32) };
    base.sparse_selectors.push(513); // 31 columns do not divide evenly between workers.
    let shared = predictor.features(&base, &data, 1).unwrap();
    // The decoder reuses these exact selector slots for mixer rows.
    assert!(shared.columns[0] == PAIR_HISTORY);
    assert!(shared.columns[1] == CLASS_HISTORY);
    assert!(shared.columns[3] == BRACKET_HISTORY);
    let mut custom = base.clone();
    custom.init_contexts();
    assert!(custom.valid_contexts());
    assert!(custom.predictors().eq(base.predictors()));
    assert!(custom.can_reuse(&base));
    custom.dictionary_order = vec![1, 0];
    assert!(!custom.can_reuse(&base));
    custom.dictionary_order.clear();
    custom.context_selectors.swap(2, 4);
    assert!(custom.can_reuse(&base));
    assert_eq!(shared.mix(&custom), predictor.features(&custom, &data, 1).unwrap().mix(&custom));
    // Swapping a mixer row changes the history keys, even though every
    // predictor in the new layout is present in the original table.
    custom.context_selectors.swap(0, 2);
    assert!(!custom.can_reuse(&base));
    assert!(custom.same_prediction_rules(&base));
    assert_eq!(shared.mix(&custom), predictor.features(&custom, &data, 1).unwrap().mix(&custom));
    custom.context_selectors.swap(0, 2);
    custom.context_selectors.swap(1, 3);
    assert!(!custom.can_reuse(&base));
    custom.context_selectors.swap(7, 8);
    assert!(!custom.valid_contexts());
    for threads in [2, 4, 8, 16, 32] {
        let parallel = predictor.features(&base, &data, threads).unwrap();
        assert_eq!(shared.values, parallel.values);
    }
    // The two common widths must match the general mixer bit for bit.
    let mut compact = CompressionParams { lag3_pairs: false, ..base.clone() };
    for n in [12, 11] {
        compact.sparse_selectors.truncate(n);
        let expected = shared.mix_width::<0, false, 1>(&compact, None);
        assert_eq!(shared.mix(&compact), expected);
        let tables = MixerTables::prepare(&compact).unwrap();
        assert_eq!(shared.mix_prepared(&compact, Some(tables)), expected);
    }

    // Different slots may map to the same row. Swapping the two
    // half-rate updates with the final full-rate one changes rounding.
    compact.sparse_selectors = base.sparse_selectors[..12].to_vec();
    compact.transition_selectors = vec![0, 0, 0];
    assert_eq!(shared.mix(&compact), shared.mix_width::<0, false, 3>(&compact, None));
    compact.transition_selectors.pop();
    assert_eq!(shared.mix(&compact), shared.mix_width::<0, false, 2>(&compact, None));
    compact.sparse_selectors.pop();
    compact.transition_selectors = vec![1, 3, 0];
    // At equal context width, fast decoding changes only the JS layout.
    compact.fast_decode = true;
    assert!(compact.can_reuse(&base));
    assert_eq!(shared.mix(&compact), predictor.features(&compact, &data, 1).unwrap().mix(&compact));

    let subset = CompressionParams {
        byte_successor: false,
        class_models: false,
        history: 0,
        precision: 15,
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
