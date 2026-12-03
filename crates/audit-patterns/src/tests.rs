//! Each pattern found when it should be, and left alone when there is too little to go on: too few events, no
//! colleagues to compare with, or colleagues who do the same.

use super::*;
use serde_json::{Value, json};

/// Staff 1 and 2 are administrators, 3 a meter agent; each did `work` things in the app (as readings).
fn staff(work: [u64; 3]) -> Value {
    json!([
        { "user_id": 1, "role": "ADMIN", "active": true, "work": w(work[0], 0) },
        { "user_id": 2, "role": "ADMIN", "active": true, "work": w(work[1], 0) },
        { "user_id": 3, "role": "METER_AGENT", "active": true, "work": w(work[2], 0) },
    ])
}

fn w(readings: u64, payments: u64) -> Value {
    json!({ "readings": readings, "payments": payments, "adjustments": 0, "corrections": 0, "offline_resolved": 0, "logged": 0 })
}

fn export(staff: Value, corrections: Vec<Value>, adjustments: Vec<Value>, reversals: Vec<Value>) -> Value {
    json!({ "format": 1, "from": "2026-09-04", "to": "2026-12-02", "approval_threshold_cents": 500_000,
            "staff": staff, "corrections": corrections, "adjustments": adjustments, "reversals": reversals })
}

fn run(value: Value) -> Report {
    let export: Export = serde_json::from_value(value).expect("a valid export");
    check(&export).expect("checks")
}

fn kinds(report: &Report) -> Vec<(u64, &'static str)> {
    report.findings.iter().map(|f| (f.user_id, f.kind)).collect()
}

/// `n` corrections by `by`, lowering a reading (bill down by KES 500 each) on weekday mornings in November.
fn lowered(by: u64, n: usize, first_id: u64) -> Vec<Value> {
    (0..n)
        .map(|i| {
            json!({ "id": first_id + i as u64, "by": by, "at": format!("2026-11-{:02}T10:00:00", 2 + i % 20), "kind": "manual",
                    "previous": 12_340_000, "corrected": 12_040_000, "bill_change_cents": -50_000 })
        })
        .collect()
}

fn adjustment(id: u64, by: u64, kind: &str, cents: i64, at: &str, customer: &str) -> Value {
    json!({ "id": id, "by": by, "at": at, "customer": customer, "kind": kind, "amount_cents": cents })
}

/// `n` credits by `by`, on days 5 to 24 of November at 10:00 (not month end, not night).
fn credits(by: u64, n: usize, first_id: u64) -> Vec<Value> {
    (0..n)
        .map(|i| {
            adjustment(
                first_id + i as u64,
                by,
                "credit",
                20_000,
                &format!("2026-11-{:02}T10:00:00", 5 + i % 20),
                "C-1",
            )
        })
        .collect()
}

fn reversal(payment: u64, recorded_by: Option<u64>, by: u64, recorded_at: &str, at: &str, cents: i64, moved: bool) -> Value {
    json!({ "payment_id": payment, "recorded_by": recorded_by, "recorded_at": recorded_at, "by": by, "at": at,
            "customer": "C-9", "moved": moved, "amount_cents": cents })
}

#[test]
fn quiet_office_finds_nothing() {
    let report = run(export(staff([500, 500, 800]), lowered(1, 2, 1), credits(2, 3, 1), vec![]));
    assert!(report.findings.is_empty());
    assert_eq!(report.staff_checked, 3);
}

#[test]
fn many_downward_corrections_found_against_the_other_administrator() {
    // 12 lowered by staff 1 in 300 things done; 1 by staff 2 in 600.
    let mut corrections = lowered(1, 12, 1);
    corrections.extend(lowered(2, 1, 100));
    let report = run(export(staff([300, 600, 800]), corrections, vec![], vec![]));
    assert_eq!(kinds(&report), vec![(1, "many_downward_corrections")]);
    let f = &report.findings[0];
    assert_eq!(f.money_cents, 600_000);
    assert_eq!(f.events, 12);
    assert_eq!(
        f.detail,
        "Lowered 12 meter readings by correcting them between 4 September 2026 and 2 December 2026; the bills went down by KES 6,000 in all."
    );
    assert!(
        f.reasons[0].starts_with("That is 4.0 corrections lowering a reading for every 100 things they did in the app (300 in all"),
        "{}",
        f.reasons[0]
    );
    assert!(
        f.reasons[0].ends_with("against 0.2 for every 100 by the other administrators (1 in 600)."),
        "{}",
        f.reasons[0]
    );
    assert!(f.reasons.iter().any(|r| r.contains("Worth a look")));
}

#[test]
fn too_few_downward_corrections_say_nothing() {
    // 9 against none: below the minimum of 10, however the rates compare.
    let report = run(export(staff([300, 600, 800]), lowered(1, 9, 1), vec![], vec![]));
    assert!(report.findings.is_empty());
}

#[test]
fn downward_corrections_need_colleagues_to_compare_with() {
    // 30 lowered, but the other administrator did only 50 things: nothing to compare with.
    let report = run(export(staff([300, 50, 800]), lowered(1, 30, 1), vec![], vec![]));
    assert!(report.findings.is_empty());
}

#[test]
fn downward_corrections_at_the_same_rate_as_colleagues_say_nothing() {
    let mut corrections = lowered(1, 12, 1);
    corrections.extend(lowered(2, 20, 100));
    let report = run(export(staff([300, 600, 800]), corrections, vec![], vec![]));
    assert!(report.findings.is_empty());
}

#[test]
fn estimates_trued_up_by_recording_a_reading_are_not_counted() {
    let corrections: Vec<Value> = lowered(1, 15, 1)
        .into_iter()
        .map(|mut c| {
            c["kind"] = json!("estimate_true_up");
            c
        })
        .collect();
    let report = run(export(staff([300, 600, 800]), corrections, vec![], vec![]));
    assert!(report.findings.is_empty());
}

#[test]
fn meter_agents_are_compared_with_meter_agents_only() {
    // The only meter agent has no colleague in that role, so their corrections are compared with nobody.
    let report = run(export(staff([600, 600, 300]), lowered(3, 15, 1), vec![], vec![]));
    assert!(report.findings.is_empty());
}

#[test]
fn many_credits_found_with_the_write_offs_in_them() {
    let mut adjustments = credits(1, 10, 1);
    adjustments.push(adjustment(50, 1, "write_off", 300_000, "2026-11-10T11:00:00", "C-2"));
    adjustments.extend(credits(2, 1, 100));
    let report = run(export(staff([300, 900, 800]), vec![], adjustments, vec![]));
    assert_eq!(kinds(&report), vec![(1, "many_credits")]);
    let f = &report.findings[0];
    assert_eq!(f.money_cents, 500_000);
    assert_eq!(
        f.detail,
        "Gave 11 credits or write-offs between 4 September 2026 and 2 December 2026: KES 5,000 off customers' accounts in all, of which 1 write-off for KES 3,000."
    );
}

#[test]
fn too_few_credits_say_nothing() {
    let report = run(export(staff([300, 900, 800]), vec![], credits(1, 9, 1), vec![]));
    assert!(report.findings.is_empty());
}

#[test]
fn refunds_and_debits_are_not_credits() {
    let adjustments: Vec<Value> = (0..12)
        .map(|i| {
            adjustment(
                i,
                1,
                if i % 2 == 0 { "refund" } else { "debit" },
                10_000,
                "2026-11-10T10:00:00",
                "C-1",
            )
        })
        .collect();
    let report = run(export(staff([300, 900, 800]), vec![], adjustments, vec![]));
    assert!(report.findings.is_empty());
}

fn under_limit(by: u64, cents: &[i64]) -> Vec<Value> {
    cents
        .iter()
        .enumerate()
        .map(|(i, c)| {
            adjustment(
                i as u64 + 1,
                by,
                "write_off",
                *c,
                &format!("2026-11-{:02}T10:00:00", 2 + i),
                &format!("C-{i}"),
            )
        })
        .collect()
}

#[test]
fn write_offs_bunched_just_under_the_approval_limit_found() {
    // Five between KES 4,500 and 4,999.99, one between 4,000 and 4,500, none from 5,000.
    let report = run(export(
        staff([300, 300, 800]),
        vec![],
        under_limit(1, &[480_000, 499_900, 470_000, 455_000, 490_000, 420_000]),
        vec![],
    ));
    assert_eq!(kinds(&report), vec![(1, "just_under_threshold")]);
    let f = &report.findings[0];
    assert_eq!(f.money_cents, 2_394_900);
    assert!(
        f.detail
            .contains("of between KES 4,500 and KES 4,999.99, just under the KES 5,000 that needs another administrator's approval"),
        "{}",
        f.detail
    );
    assert_eq!(
        f.reasons[0],
        "Against 1 between KES 4,000 and KES 4,500, and 0 from KES 5,000 to KES 5,500 (which needed approval)."
    );
    assert_eq!(f.reasons[1], "By kind: 5 write-offs.");
}

#[test]
fn four_just_under_the_limit_say_nothing() {
    let report = run(export(
        staff([300, 300, 800]),
        vec![],
        under_limit(1, &[480_000, 499_900, 470_000, 455_000]),
        vec![],
    ));
    assert!(report.findings.is_empty());
}

#[test]
fn amounts_spread_either_side_of_the_limit_say_nothing() {
    // Five just under, but two just over (which went to approval): that is how amounts fall here, not avoidance.
    let report = run(export(
        staff([300, 300, 800]),
        vec![],
        under_limit(1, &[480_000, 499_900, 470_000, 455_000, 490_000, 510_000, 520_000]),
        vec![],
    ));
    assert!(report.findings.is_empty());
}

#[test]
fn no_limit_to_avoid_without_another_administrator() {
    let mut value = export(
        staff([300, 300, 800]),
        vec![],
        under_limit(1, &[480_000, 499_900, 470_000, 455_000, 490_000]),
        vec![],
    );
    value["staff"][1]["active"] = json!(false);
    assert!(run(value).findings.is_empty());
    let mut value = export(
        staff([300, 300, 800]),
        vec![],
        under_limit(1, &[480_000, 499_900, 470_000, 455_000, 490_000]),
        vec![],
    );
    value["approval_threshold_cents"] = Value::Null;
    assert!(run(value).findings.is_empty());
}

#[test]
fn payment_reversals_count_towards_the_limit_too() {
    let reversals: Vec<Value> = [480_000, 499_900, 470_000, 455_000, 490_000]
        .iter()
        .enumerate()
        .map(|(i, c)| {
            reversal(
                i as u64,
                None,
                1,
                "2026-10-01T09:00:00",
                &format!("2026-11-{:02}T10:00:00", 2 + i),
                *c,
                i == 0,
            )
        })
        .collect();
    let report = run(export(staff([300, 300, 800]), vec![], vec![], reversals));
    assert_eq!(kinds(&report), vec![(1, "just_under_threshold")]);
    assert_eq!(report.findings[0].reasons[1], "By kind: 1 payment move, 4 payment reversals.");
}

#[test]
fn write_offs_split_under_the_limit_for_two_customers_found() {
    let adjustments = vec![
        adjustment(1, 1, "write_off", 300_000, "2026-11-03T10:00:00", "C-7"),
        adjustment(2, 1, "write_off", 250_000, "2026-11-05T15:00:00", "C-7"),
        adjustment(3, 1, "refund", 400_000, "2026-11-10T10:00:00", "C-8"),
        adjustment(4, 1, "refund", 100_000, "2026-11-16T10:00:00", "C-8"),
    ];
    let report = run(export(staff([300, 300, 800]), vec![], adjustments, vec![]));
    assert_eq!(kinds(&report), vec![(1, "split_under_threshold")]);
    let f = &report.findings[0];
    assert_eq!(f.money_cents, 1_050_000);
    assert_eq!(f.events, 4);
    assert_eq!(
        f.reasons[0],
        "C-7: 2 write-offs of KES 3,000 and KES 2,500 on 3 November 2026 and 5 November 2026."
    );
    assert_eq!(
        f.reasons[1],
        "C-8: 2 refunds of KES 4,000 and KES 1,000 on 10 November 2026 and 16 November 2026."
    );
}

#[test]
fn one_split_customer_says_nothing() {
    let adjustments = vec![
        adjustment(1, 1, "write_off", 300_000, "2026-11-03T10:00:00", "C-7"),
        adjustment(2, 1, "write_off", 250_000, "2026-11-05T15:00:00", "C-7"),
    ];
    assert!(run(export(staff([300, 300, 800]), vec![], adjustments, vec![])).findings.is_empty());
}

#[test]
fn parts_more_than_a_week_apart_or_under_the_limit_together_are_not_a_split() {
    let adjustments = vec![
        // Two weeks apart.
        adjustment(1, 1, "write_off", 300_000, "2026-11-01T10:00:00", "C-7"),
        adjustment(2, 1, "write_off", 250_000, "2026-11-15T10:00:00", "C-7"),
        // Together under the limit.
        adjustment(3, 1, "write_off", 200_000, "2026-11-03T10:00:00", "C-8"),
        adjustment(4, 1, "write_off", 200_000, "2026-11-04T10:00:00", "C-8"),
        // A write-off and a refund are not one action split.
        adjustment(5, 1, "write_off", 300_000, "2026-11-03T10:00:00", "C-9"),
        adjustment(6, 1, "refund", 300_000, "2026-11-04T10:00:00", "C-9"),
    ];
    assert!(run(export(staff([300, 300, 800]), vec![], adjustments, vec![])).findings.is_empty());
}

#[test]
fn credits_bunched_at_month_end_found() {
    // 8 on 29 and 30 November (the last 3 days are 28 to 30), 2 mid-month.
    let mut adjustments: Vec<Value> = (0..8)
        .map(|i| adjustment(i, 1, "credit", 50_000, &format!("2026-11-{}T10:00:00", 29 + i % 2), "C-1"))
        .collect();
    adjustments.push(adjustment(20, 1, "credit", 50_000, "2026-11-10T10:00:00", "C-1"));
    adjustments.push(adjustment(21, 1, "credit", 50_000, "2026-10-12T10:00:00", "C-1"));
    let report = run(export(staff([3000, 300, 800]), vec![], adjustments, vec![]));
    assert_eq!(kinds(&report), vec![(1, "month_end_credits")]);
    let f = &report.findings[0];
    assert_eq!(f.money_cents, 400_000);
    assert_eq!(
        f.detail,
        "Gave 8 of their 10 credits and write-offs between 4 September 2026 and 2 December 2026 in the last 3 days of a month: KES 4,000 of KES 5,000."
    );
}

#[test]
fn seven_at_month_end_say_nothing() {
    let adjustments: Vec<Value> = (0..7)
        .map(|i| adjustment(i, 1, "credit", 50_000, "2026-11-30T10:00:00", "C-1"))
        .collect();
    assert!(
        run(export(staff([3000, 300, 800]), vec![], adjustments, vec![]))
            .findings
            .is_empty()
    );
}

#[test]
fn month_end_credits_like_colleagues_say_nothing() {
    // Both administrators do most credits at month end: that is how this office works.
    let mut adjustments: Vec<Value> = (0..8)
        .map(|i| adjustment(i, 1, "credit", 50_000, "2026-11-30T10:00:00", "C-1"))
        .collect();
    adjustments.extend((0..10).map(|i| {
        adjustment(
            100 + i,
            2,
            "credit",
            50_000,
            if i < 7 { "2026-10-31T10:00:00" } else { "2026-10-10T10:00:00" },
            "C-1",
        )
    }));
    assert!(
        run(export(staff([3000, 3000, 800]), vec![], adjustments, vec![]))
            .findings
            .is_empty()
    );
}

fn quick(by: u64, n: usize, first: u64) -> Vec<Value> {
    (0..n)
        .map(|i| {
            reversal(
                first + i as u64,
                Some(by),
                by,
                &format!("2026-11-{:02}T09:00:00", 2 + i),
                &format!("2026-11-{:02}T16:00:00", 3 + i),
                150_000,
                i % 3 == 0,
            )
        })
        .collect()
}

fn with_payments(admin1: u64, admin2: u64) -> Value {
    json!([
        { "user_id": 1, "role": "ADMIN", "active": true, "work": w(100, admin1) },
        { "user_id": 2, "role": "ADMIN", "active": true, "work": w(100, admin2) },
    ])
}

#[test]
fn own_payments_reversed_soon_after_found() {
    let report = run(export(with_payments(60, 400), vec![], vec![], quick(1, 6, 1)));
    assert_eq!(kinds(&report), vec![(1, "quick_reversals")]);
    let f = &report.findings[0];
    assert_eq!(f.money_cents, 900_000);
    assert_eq!(
        f.detail,
        "Reversed or moved 6 payments they had recorded themselves between 4 September 2026 and 2 December 2026, each within 3 days of recording it: KES 9,000 in all (4 reversed, 2 moved to another customer)."
    );
    assert_eq!(
        f.reasons[0],
        "That is 10.0 for every 100 payments they recorded (60 in all), against 0 for every 100 by the other administrators (0 of 400)."
    );
}

#[test]
fn four_quick_reversals_say_nothing() {
    assert!(
        run(export(with_payments(60, 400), vec![], vec![], quick(1, 4, 1)))
            .findings
            .is_empty()
    );
}

#[test]
fn quick_reversals_need_colleagues_who_record_payments() {
    assert!(
        run(export(with_payments(60, 40), vec![], vec![], quick(1, 8, 1)))
            .findings
            .is_empty()
    );
}

#[test]
fn reversing_someone_elses_payment_or_a_week_later_is_not_quick() {
    let mut reversals: Vec<Value> = (0..6)
        .map(|i| reversal(i, Some(2), 1, "2026-11-02T09:00:00", "2026-11-02T10:00:00", 150_000, false))
        .collect();
    reversals.extend((0..6).map(|i| reversal(10 + i, Some(1), 1, "2026-11-02T09:00:00", "2026-11-09T10:00:00", 150_000, false)));
    reversals.extend((0..6).map(|i| reversal(20 + i, None, 1, "2026-11-02T09:00:00", "2026-11-02T10:00:00", 150_000, true)));
    assert!(run(export(with_payments(60, 400), vec![], vec![], reversals)).findings.is_empty());
}

#[test]
fn money_changes_at_night_found() {
    // 5 at night (two after 21:00, three before 06:00), 5 in the day.
    let mut adjustments: Vec<Value> = [
        "2026-11-03T21:30:00",
        "2026-11-04T23:59:00",
        "2026-11-06T02:00:00",
        "2026-11-07T05:59:00",
        "2026-11-08T00:10:00",
    ]
    .iter()
    .enumerate()
    .map(|(i, at)| adjustment(i as u64, 1, "credit", 10_000, at, "C-1"))
    .collect();
    adjustments.extend((0..5).map(|i| adjustment(10 + i, 1, "credit", 10_000, "2026-11-10T06:00:00", "C-1")));
    let report = run(export(staff([3000, 300, 800]), vec![], adjustments, vec![]));
    assert_eq!(kinds(&report), vec![(1, "after_hours")]);
    let f = &report.findings[0];
    assert_eq!(f.money_cents, 50_000);
    assert!(f.detail.starts_with("Made 5 of their 10 changes to money"), "{}", f.detail);
    assert!(
        f.detail.ends_with("between 21:00 and 06:00, Nairobi time: KES 500 in all."),
        "{}",
        f.detail
    );
    assert!(
        f.reasons[0].starts_with("The latest at 00:10 on 8 November 2026 (Nairobi time)."),
        "{}",
        f.reasons[0]
    );
}

#[test]
fn four_at_night_say_nothing() {
    let adjustments: Vec<Value> = (0..4)
        .map(|i| adjustment(i, 1, "credit", 10_000, "2026-11-03T22:00:00", "C-1"))
        .collect();
    assert!(
        run(export(staff([3000, 300, 800]), vec![], adjustments, vec![]))
            .findings
            .is_empty()
    );
}

#[test]
fn night_work_that_is_a_small_share_says_nothing() {
    let mut adjustments: Vec<Value> = (0..5)
        .map(|i| adjustment(i, 1, "credit", 10_000, "2026-11-03T22:00:00", "C-1"))
        .collect();
    adjustments.extend((0..20).map(|i| adjustment(10 + i, 1, "credit", 10_000, "2026-11-10T11:00:00", "C-1")));
    assert!(
        run(export(staff([3000, 300, 800]), vec![], adjustments, vec![]))
            .findings
            .is_empty()
    );
}

#[test]
fn night_work_like_colleagues_says_nothing() {
    let mut adjustments: Vec<Value> = (0..5)
        .map(|i| adjustment(i, 1, "credit", 10_000, "2026-11-03T22:00:00", "C-1"))
        .collect();
    adjustments.extend((0..10).map(|i| {
        adjustment(
            10 + i,
            2,
            "credit",
            10_000,
            if i < 4 { "2026-11-03T22:00:00" } else { "2026-11-03T12:00:00" },
            "C-1",
        )
    }));
    assert!(
        run(export(staff([3000, 3000, 800]), vec![], adjustments, vec![]))
            .findings
            .is_empty()
    );
}

#[test]
fn findings_come_most_money_first() {
    let mut corrections = lowered(1, 12, 1);
    corrections.extend(lowered(2, 1, 100));
    let report = run(export(
        staff([300, 600, 800]),
        corrections,
        under_limit(2, &[480_000, 499_900, 470_000, 455_000, 490_000]),
        vec![],
    ));
    assert_eq!(kinds(&report), vec![(2, "just_under_threshold"), (1, "many_downward_corrections")]);
}

#[test]
fn refuses_another_format_unknown_staff_and_bad_values() {
    let refused = |value: Value| check(&serde_json::from_value::<Export>(value).unwrap()).unwrap_err().0;
    let mut v = export(staff([1, 1, 1]), vec![], vec![], vec![]);
    v["format"] = json!(2);
    assert_eq!(refused(v), "this reads export format 1, not 2");
    assert!(refused(export(staff([1, 1, 1]), lowered(9, 1, 1), vec![], vec![])).contains("staff 9, who is not in the staff list"));
    assert!(
        refused(export(
            staff([1, 1, 1]),
            vec![],
            vec![adjustment(1, 1, "credit", 0, "2026-11-03T10:00:00", "C")],
            vec![]
        ))
        .contains("amounts are above 0")
    );
    assert!(
        refused(export(
            staff([1, 1, 1]),
            vec![],
            vec![adjustment(1, 1, "gift", 10, "2026-11-03T10:00:00", "C")],
            vec![]
        ))
        .contains("unknown kind")
    );
    assert!(
        refused(export(
            staff([1, 1, 1]),
            vec![],
            vec![adjustment(1, 1, "credit", 10, "2026-11-31T10:00:00", "C")],
            vec![]
        ))
        .contains("not YYYY-MM-DDTHH:MM:SS")
    );
    let mut v = export(staff([1, 1, 1]), vec![], vec![], vec![]);
    v["staff"][1]["user_id"] = json!(1);
    assert_eq!(refused(v), "staff 1 is listed twice");
    let mut v = export(staff([1, 1, 1]), vec![], vec![], vec![]);
    v["approval_threshold_cents"] = json!(0);
    assert!(refused(v).contains("must be above 0"));
}

#[test]
fn poisson_tail_matches_known_values() {
    assert!((poisson_tail(0, 3.0) - 1.0).abs() < 1e-12);
    // P(X >= 1 | 1) = 1 - e^-1.
    assert!((poisson_tail(1, 1.0) - (1.0 - (-1.0f64).exp())).abs() < 1e-12);
    // P(X >= 8 | 3) = 0.01190...
    assert!((poisson_tail(8, 3.0) - 0.011_904).abs() < 1e-5);
    // Large expectations neither overflow nor underflow to nonsense.
    assert!(poisson_tail(900, 800.0) < 0.001 && poisson_tail(800, 800.0) > 0.4);
}

#[test]
fn money_reads_as_kenyan_shillings() {
    assert_eq!(kes(0), "KES 0");
    assert_eq!(kes(123_456_789), "KES 1,234,567.89");
    assert_eq!(kes(500_000), "KES 5,000");
    assert_eq!(kes(-50), "KES -0.50");
}

#[test]
fn nairobi_times_are_read_with_month_ends_and_nights() {
    let w = When::parse("2028-02-27T21:00:00").unwrap();
    assert!(w.month_end() && w.night());
    // February 2027 has 28 days: its last three are the 26th to the 28th.
    assert!(When::parse("2027-02-26T12:00:00").unwrap().month_end() && !When::parse("2027-02-25T12:00:00").unwrap().month_end());
    assert!(When::parse("2027-02-26T12:00:00").unwrap().minutes - When::parse("2027-02-25T12:00:00").unwrap().minutes == 1440);
    assert!(When::parse("2027-02-29T12:00:00").is_none());
    assert!(!When::parse("2027-02-26T06:00:00").unwrap().night());
}
