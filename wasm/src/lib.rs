//! Single-threaded WebAssembly interface. The worker owns one module instance.

use rustroller::{BuildOptions, CompressionParams, Page};
use serde::Deserialize;
use serde_json::{Value, json};
use std::cell::RefCell;

#[derive(Deserialize)]
struct Request {
    html: String,
    #[serde(rename = "memoryMiB")]
    max_memory_mib: Option<u32>,
    #[serde(default, rename = "fastDecode")]
    fast_decode: bool,
    #[serde(rename = "zipLimit")]
    zip_limit: Option<usize>,
    params: String,
}

fn run(bytes: &[u8]) -> Result<(Value, Vec<u8>), String> {
    let request: Request = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let params = CompressionParams::from_json(&request.params).map_err(|e| format!("rustroller.json: {e}"))?;
    let options = BuildOptions {
        params,
        max_memory_mib: request.max_memory_mib,
        fast_decode: request.fast_decode,
        zip_limit: request.zip_limit,
        threads: 1,
        ..Default::default()
    };
    let result = Page::parse_inline(&request.html)?.pack(&options)?;
    let metadata = json!({
        "params": result.params,
        "memoryMiB": result.params.max_memory_mib,
        "fastDecode": result.params.fast_decode,
        "zipLimit": options.zip_target()
    });
    Ok((metadata, result.zip))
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
        let (metadata, zip) = run(bytes).unwrap_or_else(|error| (json!({ "error": error }), Vec::new()));
        bytes.clear();
        serde_json::to_writer(&mut *bytes, &metadata).unwrap();
        let len = bytes.len();
        bytes.extend(zip);
        len
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn output() -> *const u8 {
    BUFFER.with_borrow(Vec::as_ptr)
}

#[unsafe(no_mangle)]
pub extern "C" fn output_len() -> usize {
    BUFFER.with_borrow(Vec::len)
}
