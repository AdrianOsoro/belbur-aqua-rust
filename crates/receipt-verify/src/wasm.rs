//! The checker for the app's public verify page, as WebAssembly with a plain C interface: no generated glue, one
//! small loader on the JavaScript side (js/receipt-verify.js), the same shape as belbur-rules' `wasm.rs`.
//!
//! The page asks for `len` bytes (`alloc`), writes a JSON request there, calls `verify_receipt` with it, and gets
//! back the answer's place and length packed in one u64 (place in the high 32 bits); it reads the JSON answer,
//! then gives both buffers back (`dealloc`).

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
struct Request {
    code: String,
    keys: Vec<String>,
}

/// `{"code", "keys": [public key, ...]}` → `Outcome` (`{"status", "genuine", "facts", "message"}`), or `{"error"}`
/// when the request or a key cannot be used.
///
/// # Safety
/// `ptr` must point at `len` bytes written into a buffer from `alloc(len)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn verify_receipt(ptr: *const u8, len: usize) -> u64 {
    // SAFETY: the caller wrote `len` bytes at `ptr`.
    let input = unsafe { std::slice::from_raw_parts(ptr, len) };
    let answer = match serde_json::from_slice::<Request>(input) {
        Ok(request) => match crate::Keys::parse(&request.keys) {
            Ok(keys) => serde_json::to_vec(&crate::verify(&request.code, &keys)),
            Err(crate::Invalid(message)) => serde_json::to_vec(&serde_json::json!({ "error": message })),
        },
        Err(e) => serde_json::to_vec(&serde_json::json!({ "error": format!("bad request: {e}") })),
    }
    .expect("an outcome always serialises");
    respond(answer)
}

fn respond(bytes: Vec<u8>) -> u64 {
    let mut bytes = bytes.into_boxed_slice();
    let (ptr, len) = (bytes.as_mut_ptr(), bytes.len());
    std::mem::forget(bytes);
    ((ptr as u64) << 32) | len as u64
}
