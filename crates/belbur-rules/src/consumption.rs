//! `App\Services\ConsumptionCheck`: whether a billing reading is so high it is probably a misread or a typo
//! (42.0 for 4.20 became a KES 8,705 bill), so it is saved only once someone has checked the dial and ticked
//! "I have checked the reading". Plus the checks the phone makes before keeping a reading with no signal.
//!
//! The arithmetic is PHP's: floats, as ConsumptionCheck::tooHigh() does, so the same reading gets the same
//! answer and the same sentence on the server and on the phone.

use crate::php;

/// More than this many times the meter's usual use per month...
pub const FACTOR: f64 = 3.0;
/// ...and at least this many m³: a few cubic metres more is never worth stopping for.
pub const MINIMUM: f64 = 5.0;
/// A meter with no usual use yet (a first bill, or only zero bills): at most this many m³ a month.
pub const NEW_METER_CEILING: f64 = 30.0;

/// `ConsumptionCheck::explain()`: why `reading` needs checking before it is saved, or `None`.
///
/// `previous` is the billing reading it is measured from, `usual_use` the meter's usual use a month (`None`
/// with no bills yet), `months` the months the bill will cover, `again` what to do once ticked ("save again").
pub fn too_high(reading: &str, previous: &str, usual_use: Option<&str>, months: u32, again: &str) -> Option<String> {
    let reading = php_float(reading)?;
    let months = months.max(1);
    let used = reading - php_float(previous).unwrap_or(0.0);
    let typical = usual_use.and_then(php_float).unwrap_or(0.0);
    // (A usual use of 0, a vacant house, is no measure either: it got no question at all.)
    let limit = if typical > 0.0 {
        FACTOR * typical * f64::from(months)
    } else {
        NEW_METER_CEILING * f64::from(months)
    };
    if used < MINIMUM || used <= limit {
        return None;
    }
    let format = |value: &str, scale| php::decimal_format(value, scale).unwrap_or_else(|| value.to_owned());
    let expected = if typical > 0.0 {
        format!(
            "more than three times the usual {} m³{}",
            format(&php::float_to_string(php::round(typical * f64::from(months), 2)), 2),
            if months > 1 {
                format!(" for {months} months")
            } else {
                String::new()
            }
        )
    } else {
        format!(
            "more than the {} m³ expected of a meter with no usual use yet",
            format(&php::float_to_string(limit), 0)
        )
    };
    Some(format!(
        "That is {} m³ since the previous reading ({}), {expected}. Check the dial{}. If the number is right, tick \"I have checked the reading\" and {again}.",
        format(&php::float_to_string(php::round(used, 2)), 2),
        format(previous, 2),
        if typical > 0.0 { "" } else { " and the starting reading" },
    ))
}

/// What the phone says about a reading before keeping it with no signal.
#[derive(Debug, PartialEq, serde::Serialize)]
pub struct ReadingCheck {
    /// The reading cannot be kept as typed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// It can, once "I have checked the reading" is ticked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub high_use: Option<String>,
    /// Probably two neighbouring digits swapped: the reading meant, offered to the agent (`swap::likely_swap`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub likely_swap: Option<crate::swap::LikelySwap>,
}

/// The phone's checks: a plain number with at most four decimals, not below the previous reading, the high-use
/// question, and (as a suggestion only) the reading meant when two neighbouring digits look swapped.
pub fn check_reading(reading: &str, previous: &str, usual_use: Option<&str>, months: u32) -> ReadingCheck {
    let text = reading.trim();
    if !is_plain_reading(text) {
        return ReadingCheck {
            error: Some("Type the reading as a number, with at most four decimals.".into()),
            high_use: None,
            likely_swap: None,
        };
    }
    let likely_swap = crate::swap::likely_swap(text, previous, usual_use, months);
    if php_float(text).unwrap_or(0.0) < php_float(previous).unwrap_or(0.0) {
        return ReadingCheck {
            error: Some(format!(
                "That is lower than the previous reading ({}). Check the dial.",
                short(previous)
            )),
            high_use: None,
            likely_swap,
        };
    }
    ReadingCheck {
        error: None,
        high_use: too_high(text, previous, usual_use, months, "save again"),
        likely_swap,
    }
}

/// Up to eight whole digits and four decimals, as the reading column holds.
fn is_plain_reading(text: &str) -> bool {
    let (whole, fraction) = match text.split_once('.') {
        Some((w, f)) => (w, Some(f)),
        None => (text, None),
    };
    (1..=8).contains(&whole.len())
        && whole.bytes().all(|b| b.is_ascii_digit())
        && fraction.is_none_or(|f| (1..=4).contains(&f.len()) && f.bytes().all(|b| b.is_ascii_digit()))
}

/// "20.0000" → "20", "20.5000" → "20.5": a stored reading as a person writes it.
fn short(decimal: &str) -> String {
    if decimal.contains('.') {
        decimal.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        decimal.to_owned()
    }
}

/// PHP's `(float)` of a numeric string (`is_numeric()` first): leading and trailing whitespace allowed.
fn php_float(text: &str) -> Option<f64> {
    let trimmed = text.trim_matches([' ', '\t', '\n', '\r', '\x0B', '\x0C']);
    let numeric = trimmed.strip_prefix(['+', '-']).unwrap_or(trimmed);
    let (mantissa, exponent) = match numeric.find(['e', 'E']) {
        Some(at) => (&numeric[..at], Some(&numeric[at + 1..])),
        None => (numeric, None),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    let valid = (!whole.is_empty() || !fraction.is_empty())
        && digits(whole)
        && digits(fraction)
        && exponent.is_none_or(|e| {
            let e = e.strip_prefix(['+', '-']).unwrap_or(e);
            !e.is_empty() && digits(e)
        });
    if valid { trimmed.parse().ok() } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_about_far_above_usual_use() {
        assert_eq!(
            too_high("80", "20.0000", Some("10.0000"), 1, "save again").as_deref(),
            Some(
                "That is 60.00 m³ since the previous reading (20.00), more than three times the usual 10.00 m³. Check the dial. If the number is right, tick \"I have checked the reading\" and save again."
            )
        );
        assert_eq!(too_high("50", "20.0000", Some("10.0000"), 1, "save again"), None); // exactly three times
        assert_eq!(too_high("24.9999", "20", None, 1, "save again"), None); // under 5 m³
    }

    #[test]
    fn a_new_meter_has_a_ceiling_per_month() {
        assert_eq!(
            too_high("70", "5.0000", None, 2, "save again").as_deref(),
            Some(
                "That is 65.00 m³ since the previous reading (5.00), more than the 60 m³ expected of a meter with no usual use yet. Check the dial and the starting reading. If the number is right, tick \"I have checked the reading\" and save again."
            )
        );
    }

    #[test]
    fn the_phone_refuses_what_cannot_be_a_reading() {
        let check = |r: &str| check_reading(r, "20.0000", Some("10.0000"), 1);
        assert_eq!(
            check("19").error.as_deref(),
            Some("That is lower than the previous reading (20). Check the dial.")
        );
        assert_eq!(
            check("12.34567").error.as_deref(),
            Some("Type the reading as a number, with at most four decimals.")
        );
        assert_eq!(
            check("1e3").error.as_deref(),
            Some("Type the reading as a number, with at most four decimals.")
        );
        assert_eq!(
            check("28.5"),
            ReadingCheck {
                error: None,
                high_use: None,
                likely_swap: None
            }
        );
        assert!(check("80").high_use.is_some());
    }

    #[test]
    fn reads_numbers_as_php_does() {
        assert_eq!(php_float(" 12.5 "), Some(12.5));
        assert_eq!(php_float("1e3"), Some(1000.0));
        assert_eq!(php_float(".5"), Some(0.5));
        assert_eq!(php_float("abc"), None);
        assert_eq!(php_float(""), None);
    }
}
