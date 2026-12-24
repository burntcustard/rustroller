//! Decoder and predictor parameters. A search resolves the context width
//! separately for each proposal, after choosing its number of models.

pub const DEFAULT_SSE_OFFSET: u32 = 917_503;

/// Default upper bound for the two context arrays emitted in the decoder.
pub const DEFAULT_MEMORY_MB: u32 = 1024;

#[derive(Clone, Debug, Hash, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Settings {
    pub sparse_selectors: Vec<u32>,
    // Accept a custom width, but don't pin future builds to a derived width.
    #[serde(skip_serializing)]
    pub context_bits: u8,
    #[serde(skip)]
    pub max_memory_mb: u32,
    pub precision: u8,
    pub model_max_count: u16,
    pub model_recip_base_count: u32,
    pub recip_learning_rate: u32,
    pub pair_recip_learning_rate: u32,
    pub num_abbreviations: usize,
    pub dynamic_models: u8,
    pub sse_logit_divisor: u8,
    pub sse_prefix_stride: u8,
    pub ans_offset: u32,
    pub surprise: bool,

    // Fixed during search. Keep these for replaying saved and custom models.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub verbatim: bool,
    pub sse: bool,
    pub miss_cap: u16,
    pub history: u8,
    /// Add two class models, two successor models and their mixer rows.
    pub extended_contexts: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            sparse_selectors: vec![0, 1, 2, 3, 6, 7, 13, 21, 25, 42, 50, 57],
            context_bits: 0,
            max_memory_mb: DEFAULT_MEMORY_MB,
            precision: 16,
            model_max_count: 5,
            model_recip_base_count: 20,
            recip_learning_rate: 500,
            pair_recip_learning_rate: 500,
            num_abbreviations: 64,
            dynamic_models: 1,
            verbatim: false,
            sse: false,
            sse_logit_divisor: 3,
            sse_prefix_stride: 6,
            ans_offset: 0,
            miss_cap: 0,
            history: 0,
            surprise: false,
            extended_contexts: false,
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

impl Settings {
    /// A blank rustroller.json or an empty object requests a fresh search.
    pub fn from_config(text: &str) -> Result<Option<Self>, String> {
        if text.trim().is_empty() {
            return Ok(None);
        }
        let mut value: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let obj = value.as_object_mut().ok_or("expected a JSON object containing compression parameters")?;

        // Older builds saved the memory budget and the width computed from it.
        if obj.remove("maxMemoryMB").is_some() {
            obj.remove("contextBits");
        }

        // Older parameter files also selected the decoder scope and layout.
        for name in ["allowFreeVars", "compactDecoder"] {
            if obj.get(name).is_some_and(serde_json::Value::is_boolean) {
                obj.remove(name);
            }
        }
        if obj.is_empty() {
            return Ok(None);
        }

        let explicit_offset = obj.contains_key("ansOffset");
        let mut settings: Self = serde_json::from_value(value).map_err(|e| e.to_string())?;
        if settings.sse && !explicit_offset {
            settings.ans_offset = DEFAULT_SSE_OFFSET;
        }
        Ok(Some(settings))
    }

    pub fn initial_search(max_memory_mb: u32) -> Self {
        Self {
            max_memory_mb,
            sse: true,
            ans_offset: DEFAULT_SSE_OFFSET,
            miss_cap: 2,
            history: 2,
            extended_contexts: true,
            ..Self::default()
        }
    }

    pub(crate) fn history_start(&self) -> usize {
        if self.extended_contexts { 4 } else { 0 }
    }

    pub(crate) fn columns(&self) -> usize {
        self.history_start() + self.sparse_selectors.len() + usize::from(self.sse)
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
            || self.sse_logit_divisor == 0
            || !(1..=8).contains(&self.sse_prefix_stride)
            || self.recip_learning_rate == 0
            || self.pair_recip_learning_rate == 0
            || self.dynamic_models > 1
            || self.ans_offset >= 1 << 22
            || self.history > 31
            || (self.history != 0 || self.extended_contexts) && !self.sse
            || self.surprise && self.miss_cap == 0
        {
            return Err("invalid mixer or context parameters".into());
        }
        Ok(())
    }
}
