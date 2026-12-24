// Rustroller uses a full DEFLATE window with the original chain search limit.
pub const LL: usize = 288;
pub const D: usize = 32;
pub const WINDOW: usize = 32768;
pub const MASK: usize = WINDOW - 1;
pub const MAX_MATCH: usize = 258;
pub const MIN_MATCH: usize = 3;
pub const CACHE_LENGTH: usize = 8;
pub const MAX_CHAIN_HITS: usize = 8192;
