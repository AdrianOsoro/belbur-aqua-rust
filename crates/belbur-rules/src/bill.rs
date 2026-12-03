//! `BillingService::calculateForTariff()`: what a bill charges for two readings on a tariff, every amount in
//! whole units (see [`crate::fixed`]).

use crate::fixed::{self, MONEY, READING};

/// How a tariff charges its bands (`TariffSchedule::WHOLE` / `STEPPED`; the billing engine, owner's choice 3 Dec
/// 2026).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize, Default)]
#[serde(rename_all = "UPPERCASE")]
pub enum BandMode {
    /// All of a month's water at the rate of the band it falls in (every tariff before the engine).
    #[default]
    Whole,
    /// Each band charges only its own part.
    Stepped,
}

/// A tariff as the calculation needs it.
#[derive(Debug, Clone, Copy)]
pub struct Tariff<'a> {
    /// (minimum, maximum, rate), lowest minimum first.
    pub brackets: &'a [(i128, Option<i128>, i128)],
    /// A month's standing fee.
    pub standing_fee: i128,
    pub mode: BandMode,
    /// A minimum charge a month, if any.
    pub minimum_charge: Option<i128>,
    /// Levies (0.5): name and percentage of the water charge in ten-thousandths of a percent (10% = 100_000), in
    /// the order the bill prints them.
    pub levies: &'a [(String, i128)],
}

/// One levy on a bill: its name, its percentage (ten-thousandths of a percent) and its amount to the cent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Levy {
    pub name: String,
    pub percent: i128,
    pub amount: i128,
}

/// One band's part of a step-by-step bill: from and to (None: the open top band) in ten-thousandths of a m³ (the
/// band's limits times the months covered), the water in it, its rate and its charge to the cent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaterBand {
    pub from: i128,
    pub to: Option<i128>,
    pub m3: i128,
    pub rate: i128,
    pub charge: i128,
}

/// What the rules give for one bill's readings on one tariff.
#[derive(Debug, PartialEq)]
pub struct Charges {
    pub consumption: i128,
    pub rate_per_m3: i128,
    pub consumption_charge: i128,
    pub standing_fee: i128,
    /// What a minimum charge added (0 without one, or when the bill came to more).
    pub minimum_top_up: i128,
    /// A step-by-step bill's bands (None on a whole-band bill).
    pub water_bands: Option<Vec<WaterBand>>,
    /// The tariff's levies on this bill (empty when it has none) and their total.
    pub levies: Vec<Levy>,
    pub levies_total: i128,
    pub total_charges: i128,
}

#[derive(Debug, PartialEq)]
pub enum Refused {
    CurrentBelowPrevious,
    NoBracket {
        usage_per_month: i128,
    },
    /// A step-by-step tariff whose bands do not start at 0 m³ (the app never makes one).
    SteppedNotFromZero,
}

/// `BillingService::calculateForTariff()` on a whole-band tariff with no minimum charge: every tariff before the
/// billing engine.
pub fn calculate(
    brackets: &[(i128, Option<i128>, i128)],
    tariff_standing_fee: i128,
    previous: i128,
    current: i128,
    months: u32,
) -> Result<Charges, Refused> {
    calculate_tariff(
        &Tariff {
            brackets,
            standing_fee: tariff_standing_fee,
            mode: BandMode::Whole,
            minimum_charge: None,
            levies: &[],
        },
        previous,
        current,
        months,
    )
}

/// `BillingService::calculateForTariff()` with every amount in whole units (see [`crate::fixed`]).
pub fn calculate_tariff(tariff: &Tariff, previous: i128, current: i128, months: u32) -> Result<Charges, Refused> {
    let months = i128::from(months.max(1));
    if current < previous {
        return Err(Refused::CurrentBelowPrevious);
    }
    let consumption = current - previous;
    let standing_fee = tariff.standing_fee * months;
    let (rate_per_m3, consumption_charge, water_bands) = match tariff.mode {
        BandMode::Whole => {
            // Truncated, not rounded: 27.9999 m³ over two months is 13.99995 a month, inside the band ending at 13.9999.
            let usage_per_month = consumption / months;
            let (_, _, rate) = tariff
                .brackets
                .iter()
                .find(|(min, max, _)| *min <= usage_per_month && max.is_none_or(|max| max >= usage_per_month))
                .ok_or(Refused::NoBracket { usage_per_month })?;
            // Ten-thousandths × cents = millionths of a shilling, exact; then to the cent, halves away from zero.
            (*rate, charge(consumption, *rate), None)
        }
        BandMode::Stepped => {
            let bands = stepped(tariff.brackets, consumption, months)?;
            let rate = bands.last().map_or(tariff.brackets[0].2, |band| band.rate);
            (rate, bands.iter().map(|band| band.charge).sum(), Some(bands))
        }
    };
    // A minimum charge a month tops the bill up to the minimum for its months, as its own line.
    let charged = consumption_charge + standing_fee;
    let minimum_top_up = tariff.minimum_charge.map_or(0, |minimum| (minimum * months - charged).max(0));
    // Each levy a percentage of the water charge only, to the cent, halves away from zero: cents × ten-thousandths
    // of a percent is 1/100 of a millionth of a shilling, exact (BillingService: bcdiv(bcmul(charge, %), 100)).
    let levies: Vec<Levy> = tariff
        .levies
        .iter()
        .map(|(name, percent)| Levy {
            name: name.clone(),
            percent: *percent,
            amount: fixed::round(consumption_charge * percent, MONEY + 4 + 2, MONEY),
        })
        .collect();
    let levies_total = levies.iter().map(|levy| levy.amount).sum();
    Ok(Charges {
        consumption,
        rate_per_m3,
        consumption_charge,
        standing_fee,
        minimum_top_up,
        water_bands,
        levies,
        levies_total,
        total_charges: charged + minimum_top_up + levies_total,
    })
}

/// Water × rate to the cent, halves away from zero.
fn charge(m3: i128, rate: i128) -> i128 {
    fixed::round(m3 * rate, READING + MONEY, MONEY)
}

/// `BillingService::steppedBands()`: each band from its own minimum to the next band's (both times the months),
/// with the water in it; bands with none are left out. Each band's charge is rounded on its own, so the lines on
/// the bill add up to its total.
fn stepped(brackets: &[(i128, Option<i128>, i128)], consumption: i128, months: i128) -> Result<Vec<WaterBand>, Refused> {
    if brackets.first().is_none_or(|(min, _, _)| *min != 0) {
        return Err(Refused::SteppedNotFromZero);
    }
    let mut bands = Vec::new();
    for (i, (min, _, rate)) in brackets.iter().enumerate() {
        let from = min * months;
        if consumption <= from {
            break;
        }
        let to = brackets.get(i + 1).map(|(next, _, _)| next * months);
        let upper = to.map_or(consumption, |to| consumption.min(to));
        let m3 = upper - from;
        bands.push(WaterBand {
            from,
            to,
            m3,
            rate: *rate,
            charge: charge(m3, *rate),
        });
    }
    Ok(bands)
}
