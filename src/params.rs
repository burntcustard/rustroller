//! Decoder and predictor parameters. A search resolves the context width
//! separately for each proposal, after choosing its number of models.

// Contiguous histories of character classes, in decoder order.
pub(crate) const CLASS_MASKS: [u32; 5] = [1, 3, 7, 31, 255];

/// Default upper bound for the two context arrays emitted in the decoder.
pub const DEFAULT_MEMORY_MB: u32 = 1024;

/// Compression parameters chosen by the search or loaded from `rustroller.json`.
///
/// The predictor and decoder also need the current build's `max_memory_mb` and
/// the `context_bits` derived from that budget and the model count. Keeping them
/// here lets both use the same values. `#[serde(skip)]` excludes these fields
/// when reading and writing `rustroller.json`.
// Keep fields and defaults alphabetical. The CLI writes rustroller.json in declaration order.
#[derive(Clone, Debug, Hash, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct CompressionParams {
    pub ans_offset: u32,
    pub byte_successor: bool,
    pub class_models: bool,
    #[serde(skip)]
    pub context_bits: u8,
    pub dynamic_models: u8,
    pub history: u8,
    pub lag3_pairs: bool,
    #[serde(skip)]
    pub max_memory_mb: u32,
    pub miss_cap: u16,
    pub mixer_bias: bool,
    pub model_max_count: u16,
    pub model_recip_base_count: u32,
    pub num_abbreviations: usize,
    pub pair_recip_learning_rate: u32,
    pub pair_successor: bool,
    pub precision: u8,
    pub recip_learning_rate: u32,
    pub sparse_selectors: Vec<u32>,
    pub surprise: bool,
    pub transition_model: bool,
    pub word_model: bool,
}

impl Default for CompressionParams {
    fn default() -> Self {
        Self {
            ans_offset: 917_503,
            byte_successor: false,
            class_models: false,
            context_bits: 0,
            dynamic_models: 1,
            history: 0,
            lag3_pairs: false,
            max_memory_mb: DEFAULT_MEMORY_MB,
            miss_cap: 0,
            mixer_bias: false,
            model_max_count: 5,
            model_recip_base_count: 20,
            num_abbreviations: 64,
            pair_recip_learning_rate: 500,
            pair_successor: false,
            precision: 16,
            recip_learning_rate: 500,
            sparse_selectors: vec![0, 1, 2, 3, 6, 7, 13, 21, 25, 42, 50, 57],
            surprise: false,
            transition_model: false,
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

    let (mut tens, mut exp) = (1, 0);
    while n / 100 >= tens {
        tens *= 10;
        exp += 1
    }

    let mut mant = n.div_ceil(tens);
    if mant % 10 == 0 {
        mant /= 10;
        tens *= 10;
        exp += 1
    }
    (mant, exp, mant.saturating_mul(tens))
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
            history: 2,
            lag3_pairs: true,
            max_memory_mb,
            miss_cap: 2,
            mixer_bias: true,
            pair_successor: true,
            transition_model: true,
            word_model: true,
            ..Self::default()
        }
    }

    pub(crate) fn columns(&self) -> usize {
        self.sparse_selectors.len()
            + CLASS_MASKS.len() * usize::from(self.class_models)
            + usize::from(self.byte_successor)
            + usize::from(self.pair_successor)
            + usize::from(self.word_model)
    }

    /// Size of the decoder's context arrays. Unrepresentable sizes saturate at `u64::MAX`.
    pub fn context_bytes(&self) -> u64 {
        let width = 1u64.checked_shl(self.context_bits.into()).unwrap_or(u64::MAX);
        let n = (self.columns() as u64).saturating_mul(width);
        let prediction = match self.precision {
            0..=8 => 1,
            9..=16 => 2,
            _ => 4,
        };
        let count = if self.model_max_count < 128 { 1 } else { 2 };
        rounded_contexts(n).2.saturating_mul(prediction + count)
    }

    fn context_limit(&self) -> Result<u8, String> {
        if !(1..=64).contains(&self.sparse_selectors.len()) || self.sparse_selectors.iter().any(|&s| s >= 1 << 31) {
            return Err("expected 1-64 selectors below 2^31".into());
        }
        if self.max_memory_mb == 0 {
            return Err("expected positive decoder memory".into());
        }
        Ok(26.min(((1usize << 30) / self.columns()).ilog2() as u8))
    }

    pub fn resolve(&mut self) -> Result<(), String> {
        if self.context_bits == 0 {
            self.context_bits = self.context_limit()?;
            while self.context_bits > 0 && self.context_bytes() > u64::from(self.max_memory_mb) * 1_000_000 {
                self.context_bits -= 1;
            }
        }
        self.validate()
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        if !(1..=self.context_limit()?).contains(&self.context_bits) {
            return Err("invalid context width".into());
        }
        if self.context_bytes() > u64::from(self.max_memory_mb) * 1_000_000 {
            return Err("chosen context width exceeds the memory limit".into());
        }

        if !(1..=21).contains(&self.precision)
            || !(1..=32767).contains(&self.model_max_count)
            || !(1..=1000).contains(&self.model_recip_base_count)
            || self.miss_cap > self.model_max_count
            || self.recip_learning_rate == 0
            || self.pair_recip_learning_rate == 0
            || self.dynamic_models > 1
            || self.ans_offset >= 1 << 22
            || self.history > 31
            || self.surprise && self.miss_cap == 0
        {
            return Err("invalid mixer or context parameters".into());
        }
        Ok(())
    }
}
