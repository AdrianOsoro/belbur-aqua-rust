//! Parity with the app: every allocation in `fixtures/app-allocations.json` was made by the PHP code
//! (`PaymentService`, `PaymentReversalService`, `ReconnectionService`, `MeterReadingCorrectionService`), in the
//! app's own tests. The export of each test's data is kept as it came out of `App\Queries\AllocationCheckExport`,
//! so the checker must find nothing in any of them.
//!
//! To refresh it, run belbur-aqua's tests with the export hook described in this crate's README.

use allocation_checker::{Export, check};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
struct Case {
    test: String,
    export: Value,
}

fn cases() -> Vec<Case> {
    serde_json::from_str(include_str!("fixtures/app-allocations.json")).expect("the fixture is JSON")
}

fn export(value: &Value) -> Export {
    serde_json::from_value(value.clone()).expect("an app export")
}

#[test]
fn finds_nothing_in_what_the_app_did_in_its_tests() {
    let (mut customers, mut steps) = (0, 0);
    for case in cases() {
        let report = check(&export(&case.export)).unwrap_or_else(|e| panic!("{}: {}", case.test, e.0));
        assert!(report.findings.is_empty(), "{}: {:#?}", case.test, report.findings);
        customers += report.customers_checked;
        steps += report.steps_checked;
    }
    // Every customer whose money the app alone moved, and every oldest-first step it made for them.
    assert_eq!((customers, steps), (258, 377));
}

const AT: &str = "2026-12-01T07:00:00.000000Z";

fn at(hour: u32) -> String {
    format!("2026-12-01T{hour:02}:00:00.000000Z")
}

fn bill(id: i64, date: &str, due: &str) -> Value {
    json!({"type": "bill_id", "id": id, "customer_id": 1, "date": date, "amount": "1000.00", "due_date": due, "brought_forward": false,
        "void": false, "fifo": true, "created_at": AT, "changes": [], "undone_at": null, "cancelled_at": null, "approvals": []})
}

fn payment(id: i64, amount: &str, hour: u32) -> Value {
    json!({"id": id, "customer_id": 1, "amount": amount, "paid_at": at(hour), "created_at": at(hour), "reversed_at": null})
}

/// Two bills of KES 1,000, October's due first; a payment of 1,500 at 08:00 spread oldest first; a payment of 500 at
/// 09:00 settling November.
fn spread() -> Value {
    json!({
        "format": 1, "check_since": null,
        "payments": [payment(1, "1500.00", 8), payment(2, "500.00", 9)],
        "charges": [bill(10, "2026-10-01", "2026-10-16"), bill(11, "2026-11-01", "2026-11-16")],
        "allocations": [
            {"id": 100, "payment_id": 1, "type": "bill_id", "target_id": 10, "amount": "1000.00"},
            {"id": 101, "payment_id": 1, "type": "bill_id", "target_id": 11, "amount": "500.00"},
            {"id": 102, "payment_id": 2, "type": "bill_id", "target_id": 11, "amount": "500.00"},
        ],
        "increases": [
            {"id": 1, "allocation_id": 100, "amount": "1000.00", "mode": "FIFO", "at": at(8)},
            {"id": 2, "allocation_id": 101, "amount": "500.00", "mode": "FIFO", "at": at(8)},
            {"id": 3, "allocation_id": 102, "amount": "500.00", "mode": "FIFO", "at": at(9)},
        ],
        "decreases": [],
    })
}

fn kinds(value: &Value) -> Vec<&'static str> {
    check(&export(value)).unwrap().findings.iter().map(|f| f.kind).collect()
}

#[test]
fn a_spread_the_app_would_make_checks_out() {
    let report = check(&export(&spread())).unwrap();
    assert_eq!((report.customers_checked, report.steps_checked, report.findings.len()), (1, 3, 0));
}

#[test]
fn finds_money_added_outside_the_app() {
    let mut value = spread();
    value["allocations"][2]["amount"] = "600.00".into();
    assert_eq!(kinds(&value), ["history"]);
}

#[test]
fn finds_the_newer_bill_paid_first() {
    let mut value = spread();
    // The first payment went to November before October.
    value["increases"][0]["allocation_id"] = 101.into();
    value["increases"][1]["allocation_id"] = 100.into();
    value["allocations"][0]["amount"] = "500.00".into();
    value["allocations"][1]["amount"] = "1000.00".into();
    value["increases"][2]["allocation_id"] = 102.into();
    value["allocations"][2] = json!({"id": 102, "payment_id": 2, "type": "bill_id", "target_id": 10, "amount": "500.00"});
    let found = kinds(&value);
    assert!(found.contains(&"charge_ahead"), "{found:?}");
}

#[test]
fn a_bill_not_yet_due_waits_its_turn() {
    let mut value = spread();
    // October not yet due on 1 Dec (Nairobi): November first is right.
    value["charges"][0]["due_date"] = "2026-12-05".into();
    value["increases"][0]["allocation_id"] = 101.into();
    value["increases"][1]["allocation_id"] = 100.into();
    value["allocations"][0]["amount"] = "500.00".into();
    value["allocations"][1]["amount"] = "1000.00".into();
    value["allocations"][2] = json!({"id": 102, "payment_id": 2, "type": "bill_id", "target_id": 10, "amount": "500.00"});
    assert_eq!(kinds(&value), Vec::<&str>::new());
}

#[test]
fn finds_a_newer_payment_used_while_an_older_one_had_money() {
    let mut value = spread();
    // With KES 1,600 the first payment's own step to November should also have moved 600, not 500.
    value["payments"][0]["amount"] = "1600.00".into();
    assert_eq!(kinds(&value), ["amount", "older_payment"]);
}

#[test]
fn finds_a_step_that_moved_too_little() {
    let mut value = spread();
    value["payments"][1]["amount"] = "600.00".into();
    value["allocations"][2]["amount"] = "400.00".into();
    value["increases"][2]["amount"] = "400.00".into();
    assert_eq!(kinds(&value), ["amount"]);
}

#[test]
fn finds_a_charge_paid_beyond_its_amount() {
    let mut value = spread();
    value["payments"][1]["amount"] = "700.00".into();
    value["allocations"][2]["amount"] = "700.00".into();
    value["increases"][2]["amount"] = "700.00".into();
    let found = kinds(&value);
    assert!(found.contains(&"over_allocated") && found.contains(&"amount"), "{found:?}");
}

#[test]
fn does_not_judge_what_an_administrator_chose() {
    let mut value = spread();
    for i in 0..2 {
        value["increases"][i]["mode"] = "ADMIN_TARGET".into();
    }
    value["increases"][0]["allocation_id"] = 101.into();
    value["increases"][1]["allocation_id"] = 100.into();
    value["allocations"][0]["amount"] = "500.00".into();
    value["allocations"][1]["amount"] = "1000.00".into();
    value["allocations"][2] = json!({"id": 102, "payment_id": 2, "type": "bill_id", "target_id": 10, "amount": "500.00"});
    assert_eq!(kinds(&value), Vec::<&str>::new());
}

#[test]
fn a_step_in_the_same_second_as_a_reversal_is_not_judged_on_a_guess() {
    let mut value = spread();
    // Reversed in the second of its own step: it may have come just after.
    value["payments"][1]["reversed_at"] = at(9).into();
    assert_eq!(kinds(&value), Vec::<&str>::new());
    value["payments"][1]["reversed_at"] = "2026-12-01T08:59:59.000000Z".into();
    assert_eq!(kinds(&value), ["reversed_payment"]);
}

#[test]
fn replays_a_decrease_and_what_followed() {
    let mut value = spread();
    // The second payment's allocation was taken back to 0 at 10:00 and made again at 11:00.
    value["decreases"] = json!([{"id": 1, "allocation_id": 102, "previous": "500.00", "new": "0.00", "at": at(10)}]);
    value["increases"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": 4, "allocation_id": 102, "amount": "500.00", "mode": "FIFO", "at": at(11)}));
    assert_eq!(kinds(&value), Vec::<&str>::new());
    value["decreases"][0]["previous"] = "400.00".into();
    assert_eq!(kinds(&value), ["history"]);
}

#[test]
fn leaves_out_customers_it_cannot_replay() {
    let mut value = spread();
    value["reversed_readings"] = json!([{"customer_id": 1, "at": at(12)}]);
    let report = check(&export(&value)).unwrap();
    assert_eq!((report.customers_checked, report.skipped.len()), (0, 1));

    let mut value = spread();
    value["check_since"] = at(9).into();
    let report = check(&export(&value)).unwrap();
    assert_eq!((report.customers_checked, report.skipped[0].count), (0, 1));
}

#[test]
fn refuses_another_format_and_a_bad_amount() {
    let mut value = spread();
    value["format"] = 2.into();
    assert!(check(&export(&value)).is_err());
    let mut value = spread();
    value["payments"][0]["amount"] = "15.001".into();
    assert!(check(&export(&value)).is_err());
}
