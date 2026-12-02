//! Finds what a single month's check cannot see in a meter's billing history. The app's data health checks
//! already flag a meter stuck at zero (`ZeroConsumption`) and one month far above usual (`UnusualConsumption`);
//! this looks at the whole history for three patterns they miss:
//!
//! - **swapped digits**: a reading that only makes sense with two neighbouring digits swapped (1425 typed
//!   for 1245): exactly one such swap fits the meter's usual use (and the next reading, when there is one).
//!   UnusualConsumption flags the month; this says which figure was most likely meant. It is nearly always the
//!   latest reading: the next round's true reading would be lower than the typo, which the app refuses.
//! - **sustained drop**: use fell well below the meter's own usual and stayed there (12 → 2 m³ a month): a
//!   slowing meter, a bypass, or an empty house. Use near zero is left to `ZeroConsumption`.
//! - **steady climb**: use rose every month for four months or more, to at least twice where it started: a
//!   leak on the customer's side.
//!
//! It only reads an export (`php artisan meters:export-history`) and writes findings; the app shows them on the
//! data health page. Estimated bills are never taken as a meter's real use.

use serde::{Deserialize, Serialize};
use serde_json::json;

pub const FORMAT: u32 = 1;

/// Bills before a reading that say what "usual" is for the swapped-digit check (at least three needed).
const USUAL_FROM: usize = 6;
/// Months of a drop, and the months before it compared with.
const RECENT: usize = 3;
const BEFORE: usize = 6;
/// A climb: at least this many bills in a row, each above the one before.
const CLIMB_BILLS: usize = 4;

#[derive(Debug, Deserialize)]
pub struct Export {
    pub format: u32,
    pub installations: Vec<Installation>,
}

#[derive(Debug, Deserialize)]
pub struct Installation {
    pub installation_id: u64,
    pub connection_id: u64,
    /// "CON-0042 / meter M-17", as the data health page shows it.
    pub reference: String,
    /// Oldest first.
    pub bills: Vec<Bill>,
}

#[derive(Debug, Deserialize)]
pub struct Bill {
    /// The billing month, "2026-11-01".
    pub period: String,
    pub previous: String,
    pub reading: String,
    pub months: u32,
    pub estimated: bool,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Finding {
    pub installation_id: u64,
    pub connection_id: u64,
    pub reference: String,
    pub kind: &'static str,
    /// The billing month it shows from.
    pub period: String,
    /// Said for the office, in a sentence.
    pub detail: String,
    pub evidence: serde_json::Value,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub format: u32,
    pub installations_checked: usize,
    pub findings: Vec<Finding>,
}

#[derive(Debug, PartialEq)]
pub struct Invalid(pub String);

pub fn check(export: &Export) -> Result<Report, Invalid> {
    if export.format != FORMAT {
        return Err(Invalid(format!("this reads export format {FORMAT}, not {}", export.format)));
    }
    let mut findings = Vec::new();
    for installation in &export.installations {
        let bills = parse(installation)?;
        let mut found = |kind: &'static str, period: &str, detail: String, evidence: serde_json::Value| {
            findings.push(Finding {
                installation_id: installation.installation_id,
                connection_id: installation.connection_id,
                reference: installation.reference.clone(),
                kind,
                period: period.to_owned(),
                detail,
                evidence,
            });
        };
        if let Some((at, likely, usual)) = swapped_digits(&bills) {
            let bill = &bills[at];
            let next = bills.get(at + 1).filter(|b| !b.estimated);
            found(
                "swapped_digits",
                bill.period,
                format!(
                    "The {} reading {} reads like {} with two digits swapped: {} fits this meter's usual {} m³ a month{}. Check the dial or the photo, then correct the reading.",
                    month(bill.period),
                    show(bill.reading),
                    show(likely),
                    show(likely),
                    one_decimal(usual),
                    if next.is_some() {
                        ", and the next reading follows on from it"
                    } else {
                        ""
                    },
                ),
                json!({ "reading": show(bill.reading), "likely": show(likely), "usual_use": round1(usual) }),
            );
        }
        if let Some((from, before, after)) = sustained_drop(&bills) {
            found(
                "sustained_drop",
                from,
                format!(
                    "Use fell from about {} to about {} m³ a month in {} and has stayed low: a slowing or stuck meter, a bypass, or an empty house.",
                    one_decimal(before),
                    one_decimal(after),
                    month(from)
                ),
                json!({ "usual_before": round1(before), "usual_since": round1(after) }),
            );
        }
        if let Some((from, count, first, last)) = steady_climb(&bills) {
            found(
                "steady_climb",
                from,
                format!(
                    "Use has risen every month for {count} months, from {} to {} m³ a month since {}: a leak on the customer's side?",
                    one_decimal(first),
                    one_decimal(last),
                    month(from)
                ),
                json!({ "months": count, "from": round1(first), "to": round1(last) }),
            );
        }
    }
    Ok(Report {
        format: FORMAT,
        installations_checked: export.installations.len(),
        findings,
    })
}

/// One bill with its readings as whole ten-thousandths of a m³.
struct Read<'a> {
    period: &'a str,
    previous: i64,
    reading: i64,
    months: u32,
    estimated: bool,
}

impl Read<'_> {
    /// m³ a month.
    fn use_per_month(&self) -> f64 {
        per_month(self.reading - self.previous, self.months)
    }
}

fn per_month(ten_thousandths: i64, months: u32) -> f64 {
    ten_thousandths as f64 / 10_000.0 / f64::from(months.max(1))
}

fn parse(installation: &Installation) -> Result<Vec<Read<'_>>, Invalid> {
    installation
        .bills
        .iter()
        .map(|b| {
            let number = |text: &str| {
                reading(text).ok_or_else(|| Invalid(format!("installation {}: {text:?} is not a reading", installation.installation_id)))
            };
            Ok(Read {
                period: &b.period,
                previous: number(&b.previous)?,
                reading: number(&b.reading)?,
                months: b.months,
                estimated: b.estimated,
            })
        })
        .collect()
}

/// The latest reading that only makes sense with two neighbouring digits swapped: (its index, the likely
/// figure, the usual use it was measured against).
fn swapped_digits(bills: &[Read]) -> Option<(usize, i64, f64)> {
    for at in (0..bills.len()).rev() {
        let bill = &bills[at];
        if bill.estimated {
            continue;
        }
        let earlier: Vec<f64> = bills[..at]
            .iter()
            .rev()
            .filter(|b| !b.estimated)
            .take(USUAL_FROM)
            .map(Read::use_per_month)
            .collect();
        if earlier.len() < 3 {
            continue;
        }
        let usual = median(&earlier);
        let normal = |used: f64| used >= 0.0 && (used - usual).abs() <= (0.6 * usual).max(3.0);
        let next = bills.get(at + 1).filter(|b| !b.estimated);
        let now_normal = normal(bill.use_per_month()) && next.is_none_or(|n| normal(n.use_per_month()));
        // A slip of the thumb is one odd month: the month before it must be ordinary (a meter whose use has
        // changed for good is not mistyped every month).
        let before_normal = bills[..at]
            .iter()
            .rev()
            .find(|b| !b.estimated)
            .is_some_and(|b| normal(b.use_per_month()));
        if now_normal || !before_normal {
            continue;
        }
        // Every figure two neighbouring digits apart; the one that makes this month and the next both usual.
        let fits: Vec<i64> = neighbour_swaps(bill.reading)
            .into_iter()
            .filter(|&v| v >= bill.previous)
            .filter(|&v| normal(per_month(v - bill.previous, bill.months)))
            .filter(|&v| next.is_none_or(|n| n.reading >= v && normal(per_month(n.reading - v, n.months))))
            .collect();
        if let [likely] = fits[..] {
            return Some((at, likely, usual));
        }
    }
    None
}

/// The reading with each pair of neighbouring digits of its whole part swapped (never giving it a leading 0).
fn neighbour_swaps(reading: i64) -> Vec<i64> {
    let (whole, fraction) = (reading / 10_000, reading % 10_000);
    let digits: Vec<u8> = whole.to_string().into_bytes();
    let mut swaps = Vec::new();
    for i in 0..digits.len().saturating_sub(1) {
        if digits[i] == digits[i + 1] || (i == 0 && digits[1] == b'0') {
            continue;
        }
        let mut swapped = digits.clone();
        swapped.swap(i, i + 1);
        let value: i64 = std::str::from_utf8(&swapped).expect("digits").parse().expect("digits");
        swaps.push(value * 10_000 + fraction);
    }
    swaps
}

/// (the first month of the drop, usual use before, usual use since) when the last three actual bills all sit
/// far below the six before them, and are not simply zero (ZeroConsumption's).
fn sustained_drop<'a>(bills: &[Read<'a>]) -> Option<(&'a str, f64, f64)> {
    let actual: Vec<&Read> = bills.iter().filter(|b| !b.estimated).collect();
    if actual.len() < RECENT + BEFORE {
        return None;
    }
    let recent: Vec<f64> = actual[actual.len() - RECENT..].iter().map(|b| b.use_per_month()).collect();
    let before: Vec<f64> = actual[actual.len() - RECENT - BEFORE..actual.len() - RECENT]
        .iter()
        .map(|b| b.use_per_month())
        .collect();
    let (usual_before, usual_since) = (median(&before), median(&recent));
    let highest_since = recent.iter().copied().fold(f64::MIN, f64::max);
    let all_zero = recent.iter().all(|&u| u < 0.1);
    (usual_before >= 3.0 && usual_since < 0.3 * usual_before && highest_since < 0.5 * usual_before && !all_zero)
        .then(|| (actual[actual.len() - RECENT].period, usual_before, usual_since))
}

/// (the month it started, bills in the climb, use then, use now) when the latest actual bills rose every month.
fn steady_climb<'a>(bills: &[Read<'a>]) -> Option<(&'a str, usize, f64, f64)> {
    let actual: Vec<&Read> = bills.iter().filter(|b| !b.estimated).collect();
    let uses: Vec<f64> = actual.iter().map(|b| b.use_per_month()).collect();
    let mut start = uses.len().checked_sub(1)?;
    while start > 0 && uses[start - 1] < uses[start] {
        start -= 1;
    }
    let count = uses.len() - start;
    let (first, last) = (uses[start], uses[uses.len() - 1]);
    (count >= CLIMB_BILLS && last >= 2.0 * first.max(0.5) && last - first >= 5.0).then(|| (actual[start].period, count, first, last))
}

fn median(values: &[f64]) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let middle = sorted.len() / 2;
    if sorted.len() % 2 == 1 {
        sorted[middle]
    } else {
        (sorted[middle - 1] + sorted[middle]) / 2.0
    }
}

/// "1245.0000" → 12_450_000.
fn reading(text: &str) -> Option<i64> {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    if whole.is_empty() || fraction.len() > 4 || !whole.bytes().chain(fraction.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(whole.parse::<i64>().ok()? * 10_000 + format!("{fraction:0<4}").parse::<i64>().ok()?)
}

/// 12_450_000 → "1245", 125_000 → "12.5".
fn show(ten_thousandths: i64) -> String {
    let text = format!("{}.{:04}", ten_thousandths / 10_000, ten_thousandths % 10_000);
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn round1(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

fn one_decimal(value: f64) -> String {
    let text = format!("{value:.1}");
    text.strip_suffix(".0").map(str::to_owned).unwrap_or(text)
}

/// "2026-11-01" → "November 2026".
fn month(period: &str) -> String {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let year = period.get(..4).unwrap_or(period);
    let index = period
        .get(5..7)
        .and_then(|m| m.parse::<usize>().ok())
        .filter(|m| (1..=12).contains(m));
    index.map_or_else(|| period.to_owned(), |m| format!("{} {year}", MONTHS[m - 1]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A meter's bills from monthly readings, starting January 2026.
    fn meter(readings: &[(&str, bool)]) -> Installation {
        let mut previous = "1000".to_owned();
        let bills = readings
            .iter()
            .enumerate()
            .map(|(i, (value, estimated))| {
                let bill = Bill {
                    period: format!("{}-{:02}-01", 2025 + (i / 12) as i32, i % 12 + 1),
                    previous: previous.clone(),
                    reading: (*value).to_owned(),
                    months: 1,
                    estimated: *estimated,
                };
                previous = (*value).to_owned();
                bill
            })
            .collect();
        Installation {
            installation_id: 1,
            connection_id: 2,
            reference: "CON-2 / meter M-1".into(),
            bills,
        }
    }

    fn kinds(readings: &[(&str, bool)]) -> Vec<(&'static str, String)> {
        check(&Export {
            format: FORMAT,
            installations: vec![meter(readings)],
        })
        .unwrap()
        .findings
        .into_iter()
        .map(|f| (f.kind, f.detail))
        .collect()
    }

    fn actual(values: &[&'static str]) -> Vec<(&'static str, bool)> {
        values.iter().map(|v| (*v, false)).collect()
    }

    #[test]
    fn finds_two_digits_swapped() {
        // About 15 m³ a month; the latest reading, 1245, was typed 1425.
        let found = kinds(&actual(&[
            "1015", "1030", "1045", "1060", "1075", "1090", "1105", "1120", "1135", "1150", "1165", "1180", "1195", "1210", "1230", "1425",
        ]));
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].0, "swapped_digits");
        let expected = "The April 2026 reading 1425 reads like 1245 with two digits swapped: 1245 fits this meter's usual 15 m³ a month. ";
        assert!(found[0].1.starts_with(expected), "{}", found[0].1);

        // A spike no swap explains is not called a typo: UnusualConsumption flags the month on its own.
        let found = kinds(&actual(&[
            "1015", "1030", "1045", "1060", "1075", "1090", "1105", "1120", "1135", "1150", "1165", "1180", "1195", "1210", "1230", "1900",
        ]));
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn says_nothing_about_ordinary_meters() {
        assert!(
            kinds(&actual(&[
                "1012", "1030", "1041", "1060", "1071", "1090", "1099", "1115", "1131", "1144", "1160", "1177"
            ]))
            .is_empty()
        );
    }

    #[test]
    fn finds_a_drop_that_lasts_but_not_one_month_or_zero() {
        let before = ["1012", "1024", "1036", "1048", "1060", "1072"]; // 12 m³ a month
        let mut drop = actual(&before);
        drop.extend(actual(&["1074", "1076", "1078"])); // 2 m³ a month since
        let found = kinds(&drop);
        assert_eq!(found.iter().map(|f| f.0).collect::<Vec<_>>(), ["sustained_drop"]);
        assert!(
            found[0].1.starts_with("Use fell from about 12 to about 2 m³ a month in July 2025"),
            "{}",
            found[0].1
        );

        let mut one_month = actual(&before);
        one_month.extend(actual(&["1074", "1086", "1098"]));
        assert!(kinds(&one_month).is_empty());

        let mut zero = actual(&before);
        zero.extend(actual(&["1072", "1072", "1072"])); // ZeroConsumption's
        assert!(kinds(&zero).is_empty());
    }

    #[test]
    fn finds_use_rising_month_after_month() {
        let found = kinds(&actual(&["1010", "1020", "1030", "1034", "1040", "1048", "1059", "1073"]));
        assert_eq!(found.iter().map(|f| f.0).collect::<Vec<_>>(), ["steady_climb"]);
        assert!(
            found[0].1.starts_with("Use has risen every month for 5 months, from 4 to 14 m³"),
            "{}",
            found[0].1
        );
    }

    #[test]
    fn never_takes_an_estimate_as_real_use() {
        // An estimated month far off is not a swapped digit, and estimates do not make a climb.
        let mut readings = actual(&["1015", "1030", "1045", "1060"]);
        readings.push(("1500", true));
        readings.extend(actual(&["1515"]));
        assert!(kinds(&readings).iter().all(|f| f.0 != "swapped_digits"));
    }

    #[test]
    fn swaps_only_neighbouring_digits_and_never_makes_a_leading_zero() {
        assert_eq!(
            neighbour_swaps(reading("1425").unwrap()),
            [reading("4125").unwrap(), reading("1245").unwrap(), reading("1452").unwrap()]
        );
        assert_eq!(neighbour_swaps(reading("105.5").unwrap()), [reading("150.5").unwrap()]);
    }
}
