//! When a bill is for and when it is due, checked the way the app decides them:
//!
//! - **months covered** (`BillingService::monthsCovered`): from the month after the connection's previous billing
//!   reading (or, for a first bill, its first billable month) up to the bill's month, counting only months the
//!   connection was connected for at least part of; at least one.
//! - **due date** (`BillingService::calculate`): the tariff's due days after the bill was issued. A correction
//!   may move it later (never earlier), so a revised bill only must not be due sooner.

use serde::Deserialize;

/// What the export says about a bill's connection, for months covered.
#[derive(Debug, Deserialize)]
pub struct ConnectionHistory {
    pub id: u64,
    pub connected_at: Option<String>,
    /// The connection's first meter (by installation date): where its first bill starts.
    pub first_meter: Option<FirstMeter>,
    /// Disconnections and reconnections, oldest first (by date, then as recorded).
    #[serde(default)]
    pub status_events: Vec<StatusEvent>,
}

#[derive(Debug, Deserialize)]
pub struct FirstMeter {
    pub installed_at: String,
    /// The day its starting reading was taken, when an import file said (else null).
    pub initial_reading_on: Option<String>,
    /// The business day it was entered in the app.
    pub created_on: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct StatusEvent {
    /// DISCONNECTION or RECONNECTION.
    pub kind: String,
    pub date: String,
}

/// A month as (year, month 1–12).
pub type Month = (i32, u32);

/// "2026-11-01" or "2026-11" → (2026, 11).
pub fn month_of(date: &str) -> Option<Month> {
    let year = date.get(..4)?.parse().ok()?;
    let month: u32 = date.get(5..7)?.parse().ok()?;
    (1..=12).contains(&month).then_some((year, month))
}

pub fn next_month((year, month): Month) -> Month {
    if month == 12 { (year + 1, 1) } else { (year, month + 1) }
}

fn previous_month((year, month): Month) -> Month {
    if month == 1 { (year - 1, 12) } else { (year, month - 1) }
}

/// `ReadingRound::roundOf()`: a reading taken before the round's reading day is the previous month's.
fn round_of(day: &str, cutoff: u32) -> Option<Month> {
    let month = month_of(day)?;
    let date: u32 = day.get(8..10)?.parse().ok()?;
    Some(if date < cutoff.clamp(1, 28) { previous_month(month) } else { month })
}

/// `BillingService::firstBillableMonth()`: the latest of the meter's fitting, its starting reading's round (the
/// round after, for a reading dated in an import file) or the day it was entered, and the connection's start.
pub fn first_billable_month(connection: &ConnectionHistory, cutoff: u32) -> Option<Month> {
    let meter = connection.first_meter.as_ref()?;
    let starting = match &meter.initial_reading_on {
        Some(day) => round_of(day, cutoff).map(next_month),
        None => meter.created_on.as_deref().and_then(month_of),
    };
    [
        month_of(&meter.installed_at),
        starting,
        connection.connected_at.as_deref().and_then(month_of),
    ]
    .into_iter()
    .flatten()
    .max()
}

/// `BillingService::disconnectedAllMonth()`: disconnected on or before the 1st and not reconnected during it.
fn disconnected_all_month(events: &[StatusEvent], (year, month): Month) -> bool {
    let first = format!("{year:04}-{month:02}-01");
    let next = next_month((year, month));
    let after = format!("{:04}-{:02}-01", next.0, next.1);
    let upto: Vec<&StatusEvent> = events.iter().filter(|e| e.date.as_str() < after.as_str()).collect();
    let before = upto.iter().rev().find(|e| e.date.as_str() <= first.as_str());
    before.is_some_and(|e| e.kind == "DISCONNECTION") && !upto.iter().any(|e| e.kind == "RECONNECTION" && e.date.as_str() > first.as_str())
}

/// `BillingService::monthsCovered()` for a bill for `period`, given the previous billing reading's month.
pub fn months_covered(period: Month, previous_billing: Option<Month>, connection: &ConnectionHistory, cutoff: u32) -> u32 {
    let from = match previous_billing {
        Some(previous) => Some(next_month(previous)),
        None => first_billable_month(connection, cutoff),
    };
    let Some(mut month) = from else {
        return 1;
    };
    let mut count = 0;
    while month <= period {
        if !disconnected_all_month(&connection.status_events, month) {
            count += 1;
        }
        month = next_month(month);
    }
    count.max(1)
}

/// The day `days` after `date` ("2026-11-26" + 15 → "2026-12-11"). `None` for a malformed date.
pub fn add_days(date: &str, days: u32) -> Option<String> {
    let (year, month) = month_of(date)?;
    let day: u32 = date.get(8..10)?.parse().ok()?;
    let (y, m, d) = civil_from_days(days_from_civil(year, month, day)? + i64::from(days));
    Some(format!("{y:04}-{m:02}-{d:02}"))
}

// Howard Hinnant's days-from-civil and back: exact proleptic Gregorian dates, no library needed.
fn days_from_civil(year: i32, month: u32, day: u32) -> Option<i64> {
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let last = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][(month - 1) as usize];
    if day == 0 || day > last {
        return None;
    }
    let y = i64::from(if month <= 2 { year - 1 } else { year });
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = (yoe + era * 400 + i64::from(month <= 2)) as i32;
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connection(events: &[(&str, &str)]) -> ConnectionHistory {
        ConnectionHistory {
            id: 1,
            connected_at: Some("2026-01-10".into()),
            first_meter: Some(FirstMeter {
                installed_at: "2026-01-10".into(),
                initial_reading_on: None,
                created_on: Some("2026-01-10".into()),
            }),
            status_events: events
                .iter()
                .map(|(kind, date)| StatusEvent {
                    kind: (*kind).into(),
                    date: (*date).into(),
                })
                .collect(),
        }
    }

    #[test]
    fn counts_the_months_since_the_previous_reading() {
        let c = connection(&[]);
        assert_eq!(months_covered((2026, 9), Some((2026, 8)), &c, 25), 1);
        assert_eq!(months_covered((2026, 9), Some((2026, 6)), &c, 25), 3);
        assert_eq!(months_covered((2026, 1), None, &c, 25), 1); // a first bill, from its first billable month
        assert_eq!(months_covered((2026, 3), None, &c, 25), 3);
    }

    #[test]
    fn leaves_out_months_disconnected_throughout() {
        // Disconnected 1 July, reconnected 15 September: July and August had no water; September did.
        let c = connection(&[("DISCONNECTION", "2026-07-01"), ("RECONNECTION", "2026-09-15")]);
        assert_eq!(months_covered((2026, 9), Some((2026, 6)), &c, 25), 1);
        // Disconnected on the 2nd: July still had water for a day.
        let c = connection(&[("DISCONNECTION", "2026-07-02"), ("RECONNECTION", "2026-09-15")]);
        assert_eq!(months_covered((2026, 9), Some((2026, 6)), &c, 25), 2);
        // Never fewer than one.
        let c = connection(&[("DISCONNECTION", "2026-07-01")]);
        assert_eq!(months_covered((2026, 8), Some((2026, 6)), &c, 25), 1);
    }

    #[test]
    fn an_imported_meter_starts_the_round_after_its_starting_reading() {
        let mut c = connection(&[]);
        c.connected_at = None;
        c.first_meter = Some(FirstMeter {
            installed_at: "2025-01-01".into(),
            initial_reading_on: Some("2026-11-02".into()),
            created_on: None,
        });
        // Read 2 November, before the 25th: October's round, so billed from November.
        assert_eq!(first_billable_month(&c, 25), Some((2026, 11)));
        c.first_meter.as_mut().unwrap().initial_reading_on = Some("2026-11-26".into());
        assert_eq!(first_billable_month(&c, 25), Some((2026, 12)));
    }

    #[test]
    fn adds_days_across_months_and_years() {
        assert_eq!(add_days("2026-11-26", 15).as_deref(), Some("2026-12-11"));
        assert_eq!(add_days("2026-12-25", 15).as_deref(), Some("2027-01-09"));
        assert_eq!(add_days("2028-02-20", 10).as_deref(), Some("2028-03-01")); // 2028 is a leap year
        assert_eq!(add_days("2026-02-30", 1), None);
    }
}
