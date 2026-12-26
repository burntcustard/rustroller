//! Single-threaded WebAssembly interface. The worker owns one module instance.

use rustroller::{BuildOptions, BuildResult, CompressionParams, Page};
use serde::Deserialize;
use serde_json::json;
use std::cell::RefCell;

#[derive(Deserialize)]
struct Request {
    html: String,
    #[serde(rename = "memoryMB")]
    max_memory_mb: Option<u32>,
    params: String,
}

fn run(bytes: &[u8]) -> Result<BuildResult, String> {
    let request: Request = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let params = CompressionParams::from_json(&request.params).map_err(|e| format!("rustroller.json: {e}"))?;
    let options = BuildOptions { params, max_memory_mb: request.max_memory_mb, threads: 1, ..Default::default() };
    Page::parse_inline(&request.html)?.pack(&options)
}

// Rust owns the allocation. The worker writes the UTF-8 request after input()
// and reads the result after pack(). Either call can grow WebAssembly memory.
thread_local! {
    static BUFFER: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

#[unsafe(no_mangle)]
pub extern "C" fn input(len: usize) -> *mut u8 {
    BUFFER.with_borrow_mut(|bytes| {
        bytes.resize(len, 0);
        bytes.as_mut_ptr()
    })
}

/// Replace the request with UTF-8 JSON followed by the raw ZIP. Return the JSON length.
#[unsafe(no_mangle)]
pub extern "C" fn pack() -> usize {
    BUFFER.with_borrow_mut(|bytes| {
        let (metadata, zip) = match run(bytes) {
            Ok(result) => (json!({ "params": result.params }), result.zip),
            Err(error) => (json!({ "error": error }), Vec::new()),
        };
        bytes.clear();
        serde_json::to_writer(&mut *bytes, &metadata).unwrap();
        let len = bytes.len();
        bytes.extend(zip);
        len
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn output() -> *const u8 {
    BUFFER.with_borrow(|bytes| bytes.as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn output_len() -> usize {
    BUFFER.with_borrow(Vec::len)
}
