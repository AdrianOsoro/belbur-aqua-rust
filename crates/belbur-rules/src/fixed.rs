//! Exact decimals as whole numbers of their smallest unit: readings in ten-thousandths of a cubic metre
//! (NUMERIC(12, 4)), money in cents (NUMERIC(12, 2)). No floats anywhere, so the arithmetic is exactly
//! bcmath's: products are exact, division truncates, and rounding to cents is half away from zero
//! (`App\Support\Decimal::normalize`).

/// Ten-thousandths: readings and consumption.
pub const READING: u32 = 4;
/// Cents: rates and money.
pub const MONEY: u32 = 2;

/// The most whole digits read. The app's columns hold ten at most (NUMERIC(12, 2)); with twelve, no product here
/// (water × rate × percent, or anything × months) can come near i128's limit, so a figure the app could never have
/// stored is refused as bad input instead of overflowing part-way through a bill.
pub const MAX_WHOLE_DIGITS: usize = 12;
/// 1000%, in ten-thousandths of a percent: the app allows at most 100% (a check on the column).
const MAX_PERCENT: i128 = 10_000_000;

/// A plain decimal string ("12.5", "0.0000", "150.00") as units of `10^-scale`. `None` if it is not a plain
/// non-negative decimal or has more decimals than `scale`, which the database columns never do.
pub fn parse(text: &str, scale: u32) -> Option<i128> {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    if whole.is_empty() || !whole.bytes().all(|b| b.is_ascii_digit()) || !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if fraction.len() > scale as usize || whole.len() > MAX_WHOLE_DIGITS {
        return None;
    }
    let padded = format!("{fraction:0<width$}", width = scale as usize);
    Some(whole.parse::<i128>().ok()? * 10i128.pow(scale) + if padded.is_empty() { 0 } else { padded.parse::<i128>().ok()? })
}

/// A percentage (NUMERIC(7, 4)) in ten-thousandths of a percent, refused when it is absurd.
pub fn parse_percent(text: &str) -> Option<i128> {
    parse(text, 4).filter(|percent| *percent <= MAX_PERCENT)
}

/// Units of `10^-scale` written with exactly `scale` decimals, as the database returns them.
pub fn format(units: i128, scale: u32) -> String {
    let sign = if units < 0 { "-" } else { "" };
    let factor = 10i128.pow(scale);
    let (whole, fraction) = (units.abs() / factor, units.abs() % factor);
    if scale == 0 {
        format!("{sign}{whole}")
    } else {
        format!("{sign}{whole}.{fraction:0width$}", width = scale as usize)
    }
}

/// Rounds units of `10^-from` to `10^-to` (`to` < `from`), half away from zero.
pub fn round(units: i128, from: u32, to: u32) -> i128 {
    let factor = 10i128.pow(from - to);
    let half = factor / 2;
    if units >= 0 {
        (units + half) / factor
    } else {
        -((-units + half) / factor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_writes_database_decimals() {
        assert_eq!(parse("12.0000", READING), Some(120_000));
        assert_eq!(parse("12.5", READING), Some(125_000));
        assert_eq!(parse("150.00", MONEY), Some(15_000));
        assert_eq!(parse("0", MONEY), Some(0));
        assert_eq!(format(125_000, READING), "12.5000");
        assert_eq!(format(5, MONEY), "0.05");
        assert_eq!(format(-5, MONEY), "-0.05");
    }

    #[test]
    fn refuses_what_a_column_cannot_hold() {
        for text in ["", ".5", "-1", "1.23456", "1e3", "12,000", " 1"] {
            assert_eq!(parse(text, READING), None, "{text:?}");
        }
    }

    #[test]
    fn refuses_figures_too_big_to_be_real() {
        assert_eq!(parse("999999999999.99", MONEY), Some(99_999_999_999_999));
        for text in ["1000000000000", "99999999999999999999.00"] {
            assert_eq!(parse(text, MONEY), None, "{text:?}");
        }
        assert_eq!(parse_percent("100.0000"), Some(1_000_000));
        assert_eq!(parse_percent("1000.0001"), None);
    }

    #[test]
    fn rounds_half_away_from_zero() {
        // 1.0025 m³ at 10.00 is 10.025000: half a cent rounds up to 10.03 (banker's rounding would give 10.02).
        assert_eq!(round(10_025_000, 6, 2), 1003);
        assert_eq!(round(10_024_999, 6, 2), 1002);
        assert_eq!(round(-10_025_000, 6, 2), -1003);
    }
}
