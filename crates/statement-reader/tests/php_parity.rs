//! Every statement in tests/fixtures must be read exactly as the PHP StatementReader read it.
//!
//! Each `<name>.expected.json` is PHP's answer, written by `tools/statement-reader/export-expected.php` in
//! the belbur-aqua repo. Key order is compared too (columns and raw cells are shown in that order).

use std::fs;
use std::path::Path;

#[test]
fn reads_every_fixture_as_php_does() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut checked = 0;
    let mut failures = Vec::new();
    for entry in fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|ext| ext != "csv") {
            continue;
        }
        let expected_path = path.with_extension("expected.json");
        let expected: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(&expected_path).unwrap_or_else(|_| panic!("{} has no {}", path.display(), expected_path.display())),
        )
        .unwrap();
        let actual = match statement_reader::read(&fs::read(&path).unwrap(), 10_000, chrono_tz::Africa::Nairobi) {
            Ok(statement) => statement,
            Err(statement_reader::Rejected(message)) => serde_json::json!({ "error": message }),
        };
        // As text, not as values: `Value` equality ignores key order, and the order matters here.
        let (actual_text, expected_text) = (actual.to_string(), expected.to_string());
        if actual_text != expected_text {
            failures.push(format!(
                "{}\n  PHP:  {expected}\n  Rust: {actual}",
                path.file_name().unwrap().to_string_lossy()
            ));
        }
        checked += 1;
    }
    assert!(checked > 0, "no fixtures in {}", dir.display());
    assert!(failures.is_empty(), "differs from PHP:\n{}", failures.join("\n"));
}
