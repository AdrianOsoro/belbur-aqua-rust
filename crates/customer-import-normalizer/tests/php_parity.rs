//! Every row in tests/fixtures/php-answers.jsonl.gz must come out exactly as the PHP CustomerImportNormalizer
//! answered it: the same normalised values and the same issues, in the same order, with the same messages.
//!
//! The corpus is written by `tools/customer-import-normalizer/export-expected.php` in belbur-aqua: every
//! cell value in a pool of awkward ones, in every field, as text, number and date cells, then random rows.

use flate2::read::GzDecoder;
use serde_json::Value;
use std::io::{BufRead, BufReader};

#[test]
fn normalises_every_row_as_php_does() {
    let file = std::fs::File::open(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/php-answers.jsonl.gz")).unwrap();
    let mut checked = 0;
    let mut failures = Vec::new();
    for (number, line) in BufReader::new(GzDecoder::new(file)).lines().enumerate() {
        let line = line.unwrap();
        let row: Value = serde_json::from_str(&line).unwrap();
        let result =
            customer_import_normalizer::normalize(row["values"].as_object().unwrap(), row["types"].as_object().unwrap(), "2030-06-15");
        let normalized: Vec<Value> = result.values.iter().map(|v| serde_json::json!(v)).collect();
        let issues: Vec<Value> = result
            .issues
            .iter()
            .map(|i| serde_json::json!([i.code, i.field, i.severity, i.message]))
            .collect();
        if Value::Array(normalized.clone()) != row["normalized"] || Value::Array(issues.clone()) != row["issues"] {
            failures.push(format!(
                "line {}: values {} types {}\n  PHP:  {} {}\n  Rust: {} {}",
                number + 1,
                row["values"],
                row["types"],
                row["normalized"],
                row["issues"],
                Value::Array(normalized),
                Value::Array(issues)
            ));
        }
        checked += 1;
    }
    assert!(checked > 5_000, "only {checked} rows in the corpus");
    let shown: Vec<_> = failures.iter().take(15).cloned().collect();
    assert!(
        failures.is_empty(),
        "{} of {checked} rows differ from PHP; the first:\n{}",
        failures.len(),
        shown.join("\n")
    );
}
