//! What a bill would be for so much water on a tariff, line by line, exactly as a real bill is made
//! (`crate::bill::calculate_tariff`): for the office's bill calculator at the counter ("what would 20 m³ cost
//! me?"), worked out in the browser as WebAssembly. Water as m³ used, or as two readings; over one month or more.

use crate::bill::{self, Refused};
use crate::fixed::{self, MONEY, READING};
use crate::simulate::{Band, Invalid, ProposedLevy, parse_tariff};
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
pub struct Request {
    pub brackets: Vec<Band>,
    pub standing_fee: String,
    #[serde(default)]
    pub band_mode: bill::BandMode,
    #[serde(default)]
    pub minimum_charge: Option<String>,
    #[serde(default)]
    pub levies: Vec<ProposedLevy>,
    /// The early payment discount's percentage of the water charge, if the tariff gives one.
    #[serde(default)]
    pub early_discount_percent: Option<String>,
    /// m³ used, or the previous and current readings.
    #[serde(default)]
    pub water: Option<String>,
    #[serde(default)]
    pub previous: Option<String>,
    #[serde(default)]
    pub current: Option<String>,
    /// Months the bill covers (1 unless a reading was missed).
    #[serde(default = "one")]
    pub months: u32,
}

fn one() -> u32 {
    1
}

/// Every line of the bill, as the app prints amounts ("2075.00", "15.0000").
#[derive(Debug, PartialEq, Serialize)]
pub struct Quote {
    pub water_m3: String,
    pub rate_per_m3: String,
    pub water_charge: String,
    /// A step-by-step tariff's bands (None: whole-band).
    pub water_bands: Option<Vec<QuotedBand>>,
    pub standing_fee: String,
    pub minimum_top_up: String,
    pub levies: Vec<QuotedLevy>,
    pub total: String,
    /// What paying in full in time would give back, if the tariff has an early payment discount.
    pub early_discount: Option<String>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct QuotedBand {
    pub from: String,
    pub to: Option<String>,
    pub m3: String,
    pub rate: String,
    pub charge: String,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct QuotedLevy {
    pub name: String,
    pub percent: String,
    pub amount: String,
}

pub fn quote(request: &Request) -> Result<Quote, Invalid> {
    let parsed = parse_tariff(
        &request.brackets,
        &request.standing_fee,
        request.band_mode,
        request.minimum_charge.as_deref(),
        &request.levies,
    )?;
    let reading = |text: &str, what: &str| {
        fixed::parse(text.trim(), READING).ok_or_else(|| Invalid(format!("Type the {what} as a number, with at most four decimals.")))
    };
    let (previous, current) = match (&request.water, &request.previous, &request.current) {
        (Some(water), _, _) if !water.trim().is_empty() => (0, reading(water, "water used")?),
        (_, Some(previous), Some(current)) => (reading(previous, "previous reading")?, reading(current, "current reading")?),
        _ => return Err(Invalid("Type the water used, or the previous and current readings.".into())),
    };
    if !(1..=24).contains(&request.months) {
        return Err(Invalid("A bill covers 1 to 24 months.".into()));
    }
    let charges = bill::calculate_tariff(&parsed.rules(request.band_mode), previous, current, request.months).map_err(|refused| {
        Invalid(match refused {
            Refused::CurrentBelowPrevious => "The current reading is lower than the previous one.".into(),
            Refused::NoBracket { usage_per_month } => format!(
                "No band covers {} m³ a month: check the bands.",
                fixed::format(usage_per_month, READING)
            ),
            Refused::SteppedNotFromZero => "A step-by-step tariff's first band must start at 0 m³.".into(),
        })
    })?;
    let early_discount = match &request.early_discount_percent {
        Some(text) if !text.trim().is_empty() => {
            let percent = fixed::parse(text.trim(), 4)
                .filter(|p| *p > 0 && *p <= 1_000_000)
                .ok_or_else(|| Invalid(format!("An early payment discount is more than 0% and at most 100%, not {text:?}.")))?;
            // As BillingService: a percentage of the water charge, to the cent, halves away from zero.
            Some(fixed::format(
                fixed::round(charges.consumption_charge * percent, MONEY + 4 + 2, MONEY),
                MONEY,
            ))
        }
        _ => None,
    };
    let money = |units: i128| fixed::format(units, MONEY);
    Ok(Quote {
        water_m3: fixed::format(charges.consumption, READING),
        rate_per_m3: money(charges.rate_per_m3),
        water_charge: money(charges.consumption_charge),
        water_bands: charges.water_bands.map(|bands| {
            bands
                .into_iter()
                .map(|b| QuotedBand {
                    from: fixed::format(b.from, READING),
                    to: b.to.map(|to| fixed::format(to, READING)),
                    m3: fixed::format(b.m3, READING),
                    rate: money(b.rate),
                    charge: money(b.charge),
                })
                .collect()
        }),
        standing_fee: money(charges.standing_fee),
        minimum_top_up: money(charges.minimum_top_up),
        levies: charges
            .levies
            .into_iter()
            .map(|l| QuotedLevy {
                name: l.name,
                percent: fixed::format(l.percent, 4),
                amount: money(l.amount),
            })
            .collect(),
        total: money(charges.total_charges),
        early_discount,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Belbur's real bands, standing fee 200.
    fn request(mode: bill::BandMode, water: &str) -> Request {
        let band = |min: &str, max: Option<&str>, rate: &str| Band {
            min: min.into(),
            max: max.map(Into::into),
            rate: rate.into(),
        };
        Request {
            brackets: vec![
                band("0", Some("3.9999"), "95"),
                band("4", Some("6.9999"), "125"),
                band("7", Some("10.9999"), "155"),
                band("11", Some("15.9999"), "175"),
                band("16", Some("20.9999"), "195"),
                band("21", None, "225"),
            ],
            standing_fee: "200".into(),
            band_mode: mode,
            minimum_charge: None,
            levies: Vec::new(),
            early_discount_percent: None,
            water: Some(water.into()),
            previous: None,
            current: None,
            months: 1,
        }
    }

    #[test]
    fn quotes_a_whole_band_bill() {
        let quote = quote(&request(bill::BandMode::Whole, "15")).unwrap();
        assert_eq!(
            (quote.water_charge.as_str(), quote.total.as_str(), quote.rate_per_m3.as_str()),
            ("2625.00", "2825.00", "175.00")
        );
        assert_eq!(quote.water_bands, None);
    }

    #[test]
    fn quotes_a_stepped_bill_with_a_levy_and_the_discount_on_offer() {
        let mut r = request(bill::BandMode::Stepped, "15");
        r.levies = vec![ProposedLevy {
            name: "Sewerage levy".into(),
            percent: "10".into(),
        }];
        r.early_discount_percent = Some("2".into());
        let quote = quote(&r).unwrap();
        // 380 + 375 + 620 + 700 = 2,075; levy 207.50; + 200 standing; 2% of 2,075 = 41.50 off if paid in time.
        assert_eq!(quote.water_charge, "2075.00");
        assert_eq!(quote.water_bands.as_ref().unwrap().len(), 4);
        assert_eq!(quote.levies[0].amount, "207.50");
        assert_eq!(quote.total, "2482.50");
        assert_eq!(quote.early_discount.as_deref(), Some("41.50"));
    }

    #[test]
    fn quotes_from_two_readings_over_two_months_with_a_minimum() {
        let mut r = request(bill::BandMode::Whole, "");
        r.water = None;
        r.previous = Some("1230".into());
        r.current = Some("1230.5".into());
        r.months = 2;
        r.minimum_charge = Some("300".into());
        let quote = quote(&r).unwrap();
        // 0.5 m³ × 95 = 47.50 + 400 standing = 447.50, topped up to 600.
        assert_eq!(
            (quote.water_m3.as_str(), quote.minimum_top_up.as_str(), quote.total.as_str()),
            ("0.5000", "152.50", "600.00")
        );
    }

    #[test]
    fn says_what_is_wrong_in_words() {
        let mut r = request(bill::BandMode::Whole, "");
        r.water = None;
        assert_eq!(
            quote(&r).unwrap_err().0,
            "Type the water used, or the previous and current readings."
        );
        r.previous = Some("20".into());
        r.current = Some("19".into());
        assert_eq!(quote(&r).unwrap_err().0, "The current reading is lower than the previous one.");
        let mut many = request(bill::BandMode::Whole, "5");
        many.months = 30;
        assert_eq!(quote(&many).unwrap_err().0, "A bill covers 1 to 24 months.");
        assert_eq!(
            quote(&request(bill::BandMode::Whole, "abc")).unwrap_err().0,
            "Type the water used as a number, with at most four decimals."
        );
    }
}
