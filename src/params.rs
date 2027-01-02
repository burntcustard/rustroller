//! Decoder and predictor parameters. A search resolves the context width
//! separately for each proposal, after choosing its number of models.

/// Default target for the whole prediction array, in binary MiB.
pub const DEFAULT_MEMORY_MIB: u32 = 512;
/// Smallest public decoder memory target, in MiB.
pub const MIN_MEMORY_MIB: u32 = 32;
/// Largest public decoder memory target, in MiB.
pub const MAX_MEMORY_MIB: u32 = 2048;
/// Hard ceiling for the prediction array in bytes. Chrome rejected
/// 2,147,000,000 bytes but accepted 2,080,374,784 (= 2^31 - 2^26).
/// The 2,048 MiB target is capped at this ceiling, never at 2 GiB.
pub(crate) const MAX_ARRAY_BYTES: u64 = 2_080_374_784;

// A leading marker and three seven-bit bytes fit in one column at this width.
pub(crate) const SUCCESSOR_BITS: u8 = 22;

/// Compression parameters chosen by the search or loaded from `rustroller.json`.
///
/// The predictor and decoder also need the current build's `max_memory_mib`,
/// `fast_decode` and the context width derived from the options and input.
/// Keeping them here lets both use the same values. `#[serde(skip)]` excludes
/// these fields when reading and writing `rustroller.json`.
// Keep fields and defaults alphabetical. The CLI writes rustroller.json in declaration order.
#[derive(Clone, Debug, Hash, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct CompressionParams {
    pub ans_offset: u32,
    pub byte_successor: bool,
    pub class_models: bool,
    #[serde(skip)]
    pub context_bits: u8,
    /// Alternative predictors for the first 17 columns of the full model.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub context_selectors: Vec<u16>,
    /// Marker order. Ranks 0–127 are words, 128–131 punctuation pairs and
    /// 132–255 words or pairs extended by their most frequent following byte.
    /// An empty list uses the normal word ranking.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dictionary_order: Vec<u8>,
    pub dynamic_models: u8,
    #[serde(skip)]
    pub fast_decode: bool,
    pub history: u8,
    pub lag3_pairs: bool,
    #[serde(skip)]
    pub max_memory_mib: u32,
    pub mixer_bias: bool,
    pub model_max_count: u16,
    pub model_recip_base_count: u32,
    pub num_abbreviations: usize,
    pub pair_recip_learning_rate: u32,
    pub pair_successor: bool,
    /// Precision of the mixed probability used by rANS.
    pub precision: u8,
    pub recip_learning_rate: u32,
    pub sparse_selectors: Vec<u32>,
    /// Give new observations more weight after large prediction errors.
    pub surprise: bool,
    pub transition_model: bool,
    /// Predictor slots for a tuned transition mixer. The last learns at double rate.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub transition_selectors: Vec<u8>,
    pub word_model: bool,
}

impl Default for CompressionParams {
    fn default() -> Self {
        Self {
            ans_offset: 917_503,
            byte_successor: false,
            class_models: false,
            context_bits: 0,
            context_selectors: vec![],
            dictionary_order: vec![],
            dynamic_models: 1,
            fast_decode: false,
            history: 0,
            lag3_pairs: false,
            max_memory_mib: DEFAULT_MEMORY_MIB,
            mixer_bias: false,
            model_max_count: 5,
            model_recip_base_count: 20,
            num_abbreviations: 64,
            pair_recip_learning_rate: 125,
            pair_successor: false,
            precision: 16,
            recip_learning_rate: 125,
            sparse_selectors: vec![0, 1, 2, 3, 6, 7, 13, 21, 25, 42, 50, 57],
            surprise: false,
            transition_model: false,
            transition_selectors: vec![],
            word_model: false,
        }
    }
}

/// The decoder rounds up to two significant decimal digits to save code bytes.
/// Return the mantissa, exponent and length, saturating the length on overflow.
pub fn rounded_contexts(n: u64) -> (u64, u32, u64) {
    if n == 0 {
        return (0, 0, 0);
    }

    let exp = n.ilog10().saturating_sub(1);
    let (mant, _, len) = round_up(n, exp);
    if mant % 10 == 0 { (mant / 10, exp + 1, len) } else { (mant, exp, len) }
}

fn round_up(n: u64, exp: u32) -> (u64, u32, u64) {
    let step = 10u64.pow(exp);
    let mant = n.div_ceil(step);
    (mant, exp, mant.saturating_mul(step))
}

impl CompressionParams {
    /// A blank rustroller.json or an empty object requests a fresh search.
    pub fn from_json(text: &str) -> Result<Option<Self>, String> {
        if text.trim().is_empty() {
            return Ok(None);
        }
        let value: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let obj = value.as_object().ok_or("expected a JSON object containing compression parameters")?;
        if obj.is_empty() {
            return Ok(None);
        }

        serde_json::from_value(value).map(Some).map_err(|e| e.to_string())
    }

    pub fn initial_search(max_memory_mib: u32) -> Self {
        Self {
            byte_successor: true,
            class_models: true,
            history: 3,
            lag3_pairs: true,
            max_memory_mib,
            mixer_bias: true,
            pair_successor: true,
            surprise: true,
            transition_model: true,
            word_model: true,
            ..Self::default()
        }
    }

    pub(crate) fn columns(&self) -> usize {
        self.predictors().count()
    }

    pub(crate) fn folded_transitions(&self) -> bool {
        self.history == 3 && self.class_models && self.transition_model && !self.lag3_pairs
    }

    // The default layout combines a 10-bit prediction with a six-bit count.
    // Larger custom counts still fit with the prediction in an Int32Array.
    pub(crate) fn context_bytes_per_entry(&self) -> u64 {
        if self.model_max_count <= 63 { 2 } else { 4 }
    }

    /// Validate a public memory target in binary MiB.
    pub fn validate_memory_mib(mib: u32) -> Result<(), String> {
        if !(MIN_MEMORY_MIB..=MAX_MEMORY_MIB).contains(&mib) {
            return Err(format!("expected decoder memory between {MIN_MEMORY_MIB} and {MAX_MEMORY_MIB} MiB"));
        }
        Ok(())
    }

    // One percent of rounding headroom keeps the shorter 27e7 spelling
    // at the 512 MiB default. Never truncate a layout to fit an allocation.
    pub(crate) fn allocation(&self, n: u64) -> (u64, u32, u64) {
        let entry = self.context_bytes_per_entry();
        let target = (u64::from(self.max_memory_mib) << 20) / entry;
        let rounded = rounded_contexts(n);
        if rounded.2 <= (target + target / 100).min(MAX_ARRAY_BYTES / entry) {
            return rounded;
        }
        let tighter = round_up(n, rounded.1.saturating_sub(1));
        if tighter.2 <= target.min(MAX_ARRAY_BYTES / entry) { tighter } else { (n, 0, n) }
    }

    /// Allocated prediction array in bytes, including successors and padding.
    pub fn table_bytes(&self) -> u64 {
        let Ok(bits) = self.context_width() else { return u64::MAX };
        self.bytes_at_width(self.columns(), bits)
    }

    fn bytes_at_width(&self, columns: usize, bits: u8) -> u64 {
        crate::render::layout_for_width(self, columns, bits).allocation.2 * self.context_bytes_per_entry()
    }

    /// Rounded size of the prediction cells in bytes, excluding successor storage
    /// and layout padding. Invalid or unrepresentable layouts return `u64::MAX`.
    pub fn context_bytes(&self) -> u64 {
        let Ok(bits) = self.context_width() else { return u64::MAX };
        let cells = (self.columns() as u64) << bits;
        self.allocation(cells).2 * self.context_bytes_per_entry()
    }

    fn context_width(&self) -> Result<u8, String> {
        if !(1..=64).contains(&self.sparse_selectors.len()) || self.sparse_selectors.iter().any(|&s| s >= 1 << 31) {
            return Err("expected 1-64 selectors below 2^31".into());
        }
        if !self.valid_contexts() || self.dictionary_order.len() > 128 {
            return Err("invalid context selectors or dictionary order".into());
        }
        Self::validate_memory_mib(self.max_memory_mib)?;
        let columns = self.columns();
        let target = u64::from(self.max_memory_mib) << 20;
        // Each extra bit doubles the prediction cells. Start one width
        // above the target and compare actual padded layouts down to the
        // first one below it. Prefer the smaller allocation on a tie.
        let upper = (target / self.context_bytes_per_entry() / columns as u64).ilog2() as u8 + 1;
        let mut best = None;
        for bits in (1..=upper.min(26)).rev() {
            let bytes = self.bytes_at_width(columns, bits);
            if bytes > MAX_ARRAY_BYTES {
                continue;
            }
            let distance = bytes.abs_diff(target);
            if best.is_none_or(|(old, _)| distance <= old) {
                best = Some((distance, bits));
            }
            if bytes <= target {
                break;
            }
        }
        let (_, bits) = best.ok_or("no usable decoder layout")?;
        match self.context_bits {
            0 => Ok(bits),
            width if width <= bits => Ok(width),
            _ => Err("chosen context width exceeds the memory target".into()),
        }
    }

    pub fn resolve(&mut self) -> Result<(), String> {
        self.context_bits = self.context_width()?;
        self.validate_mixer()
    }

    pub(crate) fn small_table(&self, cells: u64) -> bool {
        cells * self.context_bytes_per_entry() <= 512 << 20
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        if self.context_bits == 0 {
            return Err("unresolved context width".into());
        }
        self.context_width()?;
        self.validate_mixer()
    }

    fn validate_mixer(&self) -> Result<(), String> {
        if !self.transition_selectors.is_empty()
            && (!self.folded_transitions()
                || self.transition_selectors.len() > 3
                || self.transition_selectors.iter().any(|&i| i as usize >= self.columns()))
        {
            return Err("invalid transition selectors".into());
        }
        if !(1..=21).contains(&self.precision)
            || !(1..=32767).contains(&self.model_max_count)
            || !(1..=1000).contains(&self.model_recip_base_count)
            || self.recip_learning_rate == 0
            || self.pair_recip_learning_rate == 0
            || self.dynamic_models > 1
            || self.ans_offset >= 1 << 22
            || self.history > 31
        {
            return Err("invalid mixer or context parameters".into());
        }
        Ok(())
    }
}
