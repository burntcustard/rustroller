//! Pack minified JavaScript into a self-extracting HTML page and a single-file ZIP.

#![forbid(unsafe_code)]

mod archive;
mod html;
mod model;
mod optimize;
mod pack;
pub mod prepare;
mod rans;
pub mod render;
mod score;
mod selectors;
pub mod settings;

pub use html::Page;
pub use optimize::{Phase, Round};
pub use pack::{PackOptions, Packed, Scores, pack_html};
pub use score::Pass;
pub use settings::{DEFAULT_MEMORY_MB, DEFAULT_SSE_OFFSET, Settings};
