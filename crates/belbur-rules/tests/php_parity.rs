//! The high-use question must be asked about exactly the readings PHP asks about, in exactly PHP's words.
//!
//! tests/fixtures/consumption-php-answers.jsonl.gz holds ConsumptionCheck::explain()'s answers for thousands of
//! readings (around every boundary, odd usual uses, many months, awkward floats), written by
//! `tools/belbur-rules/export-consumption.php` in belbur-aqua. One JSON object per line:
//! {"reading", "previous", "usual_use", "months", "again", "answer"}.

use std::io::{BufRead, BufReader, Read};

#[test]
fn asks_about_the_same_readings_as_php_in_the_same_words() {
    let file = std::fs::File::open(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/consumption-php-answers.jsonl.gz"
    ))
    .unwrap();
    let mut text = String::new();
    gunzip(file).read_to_string(&mut text).unwrap();
    let mut checked = 0;
    let mut failures = Vec::new();
    for (number, line) in BufReader::new(text.as_bytes()).lines().enumerate() {
        let case: serde_json::Value = serde_json::from_str(&line.unwrap()).unwrap();
        let answer = belbur_rules::consumption::too_high(
            case["reading"].as_str().unwrap(),
            case["previous"].as_str().unwrap(),
            case["usual_use"].as_str(),
            case["months"].as_u64().unwrap() as u32,
            case["again"].as_str().unwrap(),
        );
        if answer.as_deref() != case["answer"].as_str() {
            failures.push(format!("line {}: {case}\n  Rust: {answer:?}", number + 1));
        }
        checked += 1;
    }
    assert!(checked > 1_000, "only {checked} cases");
    assert!(
        failures.is_empty(),
        "{} of {checked} differ from PHP; the first:\n{}",
        failures.len(),
        failures.iter().take(10).cloned().collect::<Vec<_>>().join("\n")
    );
}

fn gunzip(file: std::fs::File) -> impl Read {
    flate2::read::GzDecoder::new(file)
}
