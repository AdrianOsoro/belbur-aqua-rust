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
//! - total = consumption charge + standing fee.
//! - The tariff is the one for the connection's category in force on the billing month (latest start wins).
//!
//! The charges are checked against the bill's own tariff, as a correction recalculates them; a bill on a
//! different tariff than the one in force is reported separately.

pub mod fixed;

use fixed::{MONEY, READING};
use serde::{Deserialize, Serialize};

pub const FORMAT: u32 = 1;

#[derive(Debug, Deserialize)]
pub struct Export {
    pub format: u32,
    #[serde(default)]
    pub period: Option<String>,
    pub tariffs: Vec<Tariff>,
    pub bills: Vec<Bill>,
}

#[derive(Debug, Deserialize)]
pub struct Tariff {
    pub id: u64,
    pub category: String,
    pub effective_from: String,
    pub effective_to: Option<String>,
    pub standing_fee: String,
    pub brackets: Vec<Bracket>,
}

#[derive(Debug, Deserialize)]
pub struct Bracket {
    pub min_consumption: String,
    pub max_consumption: Option<String>,
    pub rate_per_m3: String,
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
}

/// The export cannot be checked at all (wrong format, a number that is not a decimal, a missing tariff row).
#[derive(Debug, PartialEq)]
pub struct Invalid(pub String);

/// What the rules give for one bill's readings on one tariff.
#[derive(Debug, PartialEq)]
pub struct Charges {
    pub consumption: i128,
    pub rate_per_m3: i128,
    pub consumption_charge: i128,
    pub standing_fee: i128,
    pub total_charges: i128,
}

#[derive(Debug, PartialEq)]
pub enum Refused {
    CurrentBelowPrevious,
    NoBracket { usage_per_month: i128 },
}

struct ParsedTariff<'a> {
    source: &'a Tariff,
    standing_fee: i128,
    /// (minimum, maximum, rate), lowest minimum first.
    brackets: Vec<(i128, Option<i128>, i128)>,
}

/// `BillingService::calculateForTariff()` with every amount in whole units (see [`fixed`]).
pub fn calculate(
    brackets: &[(i128, Option<i128>, i128)],
    tariff_standing_fee: i128,
    previous: i128,
    current: i128,
    months: u32,
) -> Result<Charges, Refused> {
    let months = i128::from(months.max(1));
    if current < previous {
        return Err(Refused::CurrentBelowPrevious);
    }
    let consumption = current - previous;
    // Truncated, not rounded: 27.9999 m³ over two months is 13.99995 a month, inside the band ending at 13.9999.
    let usage_per_month = consumption / months;
    let (_, _, rate) = brackets
        .iter()
        .find(|(min, max, _)| *min <= usage_per_month && max.is_none_or(|max| max >= usage_per_month))
        .ok_or(Refused::NoBracket { usage_per_month })?;
    // Ten-thousandths × cents = millionths of a shilling, exact; then to the cent, halves away from zero.
    let consumption_charge = fixed::round(consumption * rate, READING + MONEY, MONEY);
    let standing_fee = tariff_standing_fee * months;
    Ok(Charges {
        consumption,
        rate_per_m3: *rate,
        consumption_charge,
        standing_fee,
        total_charges: consumption_charge + standing_fee,
    })
}

pub fn check(export: &Export) -> Result<Report, Invalid> {
    if export.format != FORMAT {
        return Err(Invalid(format!("this checker reads export format {FORMAT}, not {}", export.format)));
    }
    let tariffs = export.tariffs.iter().map(parse_tariff).collect::<Result<Vec<_>, _>>()?;
    let mut findings = Vec::new();
    for bill in &export.bills {
        findings.extend(check_bill(bill, &tariffs)?);
    }
    let mut with_findings: Vec<u64> = findings.iter().map(|f| f.bill_id).collect();
    with_findings.dedup();
    Ok(Report {
        format: FORMAT,
        period: export.period.clone(),
        bills_checked: export.bills.len(),
        bills_with_findings: with_findings.len(),
        findings,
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

    match calculate(&tariff.brackets, tariff.standing_fee, previous, current, bill.months_covered) {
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
    Ok(ParsedTariff {
        source: tariff,
        standing_fee,
        brackets,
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
}
