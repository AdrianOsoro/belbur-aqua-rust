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
//! Two more since 0.2, made for short histories (most meters have three or four bills when 0.2 was written, and a
//! meter's own history says little until it has nine):
//!
//! - **fell behind its zone**: use halved or worse over the last two months while the zone's other meters, over
//!   the same months, did not (at least ten of them compared): a slowing meter, a bypass, an empty house. A dry
//!   or wet month moves the whole zone, so it is not taken for a meter's fault.
//! - **guessed readings**: exactly the same use four months running. Real use rarely repeats to the litre, so the
//!   readings may not have been taken from the dial.
//!
//! Every finding says how much water it is about (`water_at_stake`, m³ a month: for swapped digits, in that one
//! bill; none for guessed readings), and findings come most water first, so the office starts at the top.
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
/// Behind the zone: the recent months, the earlier months compared with, and the zone meters needed.
const ZONE_RECENT: usize = 2;
const ZONE_BEFORE: usize = 6;
const ZONE_METERS: usize = 10;
/// Guessed readings: this many actual bills in a row with exactly the same use.
const SAME_BILLS: usize = 4;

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
    /// The zone the connection is in (for comparing with its zone; none: not compared).
    #[serde(default)]
    pub zone: Option<String>,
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
    /// m³ a month the bills may be off by (swapped digits: in that one bill); none when it cannot be said.
    pub water_at_stake: Option<f64>,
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
    let parsed: Vec<Vec<Read>> = export.installations.iter().map(parse).collect::<Result<_, _>>()?;
    let latest = latest_month(&parsed);
    let shares: Vec<Option<Share>> = parsed
        .iter()
        .map(|bills| latest.and_then(|latest| zone_share(bills, latest)))
        .collect();
    let mut zones: std::collections::HashMap<&str, Vec<f64>> = std::collections::HashMap::new();
    for (installation, share) in export.installations.iter().zip(&shares) {
        if let (Some(zone), Some(share)) = (installation.zone.as_deref(), share)
            && share.before >= 1.0
        {
            zones.entry(zone).or_default().push(share.ratio());
        }
    }
    // Each zone's median once (not again for every meter in it).
    let zone_ratios: std::collections::HashMap<&str, (f64, usize)> = zones
        .iter()
        .filter(|(_, r)| r.len() >= ZONE_METERS)
        .map(|(zone, r)| (*zone, (median(r), r.len())))
        .collect();
    let zone_ratio = |zone: &str| zone_ratios.get(zone).copied();

    let mut findings = Vec::new();
    for ((installation, bills), share) in export.installations.iter().zip(&parsed).zip(&shares) {
        let mut found = |kind: &'static str, period: &str, detail: String, stake: Option<f64>, evidence: serde_json::Value| {
            findings.push(Finding {
                installation_id: installation.installation_id,
                connection_id: installation.connection_id,
                reference: installation.reference.clone(),
                kind,
                period: period.to_owned(),
                detail,
                water_at_stake: stake.map(round1),
                evidence,
            });
        };
        if let Some((at, likely, usual)) = swapped_digits(bills) {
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
                Some((bill.reading - likely).abs() as f64 / 10_000.0),
                json!({ "reading": show(bill.reading), "likely": show(likely), "usual_use": round1(usual) }),
            );
        }
        let dropped = sustained_drop(bills);
        if let Some((from, before, after)) = dropped {
            found(
                "sustained_drop",
                from,
                format!(
                    "Use fell from about {} to about {} m³ a month in {} and has stayed low: a slowing or stuck meter, a bypass, or an empty house.",
                    one_decimal(before),
                    one_decimal(after),
                    month(from)
                ),
                Some(before - after),
                json!({ "usual_before": round1(before), "usual_since": round1(after) }),
            );
        }
        // Behind its zone (not when the longer history already says it fell).
        if let (None, Some(share), Some(zone)) = (dropped, share, installation.zone.as_deref())
            && let Some((zone_ratio, compared)) = zone_ratio(zone)
        {
            let expected = share.before * zone_ratio;
            if share.before >= 3.0 && share.since >= 0.1 && share.ratio() <= 0.5 * zone_ratio {
                found(
                    "fell_behind_zone",
                    share.from,
                    format!(
                        "Use fell from about {} to about {} m³ a month in {} while the meters in {zone} as a whole used {}% of what they did before: a slowing or stuck meter, a bypass, or an empty house. Worth a visit.",
                        one_decimal(share.before),
                        one_decimal(share.since),
                        month(share.from),
                        (zone_ratio * 100.0).round() as i64,
                    ),
                    Some((expected - share.since).max(0.0)),
                    json!({ "usual_before": round1(share.before), "usual_since": round1(share.since), "zone": zone,
                            "zone_ratio": (zone_ratio * 100.0).round() / 100.0, "zone_meters": compared }),
                );
            }
        }
        if let Some((from, count, first, last)) = steady_climb(bills) {
            found(
                "steady_climb",
                from,
                format!(
                    "Use has risen every month for {count} months, from {} to {} m³ a month since {}: a leak on the customer's side?",
                    one_decimal(first),
                    one_decimal(last),
                    month(from)
                ),
                Some(last - first),
                json!({ "months": count, "from": round1(first), "to": round1(last) }),
            );
        }
        if let Some((from, each)) = same_use(bills) {
            found(
                "guessed_readings",
                from,
                format!(
                    "Exactly {} m³ used in each of the last {SAME_BILLS} months, from {}: real use rarely repeats to the litre. Check that the meter is being read, not the reading guessed.",
                    show(each),
                    month(from)
                ),
                None,
                json!({ "months": SAME_BILLS, "use": show(each) }),
            );
        }
    }
    // Most water first; those that cannot say how much (guessed readings) last.
    findings.sort_by(|a, b| b.water_at_stake.unwrap_or(-1.0).total_cmp(&a.water_at_stake.unwrap_or(-1.0)));
    Ok(Report {
        format: FORMAT,
        installations_checked: export.installations.len(),
        findings,
    })
}

/// "The last two months" end here for every meter: the latest month with actual bills for at least half as many
/// meters as the busiest month. (Not simply the latest: early in a round only a few meters have this month's bill,
/// and the comparison would go quiet until the round was done.)
fn latest_month<'a>(parsed: &[Vec<Read<'a>>]) -> Option<&'a str> {
    let mut meters: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for bills in parsed {
        for bill in bills.iter().filter(|b| !b.estimated) {
            *meters.entry(bill.period).or_default() += 1;
        }
    }
    let busiest = meters.values().copied().max()?;
    meters
        .iter()
        .rev()
        .find(|(_, count)| **count * 2 >= busiest)
        .map(|(period, _)| *period)
}

/// A meter's use in the last two months against its months before (m³ a month), for comparing with its zone.
struct Share<'a> {
    from: &'a str,
    before: f64,
    since: f64,
}

impl Share<'_> {
    fn ratio(&self) -> f64 {
        self.since / self.before.max(0.01)
    }
}

/// Only for a meter whose last two actual bills are the export's last two months, with at least one before them.
fn zone_share<'a>(bills: &[Read<'a>], latest: &str) -> Option<Share<'a>> {
    // (Bills after it, this round's first readings, wait for the round.)
    let actual: Vec<&Read> = bills.iter().filter(|b| !b.estimated && b.period <= latest).collect();
    if actual.len() < ZONE_RECENT + 1 || actual[actual.len() - 1].period != latest {
        return None;
    }
    let recent = &actual[actual.len() - ZONE_RECENT..];
    // The two months in a row (a meter missed last-but-one month is not compared over different months).
    if months_apart(recent[0].period, recent[1].period) != Some(1) || recent.iter().any(|b| b.months != 1) {
        return None;
    }
    let start = actual.len().saturating_sub(ZONE_RECENT + ZONE_BEFORE);
    let before: Vec<f64> = actual[start..actual.len() - ZONE_RECENT]
        .iter()
        .map(|b| b.use_per_month())
        .collect();
    let since: Vec<f64> = recent.iter().map(|b| b.use_per_month()).collect();
    // The higher of the two recent months: one low month (a holiday) is not a fall.
    Some(Share {
        from: recent[0].period,
        before: median(&before),
        since: since.iter().copied().fold(f64::MIN, f64::max),
    })
}

/// (the first of them, the use each month) when the meter's last SAME_BILLS bills are all actual readings, a month
/// each, in consecutive calendar months, and used exactly the same, at least 2 m³. (Not the last SAME_BILLS actual
/// bills with estimates between them: "the same in each of the last 4 months" must be four months in a row.)
fn same_use<'a>(bills: &[Read<'a>]) -> Option<(&'a str, i64)> {
    let last = bills.get(bills.len().checked_sub(SAME_BILLS)?..)?;
    let each = last[0].reading - last[0].previous;
    let in_a_row = last.windows(2).all(|pair| months_apart(pair[0].period, pair[1].period) == Some(1));
    (each >= 20_000 && in_a_row && last.iter().all(|b| !b.estimated && b.months == 1 && b.reading - b.previous == each))
        .then(|| (last[0].period, each))
}

/// Months from one "YYYY-MM-DD" period to another.
fn months_apart(from: &str, to: &str) -> Option<i64> {
    let month = |p: &str| -> Option<i64> { Some(p.get(0..4)?.parse::<i64>().ok()? * 12 + p.get(5..7)?.parse::<i64>().ok()?) };
    Some(month(to)? - month(from)?)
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
            zone: None,
            bills,
        }
    }

    /// A zone: one meter whose monthly use (whole m³) is `uses`, and `others` meters over the same months using
    /// about 10 m³ a month (never the same twice running) then `zone_then` in the last two.
    fn zone(uses: &[i64], others: usize, zone_then: i64) -> Export {
        let make = |id: u64, uses: &[i64]| {
            let mut value = 1000;
            let bills = uses
                .iter()
                .enumerate()
                .map(|(i, used)| {
                    let previous = value;
                    value += used;
                    Bill {
                        period: format!("2026-{:02}-01", 7 + i),
                        previous: previous.to_string(),
                        reading: value.to_string(),
                        months: 1,
                        estimated: false,
                    }
                })
                .collect();
            Installation {
                installation_id: id,
                connection_id: id + 100,
                reference: format!("CON-{id}"),
                zone: Some("Zone A".into()),
                bills,
            }
        };
        let mut installations = vec![make(1, uses)];
        for id in 0..others {
            let mut theirs: Vec<i64> = (0..uses.len() - 2).map(|month| 9 + ((id + month) % 3) as i64).collect();
            theirs.extend([zone_then, zone_then + 1]);
            installations.push(make(id as u64 + 2, &theirs));
        }
        Export {
            format: FORMAT,
            installations,
        }
    }

    fn found_for(export: &Export, installation: u64) -> Vec<&'static str> {
        check(export)
            .unwrap()
            .findings
            .iter()
            .filter(|f| f.installation_id == installation)
            .map(|f| f.kind)
            .collect()
    }

    #[test]
    fn finds_a_meter_that_fell_behind_its_zone_after_three_bills() {
        let export = zone(&[12, 5, 5], 10, 10);
        let report = check(&export).unwrap();
        let finding = &report.findings[0];
        assert_eq!(finding.kind, "fell_behind_zone");
        assert_eq!(finding.installation_id, 1);
        assert_eq!(finding.period, "2026-08-01");
        // 12 m³ before, 5 since; the zone's meters went from 9–11 to 10–11 (median 110%): 13.2 expected.
        assert_eq!(finding.water_at_stake, Some(8.2));
        assert!(finding.detail.starts_with("Use fell from about 12 to about 5 m³ a month in August 2026 while the meters in Zone A as a whole used 110% of what they did before"), "{}", finding.detail);
    }

    #[test]
    fn does_not_blame_a_meter_for_a_month_the_whole_zone_had() {
        // Every meter in the zone fell by half (a wet month): this one too, so nothing.
        assert!(found_for(&zone(&[12, 12, 12, 12, 6, 6], 10, 5), 1).is_empty());
    }

    #[test]
    fn needs_ten_zone_meters_and_more_than_one_low_month() {
        assert!(found_for(&zone(&[12, 12, 12, 12, 4, 4], 8, 10), 1).is_empty());
        // One month low, the other as usual: a holiday, not a fall.
        assert!(found_for(&zone(&[12, 12, 12, 12, 2, 12], 10, 10), 1).is_empty());
        // Down to nothing: ZeroConsumption's, in the app.
        assert!(found_for(&zone(&[12, 12, 12, 12, 0, 0], 10, 10), 1).is_empty());
        // Without a zone it is not compared.
        let mut export = zone(&[12, 12, 12, 12, 4, 4], 10, 10);
        export.installations[0].zone = None;
        assert!(found_for(&export, 1).is_empty());
    }

    #[test]
    fn finds_the_same_use_four_months_running() {
        let export = zone(&[0, 7, 7, 7, 7], 0, 10);
        let report = check(&export).unwrap();
        assert_eq!(report.findings[0].kind, "guessed_readings");
        assert_eq!(report.findings[0].period, "2026-08-01");
        assert_eq!(report.findings[0].water_at_stake, None);
        assert!(
            report.findings[0]
                .detail
                .starts_with("Exactly 7 m³ used in each of the last 4 months"),
            "{}",
            report.findings[0].detail
        );
        // Three months, or small use: not.
        assert!(found_for(&zone(&[0, 0, 7, 7, 7], 0, 10), 1).is_empty());
        assert!(found_for(&zone(&[0, 1, 1, 1, 1], 0, 10), 1).is_empty());
    }

    #[test]
    fn needs_four_months_in_a_row_for_guessed_readings() {
        // 3 m³ actually read in January, February, April and May, with March and June estimated: not four months
        // running, so nothing (found by review: it once said "in each of the last 4 months").
        let mut export = zone(&[3, 3, 3, 3, 3, 3], 0, 10);
        for at in [2, 5] {
            export.installations[0].bills[at].estimated = true;
        }
        assert!(found_for(&export, 1).is_empty());
        // A month skipped (no bill at all) breaks the run too.
        let mut export = zone(&[3, 3, 3, 3, 3], 0, 10);
        export.installations[0].bills.remove(2);
        for (at, bill) in export.installations[0].bills.iter_mut().enumerate() {
            bill.period = ["2026-01-01", "2026-02-01", "2026-04-01", "2026-05-01"][at].into();
        }
        assert!(found_for(&export, 1).is_empty());
    }

    #[test]
    fn waits_for_a_round_to_be_mostly_in_before_comparing_its_month() {
        // Two meters already read in the month after: the comparison stays on the month most meters have.
        let mut export = zone(&[12, 12, 5, 5], 10, 10);
        for installation in export.installations.iter_mut().skip(1).take(2) {
            let last = installation.bills.last().unwrap();
            let reading: i64 = last.reading.parse().unwrap();
            installation.bills.push(Bill {
                period: "2026-11-01".into(),
                previous: reading.to_string(),
                reading: (reading + 10).to_string(),
                months: 1,
                estimated: false,
            });
        }
        assert_eq!(found_for(&export, 1), vec!["fell_behind_zone"]);
    }

    #[test]
    fn puts_the_most_water_first() {
        // Meter 1 fell behind its zone; meter 2's readings repeat (no amount): meter 1 first. (Three bills: meter 2
        // needs four the same, so it is given a longer run below.)
        let mut export = zone(&[12, 12, 5, 5], 10, 10);
        let mut value = 1000;
        for b in export.installations[1].bills.iter_mut() {
            b.previous = value.to_string();
            value += 3;
            b.reading = value.to_string();
        }
        let kinds: Vec<_> = check(&export)
            .unwrap()
            .findings
            .iter()
            .map(|f| (f.installation_id, f.kind))
            .collect();
        assert_eq!(kinds, vec![(1, "fell_behind_zone"), (2, "guessed_readings")]);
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
