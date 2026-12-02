//! `BillingService::calculateForTariff()`: what a bill charges for two readings on a tariff, every amount in
//! whole units (see [`crate::fixed`]).

use crate::fixed::{self, MONEY, READING};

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

/// `BillingService::calculateForTariff()` with every amount in whole units (see [`crate::fixed`]).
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
