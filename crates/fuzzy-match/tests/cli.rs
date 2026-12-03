//! The contract the app relies on: exit codes, the usage line, and the JSON it imports.

use std::io::Write;
use std::process::{Command, Stdio};

fn run(args: &[&str], stdin: &str) -> (Option<i32>, String, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_fuzzy-match"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the binary starts");
    child.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    (
        out.status.code(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

#[test]
fn no_arguments_prints_usage_and_exits_2() {
    let (code, _, stderr) = run(&[], "");
    assert_eq!(code, Some(2));
    assert!(stderr.contains("usage: fuzzy-match"));
}

#[test]
fn another_format_exits_2() {
    let (code, _, stderr) = run(&["--json", "-"], r#"{"format": 2, "customers": []}"#);
    assert_eq!(code, Some(2));
    assert!(stderr.contains("format 1, not 2"));
}

#[test]
fn nothing_found_exits_0() {
    let (code, stdout, _) = run(&["--json", "-"], r#"{"format": 1, "customers": [], "payments": []}"#);
    assert_eq!(code, Some(0));
    let report: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(report["suggestions"], serde_json::json!([]));
}

#[test]
fn a_suggestion_exits_1_with_the_json_the_app_reads() {
    let export = r#"{"format": 1,
        "customers": [{"id": 7, "numbers": ["12345"], "name": "Jane Mwangi", "phones": ["712345678"]}],
        "payments": [{"id": 3, "account": "12354", "payer_name": "JANE MWANGI", "payer_phone": "7*678", "amount": "1500.00"}]}"#;
    let (code, stdout, _) = run(&["--json", "-"], export);
    assert_eq!(code, Some(1));
    let report: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let candidate = &report["suggestions"][0]["candidates"][0];
    assert_eq!(report["suggestions"][0]["transaction_id"], 3);
    assert_eq!(candidate["customer_id"], 7);
    assert_eq!(candidate["confidence"], "very likely");
    assert_eq!(candidate["reasons"].as_array().unwrap().len(), 3);
}

#[test]
fn text_mode_says_one_payment_not_one_payments() {
    let export = r#"{"format": 1,
        "customers": [{"id": 7, "numbers": ["12345"], "name": "Jane Mwangi", "phones": ["712345678"]}],
        "payments": [{"id": 3, "account": "12354", "payer_name": "JANE MWANGI", "payer_phone": null, "amount": "1500.00"}]}"#;
    let (code, stdout, _) = run(&["-"], export);
    assert_eq!(code, Some(1));
    assert!(
        stdout.starts_with("1 payment and 1 customer compared: 1 payment with likely customers, 0 likely duplicate pairs."),
        "{stdout}"
    );
}
