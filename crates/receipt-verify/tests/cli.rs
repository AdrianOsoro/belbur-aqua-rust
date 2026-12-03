//! The command line: the tool contract (format 1, --json, exit 0 / 1 / 2 with a usage line).

use std::io::Write;
use std::process::{Command, Output, Stdio};

const FIXTURE: &str = include_str!("fixtures/php-signed.json");

fn fixture() -> serde_json::Value {
    serde_json::from_str(FIXTURE).unwrap()
}

fn run(args: &[&str], stdin: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_receipt-verify"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
    child.wait_with_output().unwrap()
}

fn link(i: usize) -> String {
    fixture()["receipts"][i]["link"].as_str().unwrap().to_string()
}

fn key() -> String {
    fixture()["public_key"].as_str().unwrap().to_string()
}

#[test]
fn one_link_with_its_key_says_genuine_and_exits_0() {
    let out = run(&["--key", &key(), &link(1)], "");
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "Genuine receipt: KES 1,500.00 paid 3 Dec 2026 (cash), receipt R-00001 for customer 10234.\n"
    );
}

#[test]
fn a_request_with_one_altered_receipt_exits_1_and_lists_it() {
    let request = serde_json::json!({
        "format": 1,
        "keys": [key()],
        "receipts": [link(0), link(1).replacen("~1500.00~", "~15000.00~", 1)],
    });
    let out = run(&["--json", "-"], &request.to_string());
    assert_eq!(out.status.code(), Some(1));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        (report["format"].as_u64(), report["checked"].as_u64(), report["genuine"].as_u64()),
        (Some(1), Some(2), Some(1))
    );
    assert_eq!(report["results"][1]["status"], "altered");
    assert_eq!(report["results"][1]["facts"]["amount"], "15000.00");
}

#[test]
fn usage_and_bad_input_exit_2_with_a_usage_line() {
    for (args, stdin, says) in [
        (vec![], "", "nothing to check"),
        (
            vec!["-"],
            "{\"format\": 2, \"keys\": [], \"receipts\": [], \"later\": true}",
            "format 2",
        ),
        (vec!["-"], "{\"keys\": [], \"receipts\": []}", "no \"format\""),
        (vec!["-"], "not json", "not a receipt-verify request"),
        (vec!["--key"], "", "--key needs a public key"),
        (vec!["--key", "nonsense", "1~a~b"], "", "public key \"nonsense\" is not 32 bytes"),
        (vec!["--key", "no!", "1~a~b"], "", "not base64url"),
        (vec!["--frobnicate"], "", "unexpected argument"),
    ] {
        let out = run(&args, stdin);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{args:?}: {stderr}");
        assert!(
            stderr.contains(says) && stderr.contains("usage: receipt-verify"),
            "{args:?}: {stderr}"
        );
    }
}
