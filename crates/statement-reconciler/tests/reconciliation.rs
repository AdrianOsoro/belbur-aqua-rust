use chrono_tz::Africa::Nairobi;
use serde_json::{Value, json};
use statement_reconciler::{Ledger, has_findings, reconcile};

const CSV: &[u8] = b"Receipt No.,Completion Time,Details,Transaction Status,Paid In,Withdrawn\n\
QK00000001,02-11-2026 08:15:00,Pay Bill,Completed,500.25,\n\
QK00000001,02-11-2026 10:00:00,Pay Bill,Completed,0.05,\n\
QK00000002,03-11-2026 09:00:00,Pay Bill,Completed,10.50,\n\
QK00000003,03-11-2026 09:00:00,Pay Bill,Completed,4.00,\n\
QK00000004,03-11-2026 09:00:00,Pay Bill,Completed,0.99,\n\
QK00000020,04-11-2026 09:00:00,Reversal for QK00000004,Completed,,-0.99\n";

fn ledger() -> Value {
    json!({"format":1,"from":"2026-11-02","to":"2026-11-03","codes":["QK00000001","QK00000002","QK00000003","QK00000004"],
    "ignored":["QK00000003"], "payments":[
        {"id":1,"code":"QK00000001","amount":"300.10","in_period":true},
        {"id":2,"code":"QK00000001","amount":"200.15","in_period":false},
        {"id":3,"code":"QK00000004","amount":"0.99","in_period":true},
        {"id":4,"code":"#0","amount":"2.50","in_period":true},
        {"id":5,"code":"","amount":"0.25","in_period":true}
    ]})
}

fn run(data: Value) -> Result<Value, String> {
    let ledger: Ledger = serde_json::from_value(data).unwrap();
    reconcile(CSV, 100, Nairobi, ledger)
}

#[test]
fn compares_both_directions_with_split_payments_repeated_receipts_and_a_later_reversal() {
    let result = run(ledger()).unwrap();
    assert!(has_findings(&result));
    assert_eq!(
        result,
        json!({"from":"2026-11-02","to":"2026-11-03","statement_total":"515.79","statement_count":4,
        "recorded_total":"303.84","recorded_count":4,"without_code":[5],"not_on_statement":[4],
        "not_recorded":[{"receipt":"QK00000002","amount":"10.50","row":4}],
        "amounts_differ":[{"receipt":"QK00000001","statement":"500.30","recorded":"500.25","payment_ids":[1,2]}],
        "reversed_but_recorded":[{"receipt":"QK00000004","recorded":"0.99","payment_ids":[3]}]})
    );
}

fn rejection(field: &str, value: Value) -> String {
    let mut data = ledger();
    data[field] = value;
    run(data).unwrap_err()
}

#[test]
fn refuses_a_different_start_date() {
    assert_eq!(
        rejection("from", json!("2026-11-01")),
        "The supplied ledger covers different days or receipt codes."
    );
}

#[test]
fn refuses_a_missing_receipt_scope() {
    assert_eq!(
        rejection("codes", json!([])),
        "The supplied ledger covers different days or receipt codes."
    );
}

#[test]
fn refuses_an_unknown_format() {
    assert_eq!(rejection("format", json!(2)), "Unsupported ledger format.");
}

#[test]
fn refuses_duplicate_payment_ids() {
    let mut data = ledger();
    data["payments"][1]["id"] = json!(1);
    assert_eq!(run(data).unwrap_err(), "A payment ID was exported twice.");
}

#[test]
fn identifies_the_payment_with_an_invalid_amount() {
    let mut data = ledger();
    data["payments"][1]["amount"] = json!("99.123");
    assert_eq!(
        run(data).unwrap_err(),
        "Payment 2 amount is not a non-negative decimal with at most two places."
    );
}

fn payment_error(code: &str, in_period: bool) -> String {
    let mut data = ledger();
    data["payments"][0]["code"] = json!(code);
    data["payments"][0]["in_period"] = json!(in_period);
    run(data).unwrap_err()
}

#[test]
fn refuses_a_lowercase_receipt_instead_of_reporting_it_missing() {
    assert_eq!(
        payment_error("qk00000001", true),
        "Payment 1 code must be uppercase and contain no whitespace."
    );
}
#[test]
fn refuses_whitespace_instead_of_reporting_the_payment_missing() {
    assert_eq!(
        payment_error("  \t", true),
        "Payment 1 code must be uppercase and contain no whitespace."
    );
}
#[test]
fn refuses_an_out_of_period_unmentioned_receipt() {
    assert_eq!(
        payment_error("QK99999999", false),
        "Payment 1 outside the covered period has no statement code."
    );
}
#[test]
fn refuses_an_out_of_period_payment_without_a_code() {
    assert_eq!(
        payment_error("", false),
        "Payment 1 outside the covered period has no statement code."
    );
}

#[test]
fn refuses_an_empty_statement() {
    let header = b"Receipt No.,Completion Time,Paid In\n";
    let data = serde_json::from_value(ledger()).unwrap();
    assert_eq!(reconcile(header, 100, Nairobi, data).unwrap_err(), statement_reconciler::EMPTY);
}

const PORTAL: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../statement-reader/tests/fixtures/portal-export.csv");

fn cli_with(args: &[&str], input: &Value) -> std::process::Output {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut child = Command::new(env!("CARGO_BIN_EXE_statement-reconciler"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input.to_string().as_bytes()).unwrap();
    child.wait_with_output().unwrap()
}

fn cli(input: &Value) -> std::process::Output {
    cli_with(&["--json", PORTAL, "10000", "Africa/Nairobi", "-"], input)
}

fn portal_ledger() -> Value {
    let statement: Value = serde_json::from_str(include_str!("../../statement-reader/tests/fixtures/portal-export.expected.json")).unwrap();
    let rows = statement["rows"].as_array().unwrap();
    let dates: Vec<_> = rows.iter().map(|r| &r["paid_at"].as_str().unwrap()[..10]).collect();
    let codes: Vec<_> = rows.iter().map(|r| &r["receipt"]).collect();
    let payments: Vec<_> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| json!({"id":i+1,"code":r["receipt"],"amount":r["amount"],"in_period":true}))
        .collect();
    json!({"format":1,"from":dates.iter().min(),"to":dates.iter().max(),"codes":codes,"payments":payments,"ignored":[]})
}

#[test]
fn cli_exits_zero_when_the_statement_matches() {
    let out = cli(&portal_ledger());
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
}
#[test]
fn cli_exits_one_with_findings() {
    let mut data = portal_ledger();
    data["payments"] = json!([]);
    let out = cli(&data);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        !serde_json::from_slice::<Value>(&out.stdout).unwrap()["not_recorded"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}
#[test]
fn cli_exits_two_for_an_unknown_format_before_reading_its_fields() {
    let out = cli(&json!({"format":2,"different_field":0}));
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).starts_with("Unsupported ledger format.\nusage:"));
}

#[test]
fn a_second_statement_keeps_source_lines_and_never_selects_a_conflicting_amount() {
    let first=b"Receipt,Date,Paid In,Details,Withdrawn\nQK00000001,02-11-2026 08:15:00,10.50,,\nQK00000002,02-11-2026 08:15:00,2.51,,\nQK00000003,02-11-2026 08:15:00,4.00,,\n";
    let second=b"Receipt,Date,Paid In,Details,Withdrawn\nQK00000002,02-11-2026 08:15:00,2.50,,\nQK00000001,02-11-2026 08:15:00,10.50,,\nQK00000020,03-11-2026 08:15:00,,Reversal for QK00000003,-4.00\n";
    let input=serde_json::from_value(json!({"format":2,"from":"2026-11-02","to":"2026-11-02",
        "ranges":[["2026-11-02","2026-11-02"],["2026-11-02","2026-11-02"]],"codes":["QK00000001","QK00000002","QK00000003"],"payments":[],"ignored":[]})).unwrap();
    let report = statement_reconciler::reconcile_pair([first, second], 100, Nairobi, input).unwrap();
    assert_eq!(report["statement_total"], "14.50");
    assert_eq!(report["statement_count"], 2);
    assert_eq!(
        report["overlaps"][0]["sources"],
        json!([{"file":1,"row":2,"kind":"credit","amount":"10.50"},{"file":2,"row":3,"kind":"credit","amount":"10.50"}])
    );
    assert_eq!(report["review_receipts"][0]["different_amounts"], true);
    assert_eq!(report["review_receipts"][1]["reversal"], true);
    assert_eq!(report["not_recorded"].as_array().unwrap().len(), 1);
}

fn pair_report(first: &str, second: &str, ranges: Value, codes: Value) -> Result<Value, String> {
    let header = "Receipt,Date,Paid In,Details,Withdrawn\n";
    let first = format!("{header}{first}");
    let second = format!("{header}{second}");
    let ledger = serde_json::from_value(json!({"format":2,"from":"2026-11-02","to":"2026-11-02",
        "ranges":ranges,"codes":codes,"payments":[],"ignored":[]}))
    .unwrap();
    statement_reconciler::reconcile_pair([first.as_bytes(), second.as_bytes()], 100, Nairobi, ledger)
}

#[test]
fn conflicting_amounts_alone_have_no_chosen_total_or_missing_payment_finding() {
    let a = "QK00000001,02-11-2026 08:15:00,0.01,,\n";
    let b = "QK00000001,02-11-2026 08:15:00,0.02,,\n";
    let range = json!([["2026-11-02", "2026-11-02"], ["2026-11-02", "2026-11-02"]]);
    for files in [[a, b], [b, a]] {
        let r = pair_report(files[0], files[1], range.clone(), json!(["QK00000001"])).unwrap();
        assert_eq!(r["statement_total"], "0.00");
        assert_eq!(r["statement_count"], 0);
        assert_eq!(r["not_recorded"], json!([]));
        assert!(has_findings(&r));
        assert_eq!(r["review_receipts"][0]["sources"].as_array().unwrap().len(), 2);
    }
}

#[test]
fn accepts_a_reversal_only_second_file_without_extending_payment_coverage() {
    let r = pair_report(
        "QK00000001,02-11-2026 08:15:00,5.35,,\n",
        "QK00000020,05-11-2026 10:00:00,,Reversal for QK00000001,-5.35\n",
        json!([["2026-11-02", "2026-11-02"]]),
        json!(["QK00000001"]),
    )
    .unwrap();
    assert_eq!(r["statement_total"], "5.35");
    assert_eq!(r["to"], "2026-11-02");
    assert_eq!(r["not_recorded"], json!([]));
    assert_eq!(r["review_receipts"][0]["sources"][1]["file"], 2);
}

#[test]
fn missing_receipts_keep_the_original_file_and_record_even_when_record_numbers_coincide() {
    let a = "QK00000001,02-11-2026 08:15:00,5.00,,\nQK00000002,02-11-2026 08:16:00,9.00,,\nQK00000003,02-11-2026 08:17:00,3.00,,\n";
    let b = "QK00000001,02-11-2026 08:15:00,5.00,,\nQK00000004,02-11-2026 08:16:00,4.00,,\n";
    let report = pair_report(
        a,
        b,
        json!([["2026-11-02", "2026-11-02"], ["2026-11-02", "2026-11-02"]]),
        json!(["QK00000001", "QK00000002", "QK00000003", "QK00000004"]),
    )
    .unwrap();
    assert_eq!(
        report["not_recorded"],
        json!([
            {"receipt":"QK00000001","amount":"5.00","file":1,"row":2},
            {"receipt":"QK00000002","amount":"9.00","file":1,"row":3},
            {"receipt":"QK00000003","amount":"3.00","file":1,"row":4},
            {"receipt":"QK00000004","amount":"4.00","file":2,"row":3}
        ])
    );
}

#[test]
fn a_repeat_within_either_file_of_a_shared_receipt_is_counted_once_and_all_three_rows_are_flagged() {
    let line = "QK00000001,02-11-2026 08:15:00,5.00,,\n";
    let twice = line.repeat(2);
    for (a, b, source_rows) in [
        (twice.as_str(), line, vec![(1, 2), (1, 3), (2, 2)]),
        (line, twice.as_str(), vec![(1, 2), (2, 2), (2, 3)]),
    ] {
        let report = pair_report(
            a,
            b,
            json!([["2026-11-02", "2026-11-02"], ["2026-11-02", "2026-11-02"]]),
            json!(["QK00000001"]),
        )
        .unwrap();
        assert!(has_findings(&report));
        assert_eq!(report["statement_total"], "5.00");
        assert_eq!(report["overlaps"], json!([]));
        let item = &report["review_receipts"][0];
        assert_eq!(item["repeated_in_file"], true);
        let expected: Vec<_> = source_rows
            .into_iter()
            .map(|(file, row)| json!({"file":file,"row":row,"amount":"5.00","kind":"credit"}))
            .collect();
        assert_eq!(item["sources"], json!(expected));
    }
}

#[test]
fn conflicting_receipts_identify_all_recorded_payments_even_when_a_reversal_is_present() {
    let a = b"Receipt,Date,Paid In,Details,Withdrawn\nQK00000002,02-11-2026 09:00:00,900.00,,\n";
    let b = b"Receipt,Date,Paid In,Details,Withdrawn\nQK00000002,02-11-2026 09:00:00,901.00,,\nQK00000020,03-11-2026 08:15:00,,Reversal for QK00000002,-901.00\n";
    let input = serde_json::from_value(json!({"format":2,"from":"2026-11-02","to":"2026-11-02","ranges":[["2026-11-02","2026-11-02"],["2026-11-02","2026-11-02"]],
        "codes":["QK00000002"],"payments":[{"id":17,"code":"QK00000002","amount":"950.00","in_period":true},{"id":23,"code":"QK00000002","amount":"2.50","in_period":false}],"ignored":[]})).unwrap();
    let report = statement_reconciler::reconcile_pair([a, b], 100, Nairobi, input).unwrap();
    assert_eq!(report["statement_total"], "0.00");
    assert_eq!(report["recorded_total"], "950.00");
    assert_eq!(report["review_receipts"][0]["payment_ids"], json!([17, 23]));
    assert_eq!(report["reversed_but_recorded"][0]["recorded"], "952.50");
}

#[test]
fn pair_and_json_options_work_in_either_order() {
    let mut data = portal_ledger();
    data["format"] = json!(2);
    let range = json!([data["from"], data["to"]]);
    data["ranges"] = json!([range, range]);
    let run = |flags: [&str; 2]| cli_with(&[flags[0], flags[1], PORTAL, PORTAL, "10000", "Africa/Nairobi", "-"], &data);
    let first = run(["--json", "--pair"]);
    let second = run(["--pair", "--json"]);
    assert_eq!(first.status.code(), Some(0), "{}", String::from_utf8_lossy(&first.stderr));
    assert_eq!(first.status.code(), second.status.code());
    assert_eq!(first.stdout, second.stdout);
}
