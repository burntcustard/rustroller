//! Pack minified JavaScript into a self-extracting HTML page and a single-file ZIP.

#![forbid(unsafe_code)]

mod archive;
mod html;
mod model;
mod optimize;
mod pack;
pub mod params;
pub mod prepare;
mod rans;
pub mod render;
mod score;
mod selectors;

pub use html::Page;
pub use optimize::{Phase, Round};
pub use pack::{BuildOptions, BuildResult, Scores, pack_html};
pub use params::{CompressionParams, DEFAULT_MEMORY_MB};
pub use score::Pass;
