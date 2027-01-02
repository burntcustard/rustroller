//! Pack minified JavaScript into a self-extracting HTML page and a single-file ZIP.

#![forbid(unsafe_code)]

mod archive;
mod auto;
mod html;
mod model;
mod optimize;
mod pack;
pub mod params;
pub mod prepare;
mod rans;
#[cfg(not(target_arch = "wasm32"))]
mod refine;
pub mod render;
mod score;

pub use html::Page;
pub use optimize::{Phase, Round};
pub use pack::{BuildOptions, BuildResult, Optimization, Scores, pack_html};
pub use params::{CompressionParams, DEFAULT_MEMORY_MIB, MAX_MEMORY_MIB, MIN_MEMORY_MIB};
pub use score::Pass;
