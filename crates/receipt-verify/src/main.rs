//! `receipt-verify [--json] <request.json | ->`
//! `receipt-verify [--json] --key <public key> [--key ...] <receipt link or code>`
//!
//! Checks the signed QR codes on Belbur Aqua payment receipts, for office staff and auditors, with no network:
//! the same check as the app's public verify page. The first form reads `{"format": 1, "keys": [...],
//! "receipts": [...]}`; the second checks one link (as read from the QR code) against the public keys given
//! (System health in the app shows them).
//!
//! Exit 0: every receipt is genuine. Exit 1: at least one is not (altered, unknown key or unreadable; listed).
//! Exit 2: the request or a key could not be used.

use receipt_verify::{Keys, Outcome};
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::process::ExitCode;

const USAGE: &str = "usage: receipt-verify [--json] <request.json | ->\n       \
                     receipt-verify [--json] --key <public key> [--key ...] <receipt link or code>";

/// The only request format this tool reads.
const FORMAT: u32 = 1;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    #[allow(dead_code)] // checked before the rest is read
    format: u32,
    keys: Vec<String>,
    receipts: Vec<String>,
}

#[derive(Serialize)]
struct Report {
    format: u32,
    checked: usize,
    genuine: usize,
    results: Vec<Outcome>,
}

fn main() -> ExitCode {
    let mut json = false;
    let mut keys = Vec::new();
    let mut positional = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--json" => json = true,
            "--key" => match args.next() {
                Some(key) => keys.push(key),
                None => return trouble("--key needs a public key"),
            },
            _ if positional.is_none() && (arg == "-" || !arg.starts_with("--")) => positional = Some(arg),
            _ => return trouble(&format!("unexpected argument {arg:?}")),
        }
    }
    let Some(positional) = positional else {
        return trouble("nothing to check");
    };
    let (keys, receipts) = if keys.is_empty() {
        match read_request(&positional) {
            Ok(request) => (request.keys, request.receipts),
            Err(message) => return trouble(&message),
        }
    } else {
        (keys, vec![positional])
    };
    let keys = match Keys::parse(&keys) {
        Ok(keys) => keys,
        Err(receipt_verify::Invalid(message)) => return trouble(&message),
    };

    let results: Vec<Outcome> = receipts.iter().map(|code| receipt_verify::verify(code, &keys)).collect();
    let genuine = results.iter().filter(|r| r.genuine).count();
    if json {
        let report = Report {
            format: FORMAT,
            checked: results.len(),
            genuine,
            results,
        };
        println!("{}", serde_json::to_string_pretty(&report).expect("a report always serialises"));
        return if report.genuine == report.checked {
            ExitCode::SUCCESS
        } else {
            ExitCode::from(1)
        };
    }
    for result in &results {
        println!("{}", result.message);
    }
    if results.len() > 1 {
        println!("\n{} receipts checked: {genuine} genuine.", results.len());
    }
    if genuine == results.len() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn read_request(path: &str) -> Result<Request, String> {
    let mut text = String::new();
    let read = if path == "-" {
        std::io::stdin().read_to_string(&mut text).map(|_| ())
    } else {
        std::fs::read_to_string(path).map(|t| text = t)
    };
    read.map_err(|error| format!("cannot read {path}: {error}"))?;
    let not_a_request = |error: serde_json::Error| format!("{path} is not a receipt-verify request: {error}");
    // The format first, so a newer request is refused as such rather than for a field this version lacks.
    let value: serde_json::Value = serde_json::from_str(&text).map_err(not_a_request)?;
    match value.get("format").and_then(serde_json::Value::as_u64) {
        Some(format) if format == u64::from(FORMAT) => {}
        Some(format) => return Err(format!("{path} is format {format}; this tool reads format {FORMAT}")),
        None => return Err(format!("{path} has no \"format\" number; this tool reads format {FORMAT}")),
    }
    serde_json::from_value(value).map_err(not_a_request)
}

fn trouble(message: &str) -> ExitCode {
    eprintln!("receipt-verify: {message}\n{USAGE}");
    ExitCode::from(2)
}
