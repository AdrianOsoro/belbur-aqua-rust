//! A proposed tariff tried on real bills: what each would have charged, against what it did charge. For the
//! Tariffs page's "Try a change" (as WebAssembly in the browser), so the office sees a change's effect on the
//! customers' actual use before making it. Uses [`crate::bill::calculate`], the rules every bill is made by.

use crate::bill::{self, Refused};
use crate::fixed::{self, MONEY, READING};
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
pub struct Request {
    pub bills: Vec<PastBill>,
    pub brackets: Vec<Band>,
    pub standing_fee: String,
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

pub fn simulate(request: &Request) -> Result<Outcome, Invalid> {
    let money = |text: &str, what: &str| fixed::parse(text, MONEY).ok_or_else(|| Invalid(format!("{what} {text:?} is not an amount")));
    let reading = |text: &str, what: &str| fixed::parse(text, READING).ok_or_else(|| Invalid(format!("{what} {text:?} is not a reading")));
    let mut bands = request
        .brackets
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
    let fee = money(&request.standing_fee, "standing fee")?;

    let (mut charged_total, mut proposed_total) = (0i128, 0i128);
    let (mut more, mut less, mut same, mut uncovered) = (0, 0, 0, 0);
    let mut months: Vec<(String, i128, i128)> = Vec::new();
    let mut changes: Vec<(usize, i128, i128)> = Vec::new();
    for (index, past) in request.bills.iter().enumerate() {
        let charged = money(&past.charged, "charged")?;
        let proposed = match bill::calculate(
            &bands,
            fee,
            reading(&past.previous, "previous reading")?,
            reading(&past.current, "reading")?,
            past.months,
        ) {
            Ok(charges) => charges.total_charges,
            Err(Refused::NoBracket { .. } | Refused::CurrentBelowPrevious) => {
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
            bills: vec![],
            brackets: vec![band("0", None, "1O0")],
            standing_fee: "50".into(),
        };
        assert_eq!(simulate(&request).unwrap_err(), Invalid("rate \"1O0\" is not an amount".into()));
    }
}
