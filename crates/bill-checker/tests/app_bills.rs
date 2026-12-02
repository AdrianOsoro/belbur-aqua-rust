//! Bills made by the real PHP billing code (`tests/Feature/BillCheckExportTest.php` in belbur-aqua writes this
//! export when BILL_CHECK_FIXTURE_OUT is set): monthly bills in both bands, a two-month bill whose band comes
//! from the truncated average, and a charge of exactly half a cent. The checker must agree with all of them.

#[test]
fn agrees_with_every_bill_the_app_made() {
    let text = include_str!("fixtures/app-bills.json");
    let export: bill_checker::Export = serde_json::from_str(text).unwrap();
    let report = bill_checker::check(&export).unwrap();

    assert_eq!(report.bills_checked, 9);
    assert!(report.findings.is_empty(), "{:#?}", report.findings);
    assert!(
        export.bills.iter().any(|b| b.months_covered > 1),
        "the fixture should include a bill for more than one month"
    );
    assert!(
        export.bills.iter().any(|b| b.consumption_charge == "2100.05"),
        "the fixture should include the half-cent bill"
    );
}
