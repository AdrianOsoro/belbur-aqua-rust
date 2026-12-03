//! The contract the app relies on: exit codes, the usage line, and the JSON it imports.

use std::io::Write;
use std::process::{Command, Stdio};

fn run(args: &[&str], stdin: &str) -> (Option<i32>, String, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_audit-patterns"))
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

fn staff(work: [u64; 2], payments: [u64; 2]) -> serde_json::Value {
    let w = |readings: u64, payments: u64| serde_json::json!({ "readings": readings, "payments": payments, "adjustments": 0, "corrections": 0, "offline_resolved": 0, "logged": 0 });
    serde_json::json!([
        { "user_id": 4, "role": "ADMIN", "active": true, "work": w(work[0], payments[0]) },
        { "user_id": 7, "role": "ADMIN", "active": true, "work": w(work[1], payments[1]) },
    ])
}

fn export(
    staff: serde_json::Value,
    corrections: Vec<serde_json::Value>,
    adjustments: Vec<serde_json::Value>,
    reversals: Vec<serde_json::Value>,
) -> String {
    serde_json::json!({ "format": 1, "from": "2026-09-04", "to": "2026-12-02", "approval_threshold_cents": 500_000,
        "staff": staff, "corrections": corrections, "adjustments": adjustments, "reversals": reversals })
    .to_string()
}

fn lowered(by: u64, n: usize) -> Vec<serde_json::Value> {
    (0..n)
        .map(|i| {
            serde_json::json!({ "id": i, "by": by, "at": format!("2026-11-{:02}T10:00:00", 2 + i), "kind": "manual",
            "previous": 12_340_000, "corrected": 12_040_000, "bill_change_cents": -50_000 })
        })
        .collect()
}

fn adjustment(id: usize, by: u64, kind: &str, cents: i64, at: &str, customer: &str) -> serde_json::Value {
    serde_json::json!({ "id": id, "by": by, "at": at, "customer": customer, "kind": kind, "amount_cents": cents })
}

fn kinds(stdout: &str) -> Vec<(u64, String)> {
    let report: serde_json::Value = serde_json::from_str(stdout).unwrap();
    report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f["user_id"].as_u64().unwrap(), f["kind"].as_str().unwrap().to_owned()))
        .collect()
}

/// Runs `--json` on the export; returns the exit code and the kinds found.
fn found(export: &str) -> (Option<i32>, Vec<(u64, String)>) {
    let (code, stdout, stderr) = run(&["--json", "-"], export);
    assert!(stderr.is_empty(), "{stderr}");
    (code, kinds(&stdout))
}

#[test]
fn no_arguments_prints_usage_and_exits_2() {
    let (code, _, stderr) = run(&[], "");
    assert_eq!(code, Some(2));
    assert!(stderr.contains("usage: audit-patterns"));
}

#[test]
fn an_unknown_option_prints_usage_and_exits_2() {
    let (code, _, stderr) = run(&["--everything", "-"], "");
    assert_eq!(code, Some(2));
    assert!(stderr.contains("usage: audit-patterns"));
}

#[test]
fn another_format_exits_2() {
    let (code, _, stderr) = run(
        &["--json", "-"],
        &export(staff([1, 1], [0, 0]), vec![], vec![], vec![]).replace("\"format\":1", "\"format\":2"),
    );
    assert_eq!(code, Some(2));
    assert!(stderr.contains("format 1, not 2"), "{stderr}");
}

#[test]
fn not_an_export_exits_2() {
    let (code, _, stderr) = run(&["--json", "-"], r#"{"format": 1, "staff": "everyone"}"#);
    assert_eq!(code, Some(2));
    assert!(stderr.contains("is not a staff actions export"), "{stderr}");
}

#[test]
fn nothing_found_exits_0_with_an_empty_list() {
    let (code, stdout, _) = run(&["--json", "-"], &export(staff([300, 600], [0, 0]), lowered(4, 3), vec![], vec![]));
    assert_eq!(code, Some(0));
    let report: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(report["findings"], serde_json::json!([]));
    assert_eq!(report["staff_checked"], 2);
}

#[test]
fn many_downward_corrections_exit_1_with_the_json_the_app_reads() {
    let (code, stdout, _) = run(&["--json", "-"], &export(staff([300, 600], [0, 0]), lowered(4, 12), vec![], vec![]));
    assert_eq!(code, Some(1));
    let report: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let f = &report["findings"][0];
    assert_eq!(f["user_id"], 4);
    assert_eq!(f["kind"], "many_downward_corrections");
    assert_eq!(f["money_cents"], 600_000);
    assert_eq!(f["events"], 12);
    assert!(f["detail"].as_str().unwrap().starts_with("Lowered 12 meter readings"));
    assert!(f["reasons"].as_array().unwrap().len() >= 2);
    assert!(f["evidence"].is_object());
}

#[test]
fn too_few_downward_corrections_exit_0() {
    assert_eq!(
        found(&export(staff([300, 600], [0, 0]), lowered(4, 9), vec![], vec![])),
        (Some(0), vec![])
    );
}

#[test]
fn many_credits_and_too_few() {
    let credits = |n: usize| {
        (0..n)
            .map(|i| adjustment(i, 4, "credit", 20_000, &format!("2026-11-{:02}T10:00:00", 5 + i), "C-1"))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        found(&export(staff([300, 900], [0, 0]), vec![], credits(10), vec![])),
        (Some(1), vec![(4, "many_credits".to_owned())])
    );
    assert_eq!(
        found(&export(staff([300, 900], [0, 0]), vec![], credits(9), vec![])),
        (Some(0), vec![])
    );
}

#[test]
fn just_under_the_limit_and_too_few() {
    let under = |n: usize| {
        (0..n)
            .map(|i| {
                adjustment(
                    i,
                    7,
                    "write_off",
                    455_000 + 10_000 * i as i64,
                    &format!("2026-11-{:02}T10:00:00", 2 + i),
                    &format!("C-{i}"),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        found(&export(staff([300, 300], [0, 0]), vec![], under(5), vec![])),
        (Some(1), vec![(7, "just_under_threshold".to_owned())])
    );
    assert_eq!(
        found(&export(staff([300, 300], [0, 0]), vec![], under(4), vec![])),
        (Some(0), vec![])
    );
}

#[test]
fn split_under_the_limit_and_too_few() {
    let split = |customers: usize| {
        (0..customers)
            .flat_map(|c| {
                [
                    adjustment(c * 2, 4, "write_off", 300_000, "2026-11-03T10:00:00", &format!("C-{c}")),
                    adjustment(c * 2 + 1, 4, "write_off", 300_000, "2026-11-05T10:00:00", &format!("C-{c}")),
                ]
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        found(&export(staff([300, 300], [0, 0]), vec![], split(2), vec![])),
        (Some(1), vec![(4, "split_under_threshold".to_owned())])
    );
    assert_eq!(
        found(&export(staff([300, 300], [0, 0]), vec![], split(1), vec![])),
        (Some(0), vec![])
    );
}

#[test]
fn month_end_credits_and_too_few() {
    let at_end = |n: usize| {
        (0..n)
            .map(|i| adjustment(i, 4, "credit", 20_000, "2026-10-30T10:00:00", "C-1"))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        found(&export(staff([3000, 300], [0, 0]), vec![], at_end(8), vec![])),
        (Some(1), vec![(4, "month_end_credits".to_owned())])
    );
    assert_eq!(
        found(&export(staff([3000, 300], [0, 0]), vec![], at_end(7), vec![])),
        (Some(0), vec![])
    );
}

#[test]
fn quick_reversals_and_too_few() {
    let quick = |n: usize| {
        (0..n)
            .map(|i| {
                serde_json::json!({ "payment_id": i, "recorded_by": 7, "recorded_at": "2026-11-02T09:00:00", "by": 7,
                "at": "2026-11-03T09:00:00", "customer": "C-1", "moved": false, "amount_cents": 100_000 })
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        found(&export(staff([100, 100], [400, 60]), vec![], vec![], quick(6))),
        (Some(1), vec![(7, "quick_reversals".to_owned())])
    );
    assert_eq!(
        found(&export(staff([100, 100], [400, 60]), vec![], vec![], quick(4))),
        (Some(0), vec![])
    );
}

#[test]
fn after_hours_and_too_few() {
    let night = |n: usize| {
        (0..n)
            .map(|i| adjustment(i, 4, "refund", 20_000, "2026-11-04T23:00:00", "C-1"))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        found(&export(staff([3000, 300], [0, 0]), vec![], night(5), vec![])),
        (Some(1), vec![(4, "after_hours".to_owned())])
    );
    assert_eq!(
        found(&export(staff([3000, 300], [0, 0]), vec![], night(4), vec![])),
        (Some(0), vec![])
    );
}

#[test]
fn text_mode_lists_each_finding_with_its_reasons() {
    let (code, stdout, _) = run(&["-"], &export(staff([300, 600], [0, 0]), lowered(4, 12), vec![], vec![]));
    assert_eq!(code, Some(1));
    assert!(stdout.starts_with("2 staff checked: 1 worth a look."), "{stdout}");
    assert!(stdout.contains("staff 4  [many_downward_corrections]  KES 6,000"), "{stdout}");
    assert!(stdout.contains("  - That is 4.0 corrections lowering a reading"), "{stdout}");
}

#[test]
fn reads_a_file_too() {
    let dir = std::env::temp_dir().join(format!("audit-patterns-cli-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("export.json");
    std::fs::write(&path, export(staff([300, 600], [0, 0]), vec![], vec![], vec![])).unwrap();
    let (code, stdout, _) = run(&[path.to_str().unwrap()], "");
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(code, Some(0));
    assert_eq!(stdout.trim(), "2 staff checked: nothing worth a look.");
}
