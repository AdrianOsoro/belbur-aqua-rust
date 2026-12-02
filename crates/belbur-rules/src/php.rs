//! The few PHP number behaviours the rules' messages depend on, reproduced exactly: a float written as a
//! string (`(string) $float`, precision 14), `round()` (PHP 8.4), and `App\Support\Decimal::format()`.

/// `(string) $float` with PHP's default `precision` of 14: "60", "13.333333333333", "1.0E+25".
pub fn float_to_string(value: f64) -> String {
    if value == 0.0 {
        return "0".into();
    }
    if !value.is_finite() {
        return if value.is_nan() {
            "NAN".into()
        } else if value > 0.0 {
            "INF".into()
        } else {
            "-INF".into()
        };
    }
    // Fourteen significant digits, correctly rounded, as zend_gcvt gets them from zend_dtoa.
    let scientific = format!("{:.13e}", value);
    let (mantissa, exponent) = scientific.split_once('e').expect("{:e} always has an exponent");
    let exponent: i32 = exponent.parse().expect("an integer exponent");
    let negative = mantissa.starts_with('-');
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let digits = digits.trim_end_matches('0');
    let sign = if negative { "-" } else { "" };

    if !(-4..14).contains(&exponent) {
        let (first, rest) = digits.split_at(1);
        let rest = if rest.is_empty() { "0" } else { rest };
        return format!("{sign}{first}.{rest}E{}{}", if exponent < 0 { '-' } else { '+' }, exponent.abs());
    }
    if exponent < 0 {
        return format!("{sign}0.{}{digits}", "0".repeat((-exponent - 1) as usize));
    }
    let point = exponent as usize + 1;
    if digits.len() <= point {
        format!("{sign}{digits}{}", "0".repeat(point - digits.len()))
    } else {
        format!("{sign}{}.{}", &digits[..point], &digits[point..])
    }
}

/// PHP 8.4's `round($value, $places)` (half away from zero), for `$places` ≥ 0.
pub fn round(value: f64, places: u32) -> f64 {
    if !value.is_finite() || value == 0.0 {
        return value;
    }
    let exponent = 10f64.powi(places as i32);
    let (mut integral, next) = if value >= 0.0 {
        let i = (value * exponent).floor();
        (i, i + 1.0)
    } else {
        let i = (value * exponent).ceil();
        (i, i - 1.0)
    };
    if next / exponent == value {
        integral = next;
    }
    // Beyond what a double holds exactly: rounding it is pointless.
    if integral.abs() >= 1e15 {
        return value;
    }
    let edge = ((integral + 0.5f64.copysign(integral)) / exponent).abs();
    if value.abs() >= edge {
        integral += 1.0f64.copysign(integral);
    }
    integral / exponent
}

/// `App\Support\Decimal::format()`: a plain decimal string to `scale` places, halves rounded up, with
/// thousands separators ("1,234.50"). `None` for anything Decimal would refuse (such as "1.0E+25").
pub fn decimal_format(value: &str, scale: usize) -> Option<String> {
    let value = if value.is_empty() { "0" } else { value };
    let (negative, unsigned) = match value.as_bytes().first() {
        Some(b'-') => (true, &value[1..]),
        Some(b'+') => (false, &value[1..]),
        _ => (false, value),
    };
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    let plain = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if (whole.is_empty() && fraction.is_empty()) || !plain(whole) || !plain(fraction) {
        return None;
    }
    // bcadd truncates to `scale`; Decimal::normalize then rounds a first dropped digit of 5 or more up.
    let mut digits: Vec<u8> = format!(
        "{}{:0<scale$}",
        if whole.is_empty() { "0" } else { whole },
        &fraction[..fraction.len().min(scale)]
    )
    .bytes()
    .map(|b| b - b'0')
    .collect();
    if fraction.len() > scale && fraction.as_bytes()[scale] >= b'5' {
        let mut i = digits.len();
        loop {
            if i == 0 {
                digits.insert(0, 1);
                break;
            }
            i -= 1;
            if digits[i] == 9 {
                digits[i] = 0;
            } else {
                digits[i] += 1;
                break;
            }
        }
    }
    let text: String = digits.iter().map(|d| char::from(b'0' + d)).collect();
    let (int_part, frac_part) = text.split_at(text.len() - scale);
    let int_part = int_part.trim_start_matches('0');
    let int_part = if int_part.is_empty() { "0" } else { int_part };
    let zero = int_part == "0" && frac_part.bytes().all(|b| b == b'0');
    let grouped = int_part
        .as_bytes()
        .rchunks(3)
        .rev()
        .map(|chunk| std::str::from_utf8(chunk).expect("ASCII digits"))
        .collect::<Vec<_>>()
        .join(",");
    Some(format!(
        "{}{grouped}{}{frac_part}",
        if negative && !zero { "-" } else { "" },
        if scale > 0 { "." } else { "" }
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats_as_php_writes_them() {
        assert_eq!(float_to_string(60.0), "60");
        assert_eq!(float_to_string(0.1 + 0.2), "0.3");
        assert_eq!(float_to_string(40.0 / 3.0), "13.333333333333");
        assert_eq!(float_to_string(1e25), "1.0E+25");
        assert_eq!(float_to_string(0.0001), "0.0001");
        assert_eq!(float_to_string(0.00001), "1.0E-5");
        assert_eq!(float_to_string(-2.5), "-2.5");
        assert_eq!(float_to_string(1e14), "1.0E+14");
        assert_eq!(float_to_string(1e13), "10000000000000");
        assert_eq!(float_to_string(123456789012345.0), "1.2345678901234E+14");
    }

    #[test]
    fn rounds_as_php_8_4() {
        assert_eq!(round(0.285, 2), 0.29); // 0.285 × 100 is 28.499999999999996 in binary; PHP 8.4 still gives 0.29 (checked)
        assert_eq!(round(1.955, 2), 1.96);
        assert_eq!(round(2.675, 2), 2.68);
        assert_eq!(round(-2.5, 0), -3.0);
        assert_eq!(round(60.0, 2), 60.0);
        assert_eq!(round(1.005, 2), 1.01);
        assert_eq!(round(5.015, 2), 5.02);
    }

    #[test]
    fn formats_as_decimal_format() {
        assert_eq!(decimal_format("1234.5", 2).as_deref(), Some("1,234.50"));
        assert_eq!(decimal_format("20.0000", 2).as_deref(), Some("20.00"));
        assert_eq!(decimal_format("9.995", 2).as_deref(), Some("10.00"));
        assert_eq!(decimal_format("999.5", 0).as_deref(), Some("1,000"));
        assert_eq!(decimal_format("1.0E+25", 2), None);
    }
}
