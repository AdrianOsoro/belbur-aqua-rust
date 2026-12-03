//! The contract the app relies on: exit codes, the usage line, and the JSON it imports, one signal at a time
//! and the ranking.

use serde_json::{Value, json};
use std::io::Write;
use std::process::{Command, Stdio};

fn run(args: &[&str], stdin: &str) -> (Option<i32>, String, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_meter-health"))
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

/// A meter in Zone A read monthly from July 2026, each figure that month's use in m³.
fn meter(id: u64, uses: &[i64]) -> Value {
    let mut value = 1000;
    let bills: Vec<Value> = uses
        .iter()
        .enumerate()
        .map(|(i, used)| {
            let previous = value;
            value += used;
            json!({"period": format!("2026-{:02}-01", 7 + i), "previous": format!("{previous}.0000"),
                   "reading": format!("{value}.0000"), "months": 1, "estimated": false})
        })
        .collect();
    json!({"installation_id": id, "connection_id": id + 100, "meter_id": id + 200, "reference": format!("CON-{id} / meter M-{id}"),
           "zone": "Zone A", "first_seen": "2026-01-15", "last_paid": "2026-11-20", "bills": bills,
           "missed": [], "jobs": [], "swap_prompts": []})
}

fn export(installations: Vec<Value>) -> String {
    json!({"format": 1, "as_of": "2026-12-03", "installations": installations}).to_string()
}

/// The JSON report for these meters, and the exit code.
fn assess(installations: Vec<Value>) -> (Option<i32>, Value) {
    let (code, stdout, stderr) = run(&["--json", "-"], &export(installations));
    assert!(stderr.is_empty(), "{stderr}");
    (code, serde_json::from_str(&stdout).unwrap())
}

fn first(installations: Vec<Value>) -> Value {
    let (code, report) = assess(installations);
    assert_eq!(code, Some(1));
    report["meters"][0].clone()
}

#[test]
fn no_arguments_prints_usage_and_exits_2() {
    let (code, _, stderr) = run(&[], "");
    assert_eq!(code, Some(2));
    assert!(stderr.contains("usage: meter-health [--json] <export.json | ->"));
}

#[test]
fn another_format_or_a_broken_export_exits_2() {
    let (code, _, stderr) = run(&["--json", "-"], r#"{"format": 2, "as_of": "2026-12-03", "installations": []}"#);
    assert_eq!(code, Some(2));
    assert!(stderr.contains("format 1, not 2"));
    let (code, _, stderr) = run(&["-"], "not json");
    assert_eq!(code, Some(2));
    assert!(stderr.contains("is not a meter health export"));
}

#[test]
fn healthy_meters_exit_0_with_every_meter_scored() {
    let (code, report) = assess(vec![meter(1, &[10, 11, 9])]);
    assert_eq!(code, Some(0));
    assert_eq!(report["meters_assessed"], 1);
    assert_eq!(report["meters"][0]["score"], 0);
    assert_eq!(report["meters"][0]["band"], "none");
    assert_eq!(report["meters"][0]["months_of_bills"], 3);
    assert_eq!(report["history"]["median_months"], 3.0);
}

#[test]
fn age() {
    let mut m = meter(1, &[10, 11, 9]);
    m["first_seen"] = json!("2016-12-03");
    let found = first(vec![m]);
    assert_eq!(found["score"], 20);
    assert_eq!(found["age_years"], 10.0);
    assert_eq!(found["reasons"][0]["kind"], "age");
}

#[test]
fn reported_faulty() {
    let mut m = meter(1, &[10, 11, 9]);
    m["missed"] = json!([{"period": "2026-11-01", "reason": "METER_BROKEN"}]);
    let found = first(vec![m]);
    assert_eq!((found["score"].as_u64(), found["band"].as_str()), (Some(50), Some("replace_first")));
    assert_eq!(
        found["reasons"][0]["detail"],
        "Reported broken or stopped on the walk list in November 2026."
    );
}

#[test]
fn could_not_be_read() {
    let mut m = meter(1, &[10, 11, 9]);
    m["missed"] = json!([{"period": "2026-11-01", "reason": "DIAL_UNREADABLE"}, {"period": "2026-10-01", "reason": "DOG"}]);
    let found = first(vec![m]);
    assert_eq!(found["score"], 15);
    assert_eq!(found["reasons"][0]["kind"], "could_not_be_read");
}

#[test]
fn stuck() {
    let found = first(vec![meter(1, &[9, 10, 0, 0])]);
    assert_eq!(found["score"], 20);
    assert_eq!(found["reasons"][0]["kind"], "stuck");
}

#[test]
fn fell_against_zone() {
    let mut meters = vec![meter(1, &[12, 12, 7, 6])];
    for id in 0..10u64 {
        meters.push(meter(10 + id, &[10, 9 + (id % 3) as i64, 10, 11 - (id % 2) as i64]));
    }
    let found = first(meters);
    assert_eq!(found["installation_id"], 1);
    assert_eq!(found["reasons"][0]["kind"], "fell_against_zone");
}

#[test]
fn swapped_digit_questions() {
    let mut m = meter(1, &[10, 11, 9]);
    m["swap_prompts"] = json!([{"on": "2026-10-28", "outcome": "corrected"}, {"on": "2026-11-27", "outcome": "kept"}]);
    let found = first(vec![m]);
    assert_eq!(found["score"], 10);
    assert_eq!(found["reasons"][0]["kind"], "swapped_digit_questions");
}

#[test]
fn jobs() {
    let mut m = meter(1, &[10, 11, 9]);
    m["jobs"] = json!([{"number": "JOB-00007", "opened": "2026-10-03", "type": "METER_CHECK", "status": "DONE"}]);
    let found = first(vec![m]);
    assert_eq!(found["score"], 6);
    assert_eq!(found["reasons"][0]["kind"], "jobs");
}

#[test]
fn ranks_highest_score_first_and_lists_them_in_text() {
    let mut broken = meter(3, &[10, 11, 9]);
    broken["missed"] = json!([{"period": "2026-11-01", "reason": "METER_MISSING"}]);
    let (code, report) = assess(vec![meter(1, &[10, 11, 9]), meter(2, &[9, 10, 0, 0]), broken]);
    assert_eq!(code, Some(1));
    let order: Vec<(u64, u64)> = report["meters"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| (m["installation_id"].as_u64().unwrap(), m["rank"].as_u64().unwrap()))
        .collect();
    assert_eq!(order, [(3, 1), (2, 2), (1, 3)]);

    let (code, text, _) = run(&["-"], &export(vec![meter(2, &[9, 10, 0, 0])]));
    assert_eq!(code, Some(1));
    assert!(text.contains("1. CON-2 / meter M-2  score 20 (watch)"), "{text}");
}
