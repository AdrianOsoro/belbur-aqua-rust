//! `customer-import-normalizer --today YYYY-MM-DD`
//!
//! Reads source rows as JSON lines on standard input, `{"values": {header: cell}, "types": {header: type}}`,
//! and writes one result per line, `{"normalized": {...}, "issues": [...]}`, the shape the PHP
//! `CustomerImportNormalizer::normalize()` returns. Batching every row of an import into one run keeps it
//! fast. Exit 2 on a line that is not a row (the line number is on stderr; nothing after it is read).

use serde_json::{Map, Value};
use std::io::{BufRead, BufWriter, Write};
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let today = match (args.next().as_deref(), args.next(), args.next()) {
        (Some("--today"), Some(today), None) if is_iso_date(&today) => today,
        _ => {
            eprintln!("usage: customer-import-normalizer --today YYYY-MM-DD < rows.jsonl");
            return ExitCode::from(2);
        }
    };
    let empty = Map::new();
    let mut out = BufWriter::new(std::io::stdout().lock());
    for (number, line) in std::io::stdin().lock().lines().enumerate() {
        let Ok(line) = line else {
            eprintln!("customer-import-normalizer: line {} is not UTF-8 text", number + 1);
            return ExitCode::from(2);
        };
        let Ok(Value::Object(row)) = serde_json::from_str::<Value>(&line) else {
            eprintln!("customer-import-normalizer: line {} is not a JSON object", number + 1);
            return ExitCode::from(2);
        };
        let values = row.get("values").and_then(Value::as_object).unwrap_or(&empty);
        let types = row.get("types").and_then(Value::as_object).unwrap_or(&empty);
        let result = customer_import_normalizer::normalize(values, types, &today);
        if writeln!(out, "{}", result.to_json()).is_err() {
            return ExitCode::FAILURE;
        }
    }
    if out.flush().is_err() {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn is_iso_date(text: &str) -> bool {
    text.len() == 10
        && text
            .bytes()
            .enumerate()
            .all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() })
}
