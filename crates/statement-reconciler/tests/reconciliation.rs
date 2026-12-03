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

#[test]
fn refuses_incomplete_ledger_scope_duplicate_payments_and_invalid_amounts() {
    let mut ledger = ledger();
    for (field, bad) in [("from", json!("2026-11-01")), ("codes", json!([])), ("format", json!(2))] {
        let mut invalid = ledger.clone();
        invalid[field] = bad;
        assert!(run(invalid).is_err());
    }
    ledger["payments"][1]["id"] = json!(1);
    assert!(run(ledger.clone()).is_err());
    ledger["payments"][1]["id"] = json!(2);
    ledger["payments"][1]["amount"] = json!("99.123");
    assert!(run(ledger).is_err());
}
