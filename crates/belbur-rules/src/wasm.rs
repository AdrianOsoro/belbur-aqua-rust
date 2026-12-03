//! The rules for the agent's phone, as WebAssembly with a plain C interface: no generated glue, one small
//! loader on the JavaScript side (resources/js/belbur-rules.js in belbur-aqua).
//!
//! The page asks for `len` bytes (`alloc`), writes a JSON request there, calls a rule with it, and gets back
//! the answer's place and length packed in one u64 (place in the high 32 bits); it reads the JSON answer, then
//! gives both buffers back (`dealloc`).

use crate::consumption;
use serde::Deserialize;

#[unsafe(no_mangle)]
pub extern "C" fn alloc(len: usize) -> *mut u8 {
    let mut buffer = Vec::<u8>::with_capacity(len.max(1));
    let ptr = buffer.as_mut_ptr();
    std::mem::forget(buffer);
    ptr
}

/// # Safety
/// `ptr` and `len` must come from `alloc(len)` or from an answer, and be given back once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dealloc(ptr: *mut u8, len: usize) {
    // SAFETY: the caller hands back a buffer this module allocated with capacity `len.max(1)`.
    drop(unsafe { Vec::from_raw_parts(ptr, 0, len.max(1)) });
}

#[derive(Deserialize)]
struct ReadingRequest {
    reading: String,
    previous_reading: String,
    usual_use: Option<String>,
    months: u32,
}

/// `{"reading", "previous_reading", "usual_use", "months"}` → `{"error"?, "high_use"?, "likely_swap"?: {"reading", "message"}}`
/// (see `check_reading`).
///
/// # Safety
/// `ptr` must point at `len` bytes written into a buffer from `alloc(len)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn check_reading(ptr: *const u8, len: usize) -> u64 {
    // SAFETY: the caller wrote `len` bytes at `ptr`.
    let input = unsafe { std::slice::from_raw_parts(ptr, len) };
    let answer = match serde_json::from_slice::<ReadingRequest>(input) {
        Ok(r) => serde_json::to_vec(&consumption::check_reading(
            &r.reading,
            &r.previous_reading,
            r.usual_use.as_deref(),
            r.months,
        )),
        Err(e) => serde_json::to_vec(&serde_json::json!({ "error": format!("bad request: {e}") })),
    }
    .expect("a check always serialises");
    respond(answer)
}

/// A proposed tariff tried on past bills: `simulate::Request` → `simulate::Outcome`, or `{"error"}`.
///
/// # Safety
/// `ptr` must point at `len` bytes written into a buffer from `alloc(len)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn simulate_tariff(ptr: *const u8, len: usize) -> u64 {
    // SAFETY: the caller wrote `len` bytes at `ptr`.
    let input = unsafe { std::slice::from_raw_parts(ptr, len) };
    let answer = match serde_json::from_slice::<crate::simulate::Request>(input) {
        Ok(request) => match crate::simulate::simulate(&request) {
            Ok(outcome) => serde_json::to_vec(&outcome),
            Err(crate::simulate::Invalid(message)) => serde_json::to_vec(&serde_json::json!({ "error": message })),
        },
        Err(e) => serde_json::to_vec(&serde_json::json!({ "error": format!("bad request: {e}") })),
    }
    .expect("an outcome always serialises");
    respond(answer)
}

/// What a bill would be: `quote::Request` → `quote::Quote`, or `{"error"}` (the office's bill calculator).
///
/// # Safety
/// `ptr` must point at `len` bytes written into a buffer from `alloc(len)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn quote_bill(ptr: *const u8, len: usize) -> u64 {
    // SAFETY: the caller wrote `len` bytes at `ptr`.
    let input = unsafe { std::slice::from_raw_parts(ptr, len) };
    let answer = match serde_json::from_slice::<crate::quote::Request>(input) {
        Ok(request) => match crate::quote::quote(&request) {
            Ok(quote) => serde_json::to_vec(&quote),
            Err(crate::simulate::Invalid(message)) => serde_json::to_vec(&serde_json::json!({ "error": message })),
        },
        Err(e) => serde_json::to_vec(&serde_json::json!({ "error": format!("bad request: {e}") })),
    }
    .expect("a quote always serialises");
    respond(answer)
}

fn respond(bytes: Vec<u8>) -> u64 {
    let mut bytes = bytes.into_boxed_slice();
    let (ptr, len) = (bytes.as_mut_ptr(), bytes.len());
    std::mem::forget(bytes);
    ((ptr as u64) << 32) | len as u64
}
