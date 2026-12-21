//! Works every bill out again from its readings and tariff, independently of the PHP app, and lists any bill
//! whose stored charges differ from what `BillingService::calculateForTariff()` would have made.
//!
//! The rules, as the PHP app applies them (each is the PHP comment's wording where there is one):
//! - consumption = current reading − previous reading; a current reading below the previous is refused.
//! - When the readings are more than a month apart (a missed reading), the rate band comes from the average
//!   use per month, truncated, not rounded: 27.9999 m³ over two months is 13.99995 a month, inside the band
//!   ending at 13.9999.
//! - The band is the one with the lowest minimum where minimum ≤ use ≤ maximum (no maximum: open-ended).
//! - consumption charge = all the water used × the band's rate, rounded to the cent, halves away from zero.
//! - standing fee = the tariff's standing fee × the months covered (none while disconnected all month is
//!   already in `months_covered`).
//! - Step by step (a tariff's band mode STEPPED, format 3): each band charges only its own part, from its minimum
//!   to the next band's (both times the months covered); each band's charge is rounded to the cent and the
//!   consumption charge is their sum; the rate is the highest band reached.
//! - A minimum charge a month (format 3) tops the bill up to the minimum times the months, as its own line.
//! - Levies (format 4): each a percentage of the consumption charge only, to the cent, halves away from zero.
//! - total = consumption charge + standing fee + minimum top-up + levies.
//! - The tariff is the one for the connection's category in force on the billing month (latest start wins).
//!
//! The charges are checked against the bill's own tariff, as a correction recalculates them; a bill on a
//! different tariff than the one in force is reported separately.

// The billing rules and exact decimals live in belbur-rules, shared with the phone (WebAssembly).
pub use belbur_rules::bill::{BandMode, Charges, Levy, Refused, Tariff as Rules, WaterBand, calculate, calculate_tariff};
pub use belbur_rules::fixed;
use fixed::{MONEY, READING};
pub mod reversals;
pub mod schedule;
use schedule::ConnectionHistory;
use serde::{Deserialize, Serialize};

/// The newest export format read. Format 1 has the charges only; format 2 adds what months covered and due
/// dates are checked from (each bill's issue day, due date, revised flag and previous billing month, and each
/// connection's history); format 3 adds each tariff's band mode and minimum charge and each bill's bands and
/// minimum top-up (the billing engine); format 4 adds each tariff's levies and each bill's levies and their total.
pub const FORMAT: u32 = 4;

#[derive(Debug, Deserialize)]
pub struct Export {
    pub format: u32,
    #[serde(default)]
    pub period: Option<String>,
    pub tariffs: Vec<Tariff>,
    pub bills: Vec<Bill>,
    /// Format 2: the day of the month the reading round moves on (config billing.reading_cutoff_day).
    #[serde(default)]
    pub reading_cutoff_day: Option<u32>,
    /// Format 2: the bills' connections.
    #[serde(default)]
    pub connections: Vec<ConnectionHistory>,
    /// Readings taken back with their bills. Optional (0.5.0): an app without reversals does not send it.
    #[serde(default)]
    pub reversals: Vec<reversals::Reversal>,
}

#[derive(Debug, Deserialize)]
pub struct Tariff {
    pub id: u64,
    pub category: String,
    pub effective_from: String,
    pub effective_to: Option<String>,
    pub standing_fee: String,
    #[serde(default)]
    pub due_days: Option<u32>,
    pub brackets: Vec<Bracket>,
    /// Format 3 from here on (before: whole-band, no minimum).
    #[serde(default)]
    pub band_mode: BandMode,
    #[serde(default)]
    pub minimum_charge: Option<String>,
    /// Format 4 (before: none).
    #[serde(default)]
    pub levies: Vec<TariffLevy>,
}

#[derive(Debug, Deserialize)]
pub struct Bracket {
    pub min_consumption: String,
    pub max_consumption: Option<String>,
    pub rate_per_m3: String,
}

/// A tariff's levy, as the app exports it.
#[derive(Debug, Deserialize)]
pub struct TariffLevy {
    pub name: String,
    pub percent: String,
}

/// One levy on a stored bill, as the app wrote it.
#[derive(Debug, Deserialize)]
pub struct StoredLevy {
    pub name: String,
    pub percent: String,
    pub amount: String,
}

/// One band of a stored step-by-step bill, as the app wrote it.
#[derive(Debug, Deserialize)]
pub struct StoredBand {
    pub from: String,
    pub to: Option<String>,
    pub m3: String,
    pub rate: String,
    pub charge: String,
}

#[derive(Debug, Deserialize)]
pub struct Bill {
    pub id: u64,
    pub bill_number: String,
    pub tariff_category: String,
    pub billing_period: String,
    pub tariff_schedule_id: u64,
    pub previous_reading: String,
    pub current_reading: String,
    pub consumption: String,
    pub rate_per_m3: String,
    pub consumption_charge: String,
    pub standing_fee: String,
    pub total_charges: String,
    pub months_covered: u32,
    /// Format 3: a step-by-step bill's bands, and what a minimum charge added (before: none).
    #[serde(default)]
    pub water_bands: Option<Vec<StoredBand>>,
    #[serde(default)]
    pub minimum_top_up: Option<String>,
    /// Format 4: the levies it charged (before: none).
    #[serde(default)]
    pub levies: Option<Vec<StoredLevy>>,
    #[serde(default)]
    pub levies_total: Option<String>,
    /// Format 2 from here on.
    #[serde(default)]
    pub connection_id: Option<u64>,
    /// The business day the bill was made.
    #[serde(default)]
    pub issued_on: Option<String>,
    #[serde(default)]
    pub due_date: Option<String>,
    /// A correction rewrote it (it may then be due later than first set).
    #[serde(default)]
    pub revised: bool,
    /// The connection's latest billing reading month before this bill's, null for its first bill.
    #[serde(default)]
    pub previous_billing_period: Option<String>,
    /// The fitted meter it was read from. Optional (0.5.0), for the checks on reversed readings.
    #[serde(default)]
    pub meter_installation_id: Option<u64>,
}

/// One thing wrong with one bill. `expected` is what the rules give, `actual` what the bill holds.
#[derive(Debug, PartialEq, Serialize)]
pub struct Finding {
    pub bill_id: u64,
    pub bill_number: String,
    pub check: &'static str,
    pub expected: Option<String>,
    pub actual: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub format: u32,
    pub period: Option<String>,
    pub bills_checked: usize,
    pub bills_with_findings: usize,
    pub findings: Vec<Finding>,
    /// 0.5.0: what is wrong with a reversal itself (its bill is gone, so it is no bill's finding).
    pub reversals_checked: usize,
    pub reversal_findings: Vec<reversals::ReversalFinding>,
}

/// The export cannot be checked at all (wrong format, a number that is not a decimal, a missing tariff row).
#[derive(Debug, PartialEq)]
pub struct Invalid(pub String);

struct ParsedTariff<'a> {
    source: &'a Tariff,
    standing_fee: i128,
    /// (minimum, maximum, rate), lowest minimum first.
    brackets: Vec<(i128, Option<i128>, i128)>,
    minimum_charge: Option<i128>,
    levies: Vec<(String, i128)>,
}

pub fn check(export: &Export) -> Result<Report, Invalid> {
    if !(1..=FORMAT).contains(&export.format) {
        return Err(Invalid(format!(
            "this checker reads export formats 1 to {FORMAT}, not {}",
            export.format
        )));
    }
    let tariffs = export.tariffs.iter().map(parse_tariff).collect::<Result<Vec<_>, _>>()?;
    let mut findings = Vec::new();
    for bill in &export.bills {
        findings.extend(check_bill(bill, &tariffs)?);
        if export.format >= 2 {
            findings.extend(check_schedule(export, bill, &tariffs)?);
        }
    }
    findings.extend(reversals::check(export)?);
    let mut with_findings: Vec<u64> = findings.iter().map(|f| f.bill_id).collect();
    // (Sorted first: a bill's reversal findings come after every bill's others, and it counted twice.)
    with_findings.sort_unstable();
    with_findings.dedup();
    Ok(Report {
        format: export.format,
        period: export.period.clone(),
        bills_checked: export.bills.len(),
        bills_with_findings: with_findings.len(),
        findings,
        reversals_checked: export.reversals.len(),
        reversal_findings: reversals::audit(export, &tariffs)?,
    })
}

fn check_bill(bill: &Bill, tariffs: &[ParsedTariff]) -> Result<Vec<Finding>, Invalid> {
    let finding = |check: &'static str, expected: Option<String>, actual: Option<String>| Finding {
        bill_id: bill.id,
        bill_number: bill.bill_number.clone(),
        check,
        expected,
        actual,
    };
    let mut findings = Vec::new();

    // The tariff in force for the connection's category on the billing month (BillingService::findTariff).
    let in_force = tariffs
        .iter()
        .filter(|t| t.source.category == bill.tariff_category)
        .filter(|t| t.source.effective_from.as_str() <= bill.billing_period.as_str())
        .filter(|t| t.source.effective_to.as_deref().is_none_or(|to| to >= bill.billing_period.as_str()))
        .max_by(|a, b| a.source.effective_from.cmp(&b.source.effective_from));
    match in_force {
        None => findings.push(finding("no_tariff_in_force", None, Some(bill.tariff_schedule_id.to_string()))),
        Some(t) if t.source.id != bill.tariff_schedule_id => {
            findings.push(finding(
                "tariff",
                Some(t.source.id.to_string()),
                Some(bill.tariff_schedule_id.to_string()),
            ));
        }
        Some(_) => {}
    }

    let Some(tariff) = tariffs.iter().find(|t| t.source.id == bill.tariff_schedule_id) else {
        return Err(Invalid(format!(
            "bill {} names tariff {}, which is not in the export",
            bill.bill_number, bill.tariff_schedule_id
        )));
    };
    let number = |text: &str, scale: u32, field: &str| {
        fixed::parse(text, scale).ok_or_else(|| Invalid(format!("bill {}: {field} {text:?} is not a decimal", bill.bill_number)))
    };
    let previous = number(&bill.previous_reading, READING, "previous_reading")?;
    let current = number(&bill.current_reading, READING, "current_reading")?;

    let rules = Rules {
        brackets: &tariff.brackets,
        standing_fee: tariff.standing_fee,
        mode: tariff.source.band_mode,
        minimum_charge: tariff.minimum_charge,
        levies: &tariff.levies,
    };
    match calculate_tariff(&rules, previous, current, bill.months_covered) {
        Err(Refused::SteppedNotFromZero) => {
            findings.push(finding(
                "stepped_not_from_zero",
                Some("0".into()),
                tariff.brackets.first().map(|b| fixed::format(b.0, READING)),
            ));
        }
        Err(Refused::CurrentBelowPrevious) => {
            findings.push(finding(
                "current_below_previous",
                Some(bill.previous_reading.clone()),
                Some(bill.current_reading.clone()),
            ));
        }
        Err(Refused::NoBracket { usage_per_month }) => {
            findings.push(finding("no_bracket", None, Some(fixed::format(usage_per_month, READING))));
        }
        Ok(expected) => {
            let stored = [
                (
                    "consumption",
                    expected.consumption,
                    number(&bill.consumption, READING, "consumption")?,
                    READING,
                ),
                (
                    "rate_per_m3",
                    expected.rate_per_m3,
                    number(&bill.rate_per_m3, MONEY, "rate_per_m3")?,
                    MONEY,
                ),
                (
                    "consumption_charge",
                    expected.consumption_charge,
                    number(&bill.consumption_charge, MONEY, "consumption_charge")?,
                    MONEY,
                ),
                (
                    "standing_fee",
                    expected.standing_fee,
                    number(&bill.standing_fee, MONEY, "standing_fee")?,
                    MONEY,
                ),
                (
                    "total_charges",
                    expected.total_charges,
                    number(&bill.total_charges, MONEY, "total_charges")?,
                    MONEY,
                ),
            ];
            for (check, want, have, scale) in stored {
                if want != have {
                    findings.push(finding(check, Some(fixed::format(want, scale)), Some(fixed::format(have, scale))));
                }
            }
            let top_up = match &bill.minimum_top_up {
                Some(text) => number(text, MONEY, "minimum_top_up")?,
                None => 0,
            };
            if expected.minimum_top_up != top_up {
                findings.push(finding(
                    "minimum_top_up",
                    Some(fixed::format(expected.minimum_top_up, MONEY)),
                    Some(fixed::format(top_up, MONEY)),
                ));
            }
            // The bands the bill prints must be the ones the rules give, band for band.
            let stored_bands = match &bill.water_bands {
                Some(bands) => Some(
                    bands
                        .iter()
                        .map(|b| {
                            Ok(WaterBand {
                                from: number(&b.from, READING, "water_bands.from")?,
                                to: match &b.to {
                                    Some(to) => Some(number(to, READING, "water_bands.to")?),
                                    None => None,
                                },
                                m3: number(&b.m3, READING, "water_bands.m3")?,
                                rate: number(&b.rate, MONEY, "water_bands.rate")?,
                                charge: number(&b.charge, MONEY, "water_bands.charge")?,
                            })
                        })
                        .collect::<Result<Vec<_>, Invalid>>()?,
                ),
                None => None,
            };
            // Levies, line for line: name, percentage and amount, and their total.
            let stored_levies = match &bill.levies {
                Some(levies) => levies
                    .iter()
                    .map(|l| {
                        Ok(Levy {
                            name: l.name.clone(),
                            percent: number(&l.percent, 4, "levies.percent")?,
                            amount: number(&l.amount, MONEY, "levies.amount")?,
                        })
                    })
                    .collect::<Result<Vec<_>, Invalid>>()?,
                None => Vec::new(),
            };
            if expected.levies != stored_levies {
                findings.push(finding(
                    "levies",
                    Some(levies_text(&expected.levies)),
                    Some(levies_text(&stored_levies)),
                ));
            }
            let levies_total = match &bill.levies_total {
                Some(text) => number(text, MONEY, "levies_total")?,
                None => 0,
            };
            if expected.levies_total != levies_total {
                findings.push(finding(
                    "levies_total",
                    Some(fixed::format(expected.levies_total, MONEY)),
                    Some(fixed::format(levies_total, MONEY)),
                ));
            }
            if expected.water_bands != stored_bands {
                findings.push(finding(
                    "water_bands",
                    expected.water_bands.as_deref().map(bands_text),
                    stored_bands.as_deref().map(bands_text),
                ));
            }
        }
    }
    Ok(findings)
}

/// Levies as one line for a finding: "Sewerage levy 10.0000% = 207.50; …" (none: "none").
fn levies_text(levies: &[Levy]) -> String {
    if levies.is_empty() {
        return "none".into();
    }
    levies
        .iter()
        .map(|l| format!("{} {}% = {}", l.name, fixed::format(l.percent, 4), fixed::format(l.amount, MONEY)))
        .collect::<Vec<_>>()
        .join("; ")
}

/// Bands as one line for a finding: "0–4 m³ 4 × 95.00 = 380.00; 4–7 m³ …".
fn bands_text(bands: &[WaterBand]) -> String {
    bands
        .iter()
        .map(|b| {
            format!(
                "{}–{} m³ {} × {} = {}",
                fixed::format(b.from, READING),
                b.to.map_or("more".into(), |to| fixed::format(to, READING)),
                fixed::format(b.m3, READING),
                fixed::format(b.rate, MONEY),
                fixed::format(b.charge, MONEY)
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// Format 2's checks: the months the bill covers and its due date.
fn check_schedule(export: &Export, bill: &Bill, tariffs: &[ParsedTariff]) -> Result<Vec<Finding>, Invalid> {
    let finding = |check: &'static str, expected: String, actual: String| Finding {
        bill_id: bill.id,
        bill_number: bill.bill_number.clone(),
        check,
        expected: Some(expected),
        actual: Some(actual),
    };
    let invalid = |what: &str| Invalid(format!("bill {}: {what}", bill.bill_number));
    let mut findings = Vec::new();

    let connection_id = bill.connection_id.ok_or_else(|| invalid("no connection_id in a format 2 export"))?;
    let connection = export
        .connections
        .iter()
        .find(|c| c.id == connection_id)
        .ok_or_else(|| invalid("its connection is not in the export"))?;
    let period = schedule::month_of(&bill.billing_period).ok_or_else(|| invalid("billing_period is not a date"))?;
    let previous = match &bill.previous_billing_period {
        Some(month) => Some(schedule::month_of(month).ok_or_else(|| invalid("previous_billing_period is not a date"))?),
        None => None,
    };
    let expected = schedule::months_covered(period, previous, connection, export.reading_cutoff_day.unwrap_or(25));
    if expected != bill.months_covered.max(1) {
        findings.push(finding("months_covered", expected.to_string(), bill.months_covered.to_string()));
    }

    let due_days = tariffs
        .iter()
        .find(|t| t.source.id == bill.tariff_schedule_id)
        .and_then(|t| t.source.due_days);
    if let (Some(issued), Some(due), Some(days)) = (&bill.issued_on, &bill.due_date, due_days) {
        let earliest = schedule::add_days(issued, days).ok_or_else(|| invalid("issued_on is not a date"))?;
        // Due the tariff's days after it was made; a correction may only move it later.
        let wrong = if bill.revised {
            due.as_str() < earliest.as_str()
        } else {
            due != &earliest
        };
        if wrong {
            findings.push(finding(
                "due_date",
                if bill.revised { format!("{earliest} or later") } else { earliest },
                due.clone(),
            ));
        }
    }
    Ok(findings)
}

fn parse_tariff(tariff: &Tariff) -> Result<ParsedTariff<'_>, Invalid> {
    let invalid = |field: &str, text: &str| Invalid(format!("tariff {}: {field} {text:?} is not a decimal", tariff.id));
    let standing_fee = fixed::parse(&tariff.standing_fee, MONEY).ok_or_else(|| invalid("standing_fee", &tariff.standing_fee))?;
    let mut brackets = tariff
        .brackets
        .iter()
        .map(|b| {
            let min = fixed::parse(&b.min_consumption, READING).ok_or_else(|| invalid("min_consumption", &b.min_consumption))?;
            let max = match &b.max_consumption {
                Some(text) => Some(fixed::parse(text, READING).ok_or_else(|| invalid("max_consumption", text))?),
                None => None,
            };
            let rate = fixed::parse(&b.rate_per_m3, MONEY).ok_or_else(|| invalid("rate_per_m3", &b.rate_per_m3))?;
            Ok((min, max, rate))
        })
        .collect::<Result<Vec<_>, Invalid>>()?;
    // The lowest minimum first, as findBracket orders them.
    brackets.sort_by_key(|(min, _, _)| *min);
    let minimum_charge = match &tariff.minimum_charge {
        Some(text) => Some(fixed::parse(text, MONEY).ok_or_else(|| invalid("minimum_charge", text))?),
        None => None,
    };
    let levies = tariff
        .levies
        .iter()
        .map(|l| {
            Ok((
                l.name.clone(),
                fixed::parse_percent(&l.percent).ok_or_else(|| invalid("levies.percent", &l.percent))?,
            ))
        })
        .collect::<Result<Vec<_>, Invalid>>()?;
    Ok(ParsedTariff {
        source: tariff,
        standing_fee,
        brackets,
        minimum_charge,
        levies,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 0–13.9999 m³ a month at 100.00, from 14 at 150.00.
    fn bands() -> Vec<(i128, Option<i128>, i128)> {
        vec![(0, Some(139_999), 10_000), (140_000, None, 15_000)]
    }

    #[test]
    fn a_monthly_bill() {
        let charges = calculate(&bands(), 5_000, 100_000, 150_000, 1).unwrap();
        assert_eq!(charges.consumption, 50_000); // 5 m³
        assert_eq!(charges.consumption_charge, 50_000); // 500.00
        assert_eq!(charges.total_charges, 55_000); // + 50.00 standing fee
    }

    #[test]
    fn a_missed_month_takes_the_band_from_the_average_truncated() {
        // 27.9999 m³ over two months: 13.99995 a month, truncated to 13.9999, so the lower band.
        let charges = calculate(&bands(), 5_000, 0, 279_999, 2).unwrap();
        assert_eq!(charges.rate_per_m3, 10_000);
        assert_eq!(charges.consumption_charge, 279_999); // all the water, not the average: 27.9999 × 100.00 = 2799.99
        assert_eq!(charges.standing_fee, 10_000); // 50.00 × 2
    }

    #[test]
    fn the_charge_rounds_half_a_cent_up() {
        let flat = vec![(0, None, 1_000)]; // 10.00 a m³
        assert_eq!(calculate(&flat, 0, 0, 10_025, 1).unwrap().consumption_charge, 1_003); // 10.025 → 10.03
    }

    #[test]
    fn refuses_what_the_app_refuses() {
        assert_eq!(calculate(&bands(), 0, 10, 9, 1), Err(Refused::CurrentBelowPrevious));
        assert_eq!(
            calculate(&[(10_000, None, 1)], 0, 0, 5_000, 1),
            Err(Refused::NoBracket { usage_per_month: 5_000 })
        );
    }

    /// A format-3 export with one stepped tariff (0–13.9999 at 100.00, 14+ at 150.00; standing 50.00; minimum
    /// 80.00 a month) and one bill for `used` m³, stored as the app made it unless `tamper` changes it.
    fn stepped_export(used: &str, tamper: impl FnOnce(&mut serde_json::Value)) -> Export {
        let mut json = serde_json::json!({
            "format": 4, "period": null, "reading_cutoff_day": 25,
            // (A connection billed every month since September: the months-covered check finds nothing.)
            "connections": [{"id": 5, "connected_at": "2026-01-01", "status_events": [],
                "first_meter": {"installed_at": "2026-01-01", "initial_reading_on": "2026-01-01", "created_on": "2026-01-01"}}],
            "tariffs": [{"id": 1, "category": "DOMESTIC", "effective_from": "2026-01-01", "effective_to": null,
                "standing_fee": "50.00", "band_mode": "STEPPED", "minimum_charge": "80.00",
                "brackets": [{"min_consumption": "0.0000", "max_consumption": "13.9999", "rate_per_m3": "100.00"},
                             {"min_consumption": "14.0000", "max_consumption": null, "rate_per_m3": "150.00"}]}],
            "bills": [{"id": 9, "bill_number": "BILL-9", "tariff_category": "DOMESTIC", "billing_period": "2026-10-01",
                "tariff_schedule_id": 1, "previous_reading": "100.0000", "current_reading": "0", "consumption": used,
                "rate_per_m3": "0", "consumption_charge": "0", "standing_fee": "50.00", "total_charges": "0",
                "months_covered": 1, "minimum_top_up": "0.00", "water_bands": null,
                "connection_id": 5, "previous_billing_period": "2026-09-01", "revised": false}]
        });
        let bill = &mut json["bills"][0];
        let used_units = fixed::parse(used, READING).unwrap();
        bill["current_reading"] = fixed::format(1_000_000 + used_units, READING).into();
        let tariff = [(0, Some(139_999), 10_000), (140_000, None, 15_000)];
        let charges = calculate_tariff(
            &Rules {
                brackets: &tariff,
                standing_fee: 5_000,
                mode: BandMode::Stepped,
                minimum_charge: Some(8_000),
                levies: &[],
            },
            1_000_000,
            1_000_000 + used_units,
            1,
        )
        .unwrap();
        bill["rate_per_m3"] = fixed::format(charges.rate_per_m3, MONEY).into();
        bill["consumption_charge"] = fixed::format(charges.consumption_charge, MONEY).into();
        bill["minimum_top_up"] = fixed::format(charges.minimum_top_up, MONEY).into();
        bill["total_charges"] = fixed::format(charges.total_charges, MONEY).into();
        bill["water_bands"] = charges
            .water_bands
            .unwrap()
            .iter()
            .map(|b| {
                serde_json::json!({"from": fixed::format(b.from, READING), "to": b.to.map(|t| fixed::format(t, READING)),
                "m3": fixed::format(b.m3, READING), "rate": fixed::format(b.rate, MONEY), "charge": fixed::format(b.charge, MONEY)})
            })
            .collect();
        tamper(&mut json);
        serde_json::from_value(json).unwrap()
    }

    fn checks(export: &Export) -> Vec<&'static str> {
        check(export).unwrap().findings.iter().map(|f| f.check).collect()
    }

    #[test]
    fn passes_a_correct_stepped_bill_and_a_topped_up_one() {
        // 20 m³: 14 × 100 + 6 × 150 = 2,300.00; 0.1 m³: 10.00 + 50.00, topped up by 20.00 to the 80.00 minimum.
        assert!(checks(&stepped_export("20.0000", |_| {})).is_empty());
        let small = stepped_export("0.1000", |_| {});
        assert_eq!(small.bills[0].minimum_top_up.as_deref(), Some("20.00"));
        assert!(checks(&small).is_empty());
    }

    #[test]
    fn finds_a_wrong_band_a_wrong_top_up_and_bands_on_a_whole_band_tariff() {
        let band = stepped_export("20.0000", |j| j["bills"][0]["water_bands"][1]["charge"] = "899.00".into());
        assert_eq!(checks(&band), vec!["water_bands"]);
        let top_up = stepped_export("0.1000", |j| j["bills"][0]["minimum_top_up"] = "0.00".into());
        assert_eq!(checks(&top_up), vec!["minimum_top_up"]);
        // The same bill on a tariff that is whole-band: its charge and bands are both wrong for that tariff.
        let whole = stepped_export("20.0000", |j| j["tariffs"][0]["band_mode"] = "WHOLE".into());
        assert_eq!(checks(&whole), vec!["consumption_charge", "total_charges", "water_bands"]);
    }

    /// Review before launch: a 20-digit rate came out as a negative charge (and, with overflow checks, a crash).
    #[test]
    fn refuses_figures_the_app_could_never_store_and_survives_the_biggest_it_reads() {
        let rate = "9".repeat(20) + ".00";
        let huge = stepped_export("20.0000", |j| j["tariffs"][0]["brackets"][0]["rate_per_m3"] = rate.as_str().into());
        assert!(check(&huge).unwrap_err().0.contains("rate_per_m3"));
        let most = "9".repeat(12);
        let biggest = stepped_export("20.0000", |j| {
            let (tariff, bill) = (0, 0);
            j["tariffs"][tariff]["minimum_charge"] = format!("{most}.99").into();
            j["tariffs"][tariff]["standing_fee"] = format!("{most}.99").into();
            for bracket in j["tariffs"][tariff]["brackets"].as_array_mut().unwrap() {
                bracket["rate_per_m3"] = format!("{most}.99").into();
            }
            j["bills"][bill]["current_reading"] = format!("{most}.9999").into();
            j["bills"][bill]["months_covered"] = u32::MAX.into();
        });
        assert!(checks(&biggest).contains(&"total_charges"));
    }

    #[test]
    fn reads_formats_one_to_four_only() {
        let mut export = stepped_export("20.0000", |_| {});
        export.format = 5;
        assert!(check(&export).is_err());
    }

    /// The October bill (starting at 100, on fitted meter 7), after a September reading was reversed, and what `tamper` adds.
    fn after_reversal(tamper: impl FnOnce(&mut serde_json::Value)) -> Export {
        stepped_export("20.0000", |j| {
            j["bills"][0]["meter_installation_id"] = 7.into();
            // 20 m³ stepped, as the October bill, but from 100 to 120: the kept copy of a correct bill.
            let mut kept = j["bills"][0].clone();
            kept["id"] = 8.into();
            kept["billing_period"] = "2026-09-01".into();
            j["reversals"] = serde_json::json!([{"id": 3, "bill_id": 8, "connection_id": 5, "meter_installation_id": 7,
                "billing_period": "2026-09-01", "previous_reading": "90.0000", "reading_value": "120.0000",
                "bill": kept, "paid": ["1000.00", "0.00", "500.50"], "released_amount": "1500.50"}]);
            tamper(j);
        })
    }

    #[test]
    fn a_reversed_reading_leaves_nothing_to_find_when_the_next_bill_starts_elsewhere() {
        assert!(checks(&after_reversal(|_| {})).is_empty());
    }

    #[test]
    fn finds_a_reversed_bill_that_is_back() {
        let report = check(&after_reversal(|j| j["reversals"][0]["bill_id"] = 9.into())).unwrap();
        assert_eq!(
            report.findings.iter().map(|f| f.check).collect::<Vec<_>>(),
            vec!["reversed_bill_back"]
        );
    }

    #[test]
    fn finds_a_bill_that_starts_from_a_reversed_reading() {
        let starts = |j: &mut serde_json::Value| j["reversals"][0]["reading_value"] = "100".into();
        assert_eq!(checks(&after_reversal(starts)), vec!["starts_from_reversed"]);
        // Another meter's reversed reading of the same value says nothing about this one; nor does a later month's.
        assert!(
            checks(&after_reversal(|j| {
                starts(j);
                j["reversals"][0]["meter_installation_id"] = 6.into();
            }))
            .is_empty()
        );
        assert!(
            checks(&after_reversal(|j| {
                starts(j);
                j["reversals"][0]["billing_period"] = "2026-11-01".into();
            }))
            .is_empty()
        );
        // One month's export cannot tell: the bill that ends there may be in another month.
        assert!(
            checks(&after_reversal(|j| {
                starts(j);
                j["period"] = "2026-10".into();
            }))
            .is_empty()
        );
    }

    /// Reversed, then read again at the very same figure: the October bill starts from the new reading.
    #[test]
    fn a_month_read_again_at_the_same_figure_is_right() {
        let again = after_reversal(|j| {
            j["reversals"][0]["reading_value"] = "100.0000".into();
            let mut september = j["bills"][0].clone();
            september["id"] = 10.into();
            september["billing_period"] = "2026-09-01".into();
            september["previous_billing_period"] = "2026-08-01".into();
            september["previous_reading"] = "80.0000".into();
            september["current_reading"] = "100.0000".into();
            j["bills"].as_array_mut().unwrap().push(september);
        });
        assert!(checks(&again).is_empty());
    }

    #[test]
    fn a_bill_with_two_kinds_of_finding_counts_once() {
        let export = after_reversal(|j| {
            j["reversals"][0]["reading_value"] = "100".into();
            j["bills"][0]["total_charges"] = "1.00".into();
        });
        let report = check(&export).unwrap();
        assert_eq!((report.findings.len(), report.bills_with_findings), (2, 1));
    }

    fn audits(export: &Export) -> Vec<(&'static str, String, String)> {
        let found = check(export).unwrap().reversal_findings;
        found.into_iter().map(|f| (f.check, f.expected, f.actual)).collect()
    }

    #[test]
    fn a_reversal_that_gave_back_what_was_paid_on_a_right_bill_has_nothing_to_find() {
        let report = check(&after_reversal(|_| {})).unwrap();
        assert_eq!((report.reversals_checked, report.reversal_findings.len()), (1, 0));
    }

    #[test]
    fn finds_money_given_back_wrong_by_a_cent() {
        for wrong in ["1500.49", "1500.51", "0.00"] {
            assert_eq!(
                audits(&after_reversal(|j| j["reversals"][0]["released_amount"] = wrong.into())),
                vec![("released", "1500.50".into(), wrong.into())]
            );
        }
        // Not more than the bill charged (2,350.00), even if the payments are said to add up.
        let above = after_reversal(|j| {
            j["reversals"][0]["paid"] = serde_json::json!(["2350.01"]);
            j["reversals"][0]["released_amount"] = "2350.01".into();
        });
        assert_eq!(
            audits(&above),
            vec![("released_above_bill", "2350.00 or less".into(), "2350.01".into())]
        );
    }

    #[test]
    fn finds_a_kept_bill_that_is_not_the_one_the_rules_make() {
        let changed = after_reversal(|j| j["reversals"][0]["bill"]["total_charges"] = "2350.01".into());
        assert_eq!(
            audits(&changed),
            vec![("kept_bill", "total_charges 2350.00".into(), "total_charges 2350.01".into())]
        );
        let other = after_reversal(|j| j["reversals"][0]["reading_value"] = "121".into());
        assert_eq!(audits(&other), vec![("kept_reading", "121.0000".into(), "120.0000".into())]);
        // A connection moved to another category since is not a fault of the reversal.
        assert!(
            audits(&after_reversal(
                |j| j["reversals"][0]["bill"]["tariff_category"] = "COMMERCIAL".into()
            ))
            .is_empty()
        );
    }

    #[test]
    fn refuses_a_reversal_it_cannot_read() {
        assert!(check(&after_reversal(|j| j["reversals"][0]["reading_value"] = "abc".into())).is_err());
    }

    /// The same bill with a 10% sewerage levy on the tariff and the bill (as the app would make it).
    fn levied_export(tamper: impl FnOnce(&mut serde_json::Value)) -> Export {
        let mut export = stepped_export("20.0000", |_| {});
        // 20 m³ stepped: water 2,300.00; the levy 230.00; total 2,300 + 50 + 230.
        export.tariffs[0].levies = vec![TariffLevy {
            name: "Sewerage levy".into(),
            percent: "10.0000".into(),
        }];
        let bill = &mut export.bills[0];
        bill.levies = Some(vec![StoredLevy {
            name: "Sewerage levy".into(),
            percent: "10.0000".into(),
            amount: "230.00".into(),
        }]);
        bill.levies_total = Some("230.00".into());
        bill.total_charges = "2580.00".into();
        let mut json = serde_json::json!({"tamper": null});
        tamper(&mut json);
        if let Some(amount) = json["levy_amount"].as_str() {
            bill.levies.as_mut().unwrap()[0].amount = amount.into();
        }
        if json["drop_levy"].as_bool() == Some(true) {
            bill.levies = None;
            bill.levies_total = Some("0.00".into());
            bill.total_charges = "2350.00".into();
        }
        export
    }

    #[test]
    fn passes_a_correctly_levied_bill() {
        assert!(checks(&levied_export(|_| {})).is_empty());
    }

    #[test]
    fn finds_a_wrong_levy_and_a_levy_left_off() {
        assert_eq!(checks(&levied_export(|j| j["levy_amount"] = "229.00".into())), vec!["levies"]);
        assert_eq!(
            checks(&levied_export(|j| j["drop_levy"] = true.into())),
            vec!["total_charges", "levies", "levies_total"]
        );
    }
}
