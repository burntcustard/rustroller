//! Decoder and predictor parameters. A search resolves the context width
//! separately for each proposal, after choosing its number of models.

/// Default budget for the decoder's prediction cells in decimal MB.
pub const DEFAULT_MEMORY_MB: u32 = 1024;

// A leading marker and three seven-bit bytes fit in one column at this width.
pub(crate) const SUCCESSOR_BITS: u8 = 22;

/// Compression parameters chosen by the search or loaded from `rustroller.json`.
///
/// The predictor and decoder also need the current build's `max_memory_mb`,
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
    pub max_memory_mb: u32,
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
            max_memory_mb: DEFAULT_MEMORY_MB,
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

    pub fn initial_search(max_memory_mb: u32) -> Self {
        Self {
            byte_successor: true,
            class_models: true,
            history: 3,
            lag3_pairs: true,
            max_memory_mb,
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

    fn context_capacity(&self) -> u64 {
        u64::from(self.max_memory_mb) * 1_000_000 / self.context_bytes_per_entry()
    }

    // Round the requested cell count only when the padding fits the
    // context budget. The decoder can include successor storage here too.
    pub(crate) fn allocation(&self, n: u64) -> (u64, u32, u64) {
        let rounded = rounded_contexts(n);
        let limit = self.context_capacity();
        if rounded.2 <= limit {
            return rounded;
        }
        let tighter = round_up(n, rounded.1.saturating_sub(1));
        if tighter.2 <= limit { tighter } else { (n, 0, n) }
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
        if self.max_memory_mb == 0 {
            return Err("expected positive decoder memory".into());
        }
        let columns = self.columns() as u64;
        // Block mapping needs room for its directory offset. A resolved
        // direct table can use the extra address bit without that offset.
        let address_bits = 26.min(((1u64 << 30) / columns).ilog2() as u8);
        let memory_bits = (self.context_capacity() / columns).ilog2() as u8;
        if self.context_bits == 0 {
            return Ok(address_bits.min(memory_bits));
        }
        if self.context_bits > address_bits && !self.compact_table() {
            return Err("invalid context width".into());
        }
        if self.context_bits > memory_bits {
            return Err("chosen context width exceeds the memory limit".into());
        }
        Ok(self.context_bits)
    }

    pub fn resolve(&mut self) -> Result<(), String> {
        self.context_bits = self.context_width()?;
        self.validate_mixer()
    }

    pub(crate) fn small_table(&self, cells: u64) -> bool {
        cells * self.context_bytes_per_entry() <= 512 << 20
    }

    // Keep the default and smaller budgets fast. Above the default,
    // 25-bit columns cost more page faults than 24 without improving
    // the six ZIPs. Use 26 when the context budget can accommodate them.
    fn compact_width(&self) -> Option<u8> {
        if !self.pair_successor || !self.surprise || self.context_bytes_per_entry() != 2 {
            return None;
        }
        let columns = self.columns() as u64;
        let per_column = self.context_capacity() / columns;
        // At 26 bits the array length (including the successor column)
        // must fit a signed JS shift. Keep this wider than the mapped
        // limit so the two layouts stay distinct when a script grows.
        if (17..=30).contains(&columns) && per_column >= 1 << 26 {
            return Some(26);
        }
        if self.max_memory_mb > DEFAULT_MEMORY_MB && per_column >= 1 << 25 && columns <= 32 {
            return Some(24);
        }
        let bits = if per_column >= 1 << (SUCCESSOR_BITS + 2) {
            SUCCESSOR_BITS + 1
        } else if per_column >= 1 << (SUCCESSOR_BITS + 1) {
            SUCCESSOR_BITS
        } else {
            return None;
        };
        // Narrow columns only when the smaller table allows direct indexing.
        self.small_table(columns << bits).then_some(bits)
    }

    pub(crate) fn compact_table(&self) -> bool {
        self.compact_width() == Some(self.context_bits)
    }

    pub(crate) fn resolve_for_input(&mut self, source_len: usize) -> Result<(), String> {
        self.resolve()?;
        let Some(bits) = self.compact_width() else { return Ok(()) };
        // Leave at least 32 slots per source byte when limiting the width.
        if source_len <= (1 << SUCCESSOR_BITS) / 32 {
            // A resolved 25-bit table is the mapped limit for the models
            // that can use 26 direct bits. Preserve narrower custom widths.
            if self.context_bits >= bits || (bits == 26 && self.context_bits == 25) {
                self.context_bits = bits;
            }
        } else if self.context_bits == bits {
            // Rust callers can pass a previous result directly to a rebuild.
            // A growing source may need the full width again.
            self.context_bits = 0;
            self.resolve()?;
        }
        Ok(())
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
