//! Readings the office took back with their bills (belbur-aqua's `ReadingReversalService`): what must be true after.
//!
//! - `reversed_bill_back`: a reversed bill is among the bills again. Its id is never used for another bill, so
//!   something put it back.
//! - `starts_from_reversed`: a bill counts its water from a reversed reading: it starts at that reading's value, and
//!   no other bill of the meter ends there. The water before it would never be billed.
//!
//! And of each reversal itself (`audit`), from the copy the app kept:
//!
//! - `kept_bill`: the kept bill's charges are not what its readings and tariff give: the copy is not the bill made.
//! - `kept_reading`: the kept bill does not end at the reading that was reversed.
//! - `released`: the money given back is not the sum of what was on the bill, to the cent.
//! - `released_above_bill`: more was given back than the bill charged.

use crate::fixed::{self, MONEY, READING};
use crate::{Bill, Export, Finding, Invalid, ParsedTariff, check_bill};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Deserialize)]
pub struct Reversal {
    /// The id the bill had.
    pub bill_id: u64,
    pub meter_installation_id: u64,
    /// The month it billed, "2026-11-01".
    pub billing_period: String,
    /// Where the reversed bill started.
    pub previous_reading: String,
    /// The reading that was reversed.
    pub reading_value: String,
    /// The reversal's own id in the app, what a finding about it names.
    pub id: u64,
    /// The bill as the app kept it.
    pub bill: Bill,
    /// What was on the bill from each payment when it was reversed.
    pub paid: Vec<String>,
    /// What the app says it gave back.
    pub released_amount: String,
}

/// One thing wrong with one reversal.
#[derive(Debug, PartialEq, Serialize)]
pub struct ReversalFinding {
    pub reversal_id: u64,
    pub bill_number: String,
    pub check: &'static str,
    pub expected: String,
    pub actual: String,
}

/// Each reversal worked out again from the copy the app kept.
pub(crate) fn audit(export: &Export, tariffs: &[ParsedTariff]) -> Result<Vec<ReversalFinding>, Invalid> {
    let mut findings = Vec::new();
    for r in &export.reversals {
        let number = |text: &str, scale: u32, field: &str| {
            fixed::parse(text, scale).ok_or_else(|| Invalid(format!("reversal {}: {field} {text:?} is not a decimal", r.id)))
        };
        let mut found = |check: &'static str, expected: String, actual: String| {
            findings.push(ReversalFinding {
                reversal_id: r.id,
                bill_number: r.bill.bill_number.clone(),
                check,
                expected,
                actual,
            });
        };
        for f in check_bill(&r.bill, tariffs)? {
            // (Which tariff is in force depends on the connection's category now, not when it was billed.)
            if !matches!(f.check, "tariff" | "no_tariff_in_force") {
                let text = |value: Option<String>| format!("{} {}", f.check, value.as_deref().unwrap_or("none"));
                found("kept_bill", text(f.expected.clone()), text(f.actual.clone()));
            }
        }
        let (value, current) = (
            number(&r.reading_value, READING, "reading_value")?,
            number(&r.bill.current_reading, READING, "current_reading")?,
        );
        if value != current {
            found("kept_reading", fixed::format(value, READING), fixed::format(current, READING));
        }
        let mut paid: i128 = 0;
        for amount in &r.paid {
            paid += number(amount, MONEY, "paid")?;
        }
        let released = number(&r.released_amount, MONEY, "released_amount")?;
        if released != paid {
            found("released", fixed::format(paid, MONEY), fixed::format(released, MONEY));
        }
        let total = number(&r.bill.total_charges, MONEY, "total_charges")?;
        if released > total {
            found(
                "released_above_bill",
                format!("{} or less", fixed::format(total, MONEY)),
                fixed::format(released, MONEY),
            );
        }
    }
    Ok(findings)
}

pub fn check(export: &Export) -> Result<Vec<Finding>, Invalid> {
    if export.reversals.is_empty() {
        return Ok(Vec::new());
    }
    let reading =
        |text: &str, whose: &str| fixed::parse(text, READING).ok_or_else(|| Invalid(format!("{whose}: reading {text:?} is not a decimal")));
    let reversed_bills: BTreeSet<u64> = export.reversals.iter().map(|r| r.bill_id).collect();
    // Each meter's reversed readings: (month, reading).
    let mut reversed: BTreeMap<u64, Vec<(&str, i128)>> = BTreeMap::new();
    for r in &export.reversals {
        let whose = format!("reversed bill {}", r.bill_id);
        let value = reading(&r.reading_value, &whose)?;
        // (A reversed bill for no water ended where it started: a later bill rightly starts there.)
        if value != reading(&r.previous_reading, &whose)? {
            reversed
                .entry(r.meter_installation_id)
                .or_default()
                .push((&r.billing_period, value));
        }
    }
    let mut by_meter: BTreeMap<u64, Vec<&Bill>> = BTreeMap::new();
    for bill in &export.bills {
        if let Some(meter) = bill.meter_installation_id
            && reversed.contains_key(&meter)
        {
            by_meter.entry(meter).or_default().push(bill);
        }
    }

    let mut findings = Vec::new();
    for bill in &export.bills {
        let finding = |check: &'static str, actual: Option<String>| Finding {
            bill_id: bill.id,
            bill_number: bill.bill_number.clone(),
            check,
            expected: None,
            actual,
        };
        if reversed_bills.contains(&bill.id) {
            findings.push(finding("reversed_bill_back", None));
            continue;
        }
        // Only with every month in the export: the bill that ends where this one starts may be in another month.
        let Some(meter) = bill.meter_installation_id.filter(|_| export.period.is_none()) else {
            continue;
        };
        let Some(readings) = reversed.get(&meter) else { continue };
        let start = reading(&bill.previous_reading, &bill.bill_number)?;
        let from_reversed = readings
            .iter()
            .any(|(month, value)| *value == start && *month <= bill.billing_period.as_str());
        if !from_reversed {
            continue;
        }
        let mut rightly = false;
        for other in &by_meter[&meter] {
            rightly |= other.billing_period < bill.billing_period && reading(&other.current_reading, &other.bill_number)? == start;
        }
        if !rightly {
            findings.push(finding("starts_from_reversed", Some(bill.previous_reading.clone())));
        }
    }
    Ok(findings)
}
