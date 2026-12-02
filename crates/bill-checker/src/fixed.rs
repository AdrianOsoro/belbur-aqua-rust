//! Exact decimals as whole numbers of their smallest unit: readings in ten-thousandths of a cubic metre
//! (NUMERIC(12, 4)), money in cents (NUMERIC(12, 2)). No floats anywhere, so the arithmetic is exactly
//! bcmath's: products are exact, division truncates, and rounding to cents is half away from zero
//! (`App\Support\Decimal::normalize`).

/// Ten-thousandths: readings and consumption.
pub const READING: u32 = 4;
/// Cents: rates and money.
pub const MONEY: u32 = 2;

/// A plain decimal string ("12.5", "0.0000", "150.00") as units of `10^-scale`. `None` if it is not a plain
/// non-negative decimal or has more decimals than `scale`, which the database columns never do.
pub fn parse(text: &str, scale: u32) -> Option<i128> {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    if whole.is_empty() || !whole.bytes().all(|b| b.is_ascii_digit()) || !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if fraction.len() > scale as usize || whole.len() > 20 {
        return None;
    }
    let padded = format!("{fraction:0<width$}", width = scale as usize);
    Some(whole.parse::<i128>().ok()? * 10i128.pow(scale) + if padded.is_empty() { 0 } else { padded.parse::<i128>().ok()? })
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
    fn rounds_half_away_from_zero() {
        // 1.0025 m³ at 10.00 is 10.025000: half a cent rounds up to 10.03 (banker's rounding would give 10.02).
        assert_eq!(round(10_025_000, 6, 2), 1003);
        assert_eq!(round(10_024_999, 6, 2), 1002);
        assert_eq!(round(-10_025_000, 6, 2), -1003);
    }
}
