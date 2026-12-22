//! Parity with the app: every estimate in `fixtures/app-estimates.json` was made by the PHP code
//! (`EstimationService`), in the app's own estimate tests. The export of each test's data is kept as it came
//! out of `App\Queries\EstimateCheckExport`, so the checker must agree with every estimate in it.
//!
//! To refresh it, run belbur-aqua's estimate tests with the export hook described in this crate's README.

use estimate_checker::{Export, check};
use serde::Deserialize;

#[derive(Deserialize)]
struct Case {
    test: String,
    export: serde_json::Value,
}

fn cases() -> Vec<Case> {
    serde_json::from_str(include_str!("fixtures/app-estimates.json")).expect("the fixture is JSON")
}

fn export(value: &serde_json::Value) -> Export {
    serde_json::from_value(value.clone()).expect("an app export")
}

#[test]
fn agrees_with_every_estimate_the_app_made_in_its_tests() {
    let (mut checked, mut skipped) = (0, 0);
    for case in cases() {
        let report = check(&export(&case.export)).unwrap_or_else(|e| panic!("{}: {}", case.test, e.0));
        assert!(report.findings.is_empty(), "{}: {:#?}", case.test, report.findings);
        checked += report.checked;
        skipped += report.skipped.iter().map(|s| s.count).sum::<usize>();
    }
    // Every estimate is checked except those the tests went on to lower or replace with an actual reading.
    assert_eq!((checked, skipped), (34, 8));
}

#[test]
fn finds_an_estimate_a_hundredth_of_a_cubic_metre_off() {
    let case = cases()
        .into_iter()
        .find(|c| c.test.contains("raises an estimate as much as"))
        .expect("the zone case");
    let mut value = case.export;
    let estimate = value["readings"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|r| r["estimated"] == true)
        .unwrap();
    let right = estimate["reading_value"].as_str().unwrap().to_owned();
    let (whole, fraction) = right.split_once('.').unwrap();
    let units: i64 = format!("{whole}{fraction}").parse::<i64>().unwrap() + 100;
    estimate["reading_value"] = format!("{}.{:04}", units / 10_000, units % 10_000).into();

    let report = check(&export(&value)).unwrap();
    assert_eq!(report.findings.len(), 1);
    let finding = &report.findings[0];
    assert_eq!((finding.kind, finding.checker.as_deref()), ("different", Some(right.as_str())));
    assert!(finding.detail.contains("% as the"), "{}", finding.detail);
}

#[test]
fn skips_an_estimate_whose_history_was_corrected_since() {
    let case = cases()
        .into_iter()
        .find(|c| c.test.contains("bills an unread meter on its recent average"))
        .expect("the plain case");
    let mut value = case.export;
    let estimate_created = value["readings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["estimated"] == true)
        .unwrap()["created_at"]
        .clone();
    let earlier = value["readings"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|r| r["estimated"] == false)
        .unwrap();
    earlier["corrected_at"] = "2999-01-01T00:00:00.000000Z".into();
    assert!(estimate_created.as_str().unwrap() < "2999");

    let report = check(&export(&value)).unwrap();
    assert!(report.findings.is_empty());
    assert_eq!(report.checked, 0);
    assert_eq!(report.skipped[0].count, 1);
}

#[test]
fn refuses_another_format() {
    let mut value = cases().remove(0).export;
    value["format"] = 2.into();
    assert!(check(&export(&value)).is_err());
}
