//! The contract the app relies on: exit codes, the usage line, and the JSON it imports.

use std::io::Write;
use std::process::{Command, Stdio};

fn run(args: &[&str], stdin: &str) -> (Option<i32>, String, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_bill-review"))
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

/// A customer who used 8 m³ in each of the six months before, at KES 150 a m³.
fn history() -> String {
    (4..=9)
        .map(|m| {
            format!(r#"{{"period": "2026-{m:02}-01", "months": 1, "consumption": "8.0000", "total_cents": 120000, "estimated": false}}"#)
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn export(consumption: &str, total_cents: i64, estimated: bool, earlier: &str) -> String {
    format!(
        r#"{{"format": 1, "period": "2026-10-01", "bills": [{{"bill_id": 7, "connection_id": 3, "zone": "Zone A", "category": "DOMESTIC",
            "active": true, "months": 1, "previous_reading": "120.0000", "consumption": "{consumption}", "total_cents": {total_cents},
            "estimated": {estimated}, "earlier": [{earlier}]}}]}}"#
    )
}

#[test]
fn no_arguments_prints_usage_and_exits_2() {
    let (code, _, stderr) = run(&[], "");
    assert_eq!(code, Some(2));
    assert!(stderr.contains("usage: bill-review"));
}

#[test]
fn an_unknown_option_exits_2_with_usage() {
    let (code, _, stderr) = run(&["--html", "-"], "");
    assert_eq!(code, Some(2));
    assert!(stderr.contains("usage: bill-review"));
}

#[test]
fn another_format_exits_2() {
    let (code, _, stderr) = run(&["--json", "-"], r#"{"format": 2, "period": "2026-10-01", "bills": []}"#);
    assert_eq!(code, Some(2));
    assert!(stderr.contains("format 1, not 2"), "{stderr}");
}

#[test]
fn a_broken_export_exits_2() {
    let (code, _, stderr) = run(
        &["--json", "-"],
        r#"{"format": 1, "period": "2026-10-01", "bills": [{"bill_id": 1}]}"#,
    );
    assert_eq!(code, Some(2));
    assert!(stderr.contains("not a bill review export"), "{stderr}");
    let (code, _, _) = run(&["--json", "-"], &export("8.0000", -5, false, ""));
    assert_eq!(code, Some(2));
}

#[test]
fn nothing_to_check_exits_0() {
    let (code, stdout, _) = run(&["--json", "-"], &export("8.0000", 120_000, false, &history()));
    assert_eq!(code, Some(0));
    let report: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(report["bills_reviewed"], 1);
    assert_eq!(report["flagged"], 0);
    assert_eq!(report["bills"], serde_json::json!([]));
}

#[test]
fn a_bill_to_check_exits_1_with_the_json_the_app_reads() {
    let (code, stdout, _) = run(&["--json", "-"], &export("41.0000", 799_500, false, &history()));
    assert_eq!(code, Some(1));
    let report: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(report["format"], 1);
    assert_eq!(report["period"], "2026-10-01");
    assert_eq!(report["flagged"], 1);
    let bill = &report["bills"][0];
    assert_eq!(bill["bill_id"], 7);
    assert_eq!(bill["connection_id"], 3);
    assert_eq!(bill["at_stake_cents"], 679_500);
    assert_eq!(bill["reasons"][0]["kind"], "high_use");
    assert_eq!(bill["reasons"][0]["at_stake_cents"], 679_500);
    assert_eq!(
        bill["reasons"][0]["detail"],
        "Used about 8 m³ a month in its last 6 read bills; this bill is for 41 m³ (KES 7,995, about KES 6,795 more than its usual bill). Check the reading before the text goes out."
    );
}

#[test]
fn each_signal_reaches_the_json() {
    let estimates = format!(
        r#"{},{{"period": "2026-09-01", "months": 1, "consumption": "8.0000", "total_cents": 120000, "estimated": true}}"#,
        history().rsplit_once(",{").unwrap().0
    );
    for (bill, kind) in [
        (
            export(
                "2.0000",
                30_000,
                false,
                &history().replace("8.0000", "14.0000").replace("120000", "210000"),
            ),
            "low_use",
        ),
        (export("0.0000", 0, false, &history()), "zero_use"),
        (export("8.0000", 480_000, false, &history()), "total_jump"),
        (export("8.0000", 120_000, true, &estimates), "estimates_in_a_row"),
    ] {
        let (code, stdout, _) = run(&["--json", "-"], &bill);
        assert_eq!(code, Some(1), "{kind}");
        let report: serde_json::Value = serde_json::from_str(&stdout).unwrap();
        assert_eq!(report["bills"][0]["reasons"][0]["kind"], kind);
    }
}

#[test]
fn reads_a_file_and_writes_text_without_json() {
    let dir = std::env::temp_dir().join(format!("bill-review-cli-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("export.json");
    std::fs::write(&path, export("41.0000", 799_550, false, &history())).unwrap();
    let (code, stdout, _) = run(&[path.to_str().unwrap()], "");
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(code, Some(1));
    assert!(stdout.starts_with("1 bill reviewed: 1 worth checking first."), "{stdout}");
    assert!(stdout.contains("bill 7 (connection 3): KES 6,795.50 at stake"), "{stdout}");
    assert!(stdout.contains("[high_use]"));
}
