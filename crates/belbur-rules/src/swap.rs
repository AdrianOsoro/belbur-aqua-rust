//! Two neighbouring digits swapped: 1425 typed for 1245. One copy for both places that look for it: the meter
//! agent's phone while they are still at the meter (`check_reading`'s `likely_swap`, as WebAssembly), and the
//! nightly scan of billing histories (meter-patterns' `swapped_digits`).
//!
//! Only ever a suggestion: the phone asks "did you mean 1245?" and keeps what the agent typed unless they choose
//! the other figure. (No PHP counterpart: the server does not suggest readings.)

use crate::fixed;

/// Use within this share of usual (or within `MARGIN` m³ of it, for small users) counts as usual.
pub const SHARE: f64 = 0.6;
pub const MARGIN: f64 = 3.0;

/// Whether `used` m³ is a usual amount for a meter that usually uses `usual` m³ (over the same months).
pub fn usual(used: f64, usual: f64) -> bool {
    used >= 0.0 && (used - usual).abs() <= (SHARE * usual).max(MARGIN)
}

/// A reading (ten-thousandths of a m³) with each pair of neighbouring digits of its whole part swapped, never
/// giving it a leading 0 and leaving equal pairs alone. The decimals are kept as they are.
pub fn neighbour_swaps(reading: i64) -> Vec<i64> {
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

/// What the phone suggests: the reading the agent probably meant, as a person writes it, and why.
#[derive(Debug, PartialEq, serde::Serialize)]
pub struct LikelySwap {
    /// "1245" (as typed: with the decimals the agent typed).
    pub reading: String,
    pub message: String,
}

/// The reading the agent probably meant, when the typed one is not a usual amount (or is below the previous
/// reading) and exactly one neighbouring-digit swap gives a usual amount. None without a usual use to measure by.
///
/// `reading` is as typed, `previous` the billing reading it is measured from, `usual_use` the meter's usual use a
/// month, `months` the months the bill will cover.
pub fn likely_swap(reading: &str, previous: &str, usual_use: Option<&str>, months: u32) -> Option<LikelySwap> {
    let typed = reading.trim();
    let scale = typed.split_once('.').map_or(0, |(_, f)| f.len());
    let value = i64::try_from(fixed::parse(typed, 4)?).ok()?;
    let previous_value = i64::try_from(fixed::parse(previous.trim(), 4)?).ok()?;
    let months = f64::from(months.max(1));
    let usual_use = usual_use.and_then(|u| fixed::parse(u.trim(), 4)).map(|u| u as f64 / 10_000.0)?;
    if usual_use <= 0.0 {
        return None;
    }
    let expected = usual_use * months;
    let used = |v: i64| (v - previous_value) as f64 / 10_000.0;
    if usual(used(value), expected) {
        return None;
    }
    let fits: Vec<i64> = neighbour_swaps(value)
        .into_iter()
        .filter(|&v| v >= previous_value && usual(used(v), expected))
        .collect();
    let [likely] = fits[..] else {
        return None;
    };
    let shown = |v: i64| {
        fixed::format(i128::from(v), 4).split_once('.').map_or_else(
            || fixed::format(i128::from(v), 4),
            |(whole, fraction)| {
                if scale == 0 {
                    whole.to_owned()
                } else {
                    format!("{whole}.{}", &fraction[..scale])
                }
            },
        )
    };
    let amount = |m3: f64| {
        let rounded = (m3 * 10.0).round() / 10.0;
        if rounded.fract() == 0.0 {
            format!("{rounded:.0}")
        } else {
            format!("{rounded:.1}")
        }
    };
    let as_typed = if used(value) < 0.0 {
        format!("{} is lower than the last reading", shown(value))
    } else {
        format!("{} would be {} m³ since the last reading", shown(value), amount(used(value)))
    };
    Some(LikelySwap {
        reading: shown(likely),
        message: format!(
            "Did you mean {}? {as_typed}; {} would be {} m³, close to this meter's usual {} m³{}. Check the dial.",
            shown(likely),
            shown(likely),
            amount(used(likely)),
            amount(expected),
            if months > 1.0 {
                format!(" for {months} months")
            } else {
                " a month".into()
            },
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggests_the_one_swap_that_gives_usual_use() {
        // Last reading 1230, usually 15 m³ a month: 1425 typed, 1245 meant.
        let swap = likely_swap("1425", "1230.0000", Some("15.0000"), 1).unwrap();
        assert_eq!(swap.reading, "1245");
        assert_eq!(
            swap.message,
            "Did you mean 1245? 1425 would be 195 m³ since the last reading; 1245 would be 15 m³, close to this meter's usual 15 m³ a month. Check the dial."
        );
    }

    #[test]
    fn suggests_one_for_a_reading_below_the_last() {
        // Last reading 1300: 1132 typed, 1312 meant.
        let swap = likely_swap("1132", "1300", Some("12"), 1).unwrap();
        assert_eq!(swap.reading, "1312");
        assert!(
            swap.message
                .starts_with("Did you mean 1312? 1132 is lower than the last reading; 1312 would be 12 m³"),
            "{}",
            swap.message
        );
    }

    #[test]
    fn keeps_the_decimals_the_agent_typed() {
        assert_eq!(likely_swap("1425.5", "1230", Some("15"), 1).unwrap().reading, "1245.5");
        assert_eq!(likely_swap("1425.50", "1230", Some("15"), 1).unwrap().reading, "1245.50");
    }

    #[test]
    fn says_nothing_for_usual_use_no_usual_use_or_no_fit() {
        assert_eq!(likely_swap("1245", "1230", Some("15"), 1), None);
        assert_eq!(likely_swap("1425", "1230", None, 1), None);
        assert_eq!(likely_swap("1425", "1230", Some("0"), 1), None);
        // Nothing two digits apart fits: a real change, or a different slip.
        assert_eq!(likely_swap("1900", "1230", Some("15"), 1), None);
    }

    #[test]
    fn measures_over_the_months_the_bill_covers() {
        // Two months at 15: 30 expected. 1624 typed from 1230 (394): 1264 (34) fits; 6124 and 1642 do not.
        let swap = likely_swap("1624", "1230", Some("15"), 2).unwrap();
        assert_eq!(swap.reading, "1264");
        assert!(
            swap.message.ends_with("usual 30 m³ for 2 months. Check the dial."),
            "{}",
            swap.message
        );
    }

    #[test]
    fn swaps_neighbouring_digits_without_a_leading_zero() {
        let m3 = |whole: i64| whole * 10_000;
        assert_eq!(neighbour_swaps(m3(1425)), vec![m3(4125), m3(1245), m3(1452)]);
        assert_eq!(neighbour_swaps(m3(1045)), vec![m3(1405), m3(1054)]);
        assert_eq!(neighbour_swaps(m3(1100)), vec![m3(1010)]);
        assert_eq!(
            neighbour_swaps(m3(1425) + 5000),
            vec![m3(4125) + 5000, m3(1245) + 5000, m3(1452) + 5000]
        );
    }
}
