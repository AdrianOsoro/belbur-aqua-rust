//! A proposed tariff tried on real bills: what each would have charged, against what it did charge. For the
//! Tariffs page's "Try a change" (as WebAssembly in the browser), so the office sees a change's effect on the
//! customers' actual use before making it. Uses [`crate::bill::calculate_tariff`], the rules every bill is made by,
//! including a step-by-step band mode and a minimum charge (0.4).

use crate::bill::{self, Refused};
use crate::fixed::{self, MONEY, READING};
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
pub struct Request {
    pub bills: Vec<PastBill>,
    pub brackets: Vec<Band>,
    pub standing_fee: String,
    /// How the proposed bands charge (0.4; absent: whole-band, as before).
    #[serde(default)]
    pub band_mode: bill::BandMode,
    /// A proposed minimum charge a month (0.4; absent or null: none).
    #[serde(default)]
    pub minimum_charge: Option<String>,
    /// Proposed levies, each a percentage of the water charge (0.5; absent: none).
    #[serde(default)]
    pub levies: Vec<ProposedLevy>,
}

#[derive(Debug, Deserialize)]
pub struct ProposedLevy {
    pub name: String,
    /// "10", "2.5": a percentage of the water charge, more than 0 and at most 100.
    pub percent: String,
}

#[derive(Debug, Deserialize)]
pub struct PastBill {
    /// The billing month, "2026-10-01".
    pub period: String,
    pub previous: String,
    pub current: String,
    pub months: u32,
    /// What it charged (its total_charges).
    pub charged: String,
}

#[derive(Debug, Deserialize)]
pub struct Band {
    pub min: String,
    pub max: Option<String>,
    pub rate: String,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Outcome {
    pub bills: usize,
    pub charged: String,
    pub proposed: String,
    pub difference: String,
    /// Bills that would cost more, less, or the same.
    pub more: usize,
    pub less: usize,
    pub same: usize,
    /// Bills the proposed bands do not cover (a gap between bands): no charge can be worked out.
    pub uncovered: usize,
    pub by_month: Vec<Month>,
    /// The largest increases, then the largest decreases (up to ten each), by index in the request.
    pub biggest_increases: Vec<Change>,
    pub biggest_decreases: Vec<Change>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Month {
    pub period: String,
    pub charged: String,
    pub proposed: String,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Change {
    pub index: usize,
    pub charged: String,
    pub proposed: String,
    pub difference: String,
}

/// The request's numbers could not be read; the message says which.
#[derive(Debug, PartialEq)]
pub struct Invalid(pub String);

/// A tariff as typed (bands, fee, mode, minimum, levies), parsed into whole units: shared by the simulator and
/// the bill quote (`crate::quote`), so both read a tariff the same way.
pub(crate) struct ParsedTariff {
    pub bands: Vec<(i128, Option<i128>, i128)>,
    pub fee: i128,
    pub minimum: Option<i128>,
    pub levies: Vec<(String, i128)>,
}

impl ParsedTariff {
    pub fn rules(&self, mode: bill::BandMode) -> bill::Tariff<'_> {
        bill::Tariff {
            brackets: &self.bands,
            standing_fee: self.fee,
            mode,
            minimum_charge: self.minimum,
            levies: &self.levies,
        }
    }
}

pub(crate) fn parse_tariff(
    brackets: &[Band],
    standing_fee: &str,
    band_mode: bill::BandMode,
    minimum_charge: Option<&str>,
    proposed_levies: &[ProposedLevy],
) -> Result<ParsedTariff, Invalid> {
    let money = |text: &str, what: &str| fixed::parse(text, MONEY).ok_or_else(|| Invalid(format!("{what} {text:?} is not an amount")));
    let reading = |text: &str, what: &str| fixed::parse(text, READING).ok_or_else(|| Invalid(format!("{what} {text:?} is not a reading")));
    let mut bands = brackets
        .iter()
        .map(|b| {
            Ok((
                reading(&b.min, "band start")?,
                b.max
                    .as_deref()
                    .filter(|m| !m.trim().is_empty())
                    .map(|m| reading(m, "band end"))
                    .transpose()?,
                money(&b.rate, "rate")?,
            ))
        })
        .collect::<Result<Vec<_>, Invalid>>()?;
    bands.sort_by_key(|(min, _, _)| *min);
    let fee = money(standing_fee, "standing fee")?;
    let minimum = match minimum_charge {
        Some(text) if !text.trim().is_empty() => Some(money(text, "minimum charge")?),
        _ => None,
    };
    if band_mode == bill::BandMode::Stepped && bands.first().is_none_or(|(min, _, _)| *min != 0) {
        return Err(Invalid("A step-by-step tariff's first band must start at 0 m³.".into()));
    }
    let mut levies = Vec::new();
    for levy in proposed_levies {
        let percent = fixed::parse(levy.percent.trim(), 4)
            .filter(|p| *p > 0 && *p <= 1_000_000)
            .ok_or_else(|| {
                Invalid(format!(
                    "A levy is more than 0% and at most 100% of the water charge, not {:?}.",
                    levy.percent
                ))
            })?;
        levies.push((levy.name.clone(), percent));
    }
    Ok(ParsedTariff {
        bands,
        fee,
        minimum,
        levies,
    })
}

pub fn simulate(request: &Request) -> Result<Outcome, Invalid> {
    let money = |text: &str, what: &str| fixed::parse(text, MONEY).ok_or_else(|| Invalid(format!("{what} {text:?} is not an amount")));
    let reading = |text: &str, what: &str| fixed::parse(text, READING).ok_or_else(|| Invalid(format!("{what} {text:?} is not a reading")));
    let parsed = parse_tariff(
        &request.brackets,
        &request.standing_fee,
        request.band_mode,
        request.minimum_charge.as_deref(),
        &request.levies,
    )?;
    let tariff = parsed.rules(request.band_mode);

    let (mut charged_total, mut proposed_total) = (0i128, 0i128);
    let (mut more, mut less, mut same, mut uncovered) = (0, 0, 0, 0);
    let mut months: Vec<(String, i128, i128)> = Vec::new();
    let mut changes: Vec<(usize, i128, i128)> = Vec::new();
    for (index, past) in request.bills.iter().enumerate() {
        let charged = money(&past.charged, "charged")?;
        let proposed = match bill::calculate_tariff(
            &tariff,
            reading(&past.previous, "previous reading")?,
            reading(&past.current, "reading")?,
            past.months,
        ) {
            Ok(charges) => charges.total_charges,
            Err(Refused::NoBracket { .. } | Refused::CurrentBelowPrevious | Refused::SteppedNotFromZero) => {
                uncovered += 1;
                continue;
            }
        };
        charged_total += charged;
        proposed_total += proposed;
        match proposed.cmp(&charged) {
            std::cmp::Ordering::Greater => more += 1,
            std::cmp::Ordering::Less => less += 1,
            std::cmp::Ordering::Equal => same += 1,
        }
        match months.iter_mut().find(|(p, _, _)| *p == past.period) {
            Some(month) => {
                month.1 += charged;
                month.2 += proposed;
            }
            None => months.push((past.period.clone(), charged, proposed)),
        }
        changes.push((index, charged, proposed));
    }
    months.sort_by(|a, b| a.0.cmp(&b.0));
    let show = |units: i128| fixed::format(units, MONEY);
    let change = |&(index, charged, proposed): &(usize, i128, i128)| Change {
        index,
        charged: show(charged),
        proposed: show(proposed),
        difference: show(proposed - charged),
    };
    let mut increases: Vec<_> = changes.iter().filter(|c| c.2 > c.1).collect();
    increases.sort_by_key(|c| std::cmp::Reverse(c.2 - c.1));
    let mut decreases: Vec<_> = changes.iter().filter(|c| c.2 < c.1).collect();
    decreases.sort_by_key(|c| c.2 - c.1);

    Ok(Outcome {
        bills: request.bills.len(),
        charged: show(charged_total),
        proposed: show(proposed_total),
        difference: show(proposed_total - charged_total),
        more,
        less,
        same,
        uncovered,
        by_month: months
            .into_iter()
            .map(|(period, c, p)| Month {
                period,
                charged: show(c),
                proposed: show(p),
            })
            .collect(),
        biggest_increases: increases.into_iter().take(10).map(change).collect(),
        biggest_decreases: decreases.into_iter().take(10).map(change).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn past(period: &str, previous: &str, current: &str, months: u32, charged: &str) -> PastBill {
        PastBill {
            period: period.into(),
            previous: previous.into(),
            current: current.into(),
            months,
            charged: charged.into(),
        }
    }

    fn band(min: &str, max: Option<&str>, rate: &str) -> Band {
        Band {
            min: min.into(),
            max: max.map(Into::into),
            rate: rate.into(),
        }
    }

    #[test]
    fn the_same_tariff_changes_nothing() {
        // 0–13.9999 at 100, then 150; 50 a month standing fee: what these bills were charged.
        let request = Request {
            band_mode: bill::BandMode::Whole,
            minimum_charge: None,
            levies: Vec::new(),
            bills: vec![
                past("2026-09-01", "0", "10", 1, "1050.00"),
                past("2026-10-01", "10", "30", 1, "3050.00"),
            ],
            brackets: vec![band("0", Some("13.9999"), "100.00"), band("14", None, "150.00")],
            standing_fee: "50.00".into(),
        };
        let outcome = simulate(&request).unwrap();
        assert_eq!(
            (outcome.charged.as_str(), outcome.proposed.as_str(), outcome.difference.as_str()),
            ("4100.00", "4100.00", "0.00")
        );
        assert_eq!((outcome.more, outcome.less, outcome.same), (0, 0, 2));
    }

    #[test]
    fn a_higher_top_band_costs_heavy_users_more() {
        let request = Request {
            band_mode: bill::BandMode::Whole,
            minimum_charge: None,
            levies: Vec::new(),
            bills: vec![
                past("2026-09-01", "0", "10", 1, "1050.00"),
                past("2026-10-01", "10", "30", 1, "3050.00"),
            ],
            brackets: vec![band("0", Some("13.9999"), "100.00"), band("14", None, "175.00")],
            standing_fee: "50.00".into(),
        };
        let outcome = simulate(&request).unwrap();
        assert_eq!(outcome.difference, "500.00"); // 20 m³ × 25 more
        assert_eq!((outcome.more, outcome.less, outcome.same), (1, 0, 1));
        assert_eq!(
            outcome.biggest_increases,
            vec![Change {
                index: 1,
                charged: "3050.00".into(),
                proposed: "3550.00".into(),
                difference: "500.00".into()
            }]
        );
        assert_eq!(
            outcome.by_month.iter().map(|m| m.period.as_str()).collect::<Vec<_>>(),
            ["2026-09-01", "2026-10-01"]
        );
    }

    #[test]
    fn counts_bills_a_gap_between_bands_leaves_without_a_charge() {
        let request = Request {
            band_mode: bill::BandMode::Whole,
            minimum_charge: None,
            levies: Vec::new(),
            bills: vec![past("2026-09-01", "0", "12", 1, "1250.00")],
            brackets: vec![band("0", Some("9.9999"), "100.00"), band("14", None, "150.00")],
            standing_fee: "50.00".into(),
        };
        let outcome = simulate(&request).unwrap();
        assert_eq!((outcome.uncovered, outcome.proposed.as_str()), (1, "0.00"));
    }

    #[test]
    fn says_which_number_it_cannot_read() {
        let request = Request {
            band_mode: bill::BandMode::Whole,
            minimum_charge: None,
            levies: Vec::new(),
            bills: vec![],
            brackets: vec![band("0", None, "1O0")],
            standing_fee: "50".into(),
        };
        assert_eq!(simulate(&request).unwrap_err(), Invalid("rate \"1O0\" is not an amount".into()));
    }

    #[test]
    fn tries_a_step_by_step_tariff_with_a_minimum_charge() {
        // Belbur's bands 0–3.9999 @ 95 and 4+ @ 125, standing 200, minimum 300 a month.
        let brackets = vec![
            Band {
                min: "0".into(),
                max: Some("3.9999".into()),
                rate: "95".into(),
            },
            Band {
                min: "4".into(),
                max: None,
                rate: "125".into(),
            },
        ];
        let request = Request {
            band_mode: bill::BandMode::Stepped,
            minimum_charge: Some("300".into()),
            levies: Vec::new(),
            // 10 m³: 4 × 95 + 6 × 125 = 1,130 + 200; 0.5 m³: 47.50 + 200, topped up to 300.
            bills: vec![
                past("2026-10-01", "0", "10", 1, "1450.00"),
                past("2026-10-01", "0", "0.5", 1, "247.50"),
            ],
            brackets,
            standing_fee: "200".into(),
        };
        let outcome = simulate(&request).unwrap();
        assert_eq!(outcome.proposed, "1630.00");
        assert_eq!((outcome.more, outcome.less), (1, 1));
    }

    #[test]
    fn refuses_a_step_by_step_proposal_that_does_not_start_at_zero() {
        let request = Request {
            band_mode: bill::BandMode::Stepped,
            minimum_charge: None,
            levies: Vec::new(),
            bills: vec![past("2026-10-01", "0", "10", 1, "1450.00")],
            brackets: vec![Band {
                min: "1".into(),
                max: None,
                rate: "95".into(),
            }],
            standing_fee: "200".into(),
        };
        assert_eq!(
            simulate(&request).unwrap_err().0,
            "A step-by-step tariff's first band must start at 0 m³."
        );
    }

    #[test]
    fn tries_proposed_levies_on_the_water_charge_only() {
        // 10 m³ at a flat 100: water 1,000 + 200 standing; a 10% levy is 100.00 and 2.5% is 25.00.
        let request = Request {
            band_mode: bill::BandMode::Whole,
            minimum_charge: None,
            levies: vec![
                ProposedLevy {
                    name: "Sewerage levy".into(),
                    percent: "10".into(),
                },
                ProposedLevy {
                    name: "Conservation levy".into(),
                    percent: "2.5".into(),
                },
            ],
            bills: vec![past("2026-10-01", "0", "10", 1, "1200.00")],
            brackets: vec![Band {
                min: "0".into(),
                max: None,
                rate: "100".into(),
            }],
            standing_fee: "200".into(),
        };
        assert_eq!(simulate(&request).unwrap().proposed, "1325.00");
        let too_much = Request {
            levies: vec![ProposedLevy {
                name: "Too much".into(),
                percent: "101".into(),
            }],
            ..request
        };
        assert!(
            simulate(&too_much)
                .unwrap_err()
                .0
                .starts_with("A levy is more than 0% and at most 100%")
        );
    }
}
