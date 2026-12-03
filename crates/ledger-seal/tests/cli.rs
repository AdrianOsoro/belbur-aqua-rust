//! The contract the app relies on: exit 0 when all is well, 1 when there is something to look at, 2 on bad input,
//! with the usage line.

use std::io::Write;
use std::process::{Command, Stdio};

fn run(args: &[&str], input: &str) -> std::process::Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ledger-seal"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    child.wait_with_output().unwrap()
}

const FIRST_NIGHT: &str = r#"{"format":1,"sealed_on":"2026-12-01","records":[{"key":"bill:1","fields":{"amount":"100.00"}}]}"#;

#[test]
fn exits_zero_and_prints_the_fingerprint_on_a_first_night() {
    let out = run(&["-"], FIRST_NIGHT);
    assert_eq!(out.status.code(), Some(0));
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.starts_with("Ledger 2026-12-01: "), "{text}");
}

#[test]
fn exits_one_with_a_finding() {
    let first = run(&["--json", "-"], FIRST_NIGHT);
    let report: serde_json::Value = serde_json::from_slice(&first.stdout).unwrap();
    let day = serde_json::json!({"sealed_on": "2026-12-01", "root": report["root"], "changes": report["changes"]});
    let next = serde_json::json!({"format": 1, "sealed_on": "2026-12-02", "days": [day],
        "records": [{"key": "bill:1", "fields": {"amount": "1.00"}}]});
    let out = run(&["--json", "-"], &next.to_string());
    assert_eq!(out.status.code(), Some(1));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["findings"][0]["kind"], "changed");
}

#[test]
fn exits_two_with_the_usage_line_on_bad_input() {
    for (args, input) in [
        (vec![], ""),
        (vec!["-"], "not json"),
        (vec!["-"], r#"{"format":2,"sealed_on":"2026-12-01","records":[]}"#),
    ] {
        let out = run(&args, input);
        assert_eq!(out.status.code(), Some(2));
        assert!(String::from_utf8(out.stderr).unwrap().contains("usage: ledger-seal"));
    }
}
