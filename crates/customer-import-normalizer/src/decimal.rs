//! Exact decimals from source cells: `CustomerImportNormalizer::parseDecimal()` and `plainMoney()`.

use regex::Regex;
use std::sync::LazyLock;

const MAX_EXPONENT: &str = "4096";

static DECIMAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A([+-]?)([0-9]+(?:\.[0-9]*)?|\.[0-9]+)(?:[eE]([+-]?[0-9]+))?\z").unwrap());
// ASCII-only and case-insensitive, as PHP's patterns without the `u` flag.
static CURRENCY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i-u)\A(?:KES|KSHS?|SH)\.?\s*").unwrap());
static BRACKETS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A\((.*)\)\z").unwrap());
static GROUPED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A-?[0-9]{1,3}(?:,[0-9]{3})+(?:\.[0-9]+)?\z").unwrap());

#[derive(Debug, PartialEq)]
pub struct Parsed {
    pub negative: bool,
    pub integer: String,
    pub fraction: String,
}

/// "1.5", "-0.25", ".5", "12." and, when `allow_exponent`, "1e3" or "12.5E-3", written out without an exponent.
/// `None` for anything else, or an exponent beyond ±4096 (checked as text before anything is allocated).
pub fn parse(value: &str, allow_exponent: bool) -> Option<Parsed> {
    let parts = DECIMAL.captures(value)?;
    if !allow_exponent && parts.get(3).is_some() {
        return None;
    }
    let exponent_token = parts.get(3).map_or("0", |m| m.as_str());
    let magnitude = exponent_token.trim_start_matches(['+', '-']).trim_start_matches('0');
    if magnitude.len() > MAX_EXPONENT.len() || (magnitude.len() == MAX_EXPONENT.len() && magnitude > MAX_EXPONENT) {
        return None;
    }
    let mut exponent: i64 = if magnitude.is_empty() { 0 } else { magnitude.parse().ok()? };
    if exponent_token.starts_with('-') {
        exponent = -exponent;
    }

    let coefficient = &parts[2];
    let (whole, after_point) = coefficient.split_once('.').unwrap_or((coefficient, ""));
    let digits = format!("{whole}{after_point}");
    let point = whole.len() as i64 + exponent;
    let (integer, fraction) = if point <= 0 {
        ("0".to_owned(), format!("{}{digits}", "0".repeat((-point) as usize)))
    } else if point >= digits.len() as i64 {
        (
            format!("{digits}{}", "0".repeat((point - digits.len() as i64) as usize)),
            String::new(),
        )
    } else {
        (digits[..point as usize].to_owned(), digits[point as usize..].to_owned())
    };
    let integer = match integer.trim_start_matches('0') {
        "" => "0".to_owned(),
        trimmed => trimmed.to_owned(),
    };
    let negative = &parts[1] == "-" && (integer != "0" || !fraction.trim_matches('0').is_empty());
    Some(Parsed {
        negative,
        integer,
        fraction,
    })
}

/// Money as Excel shows it, made plain: "1,234.50" → "1234.50", "KES 500" → "500", "(250.00)" → "-250.00".
pub fn plain_money(value: &str) -> String {
    let mut text = value.to_owned(); // not trimmed: stray spaces stay an error, as for every other decimal
    let mut negative = false;
    // The currency first, then the brackets: "KES (300)" as well as "(KES 300)". (PHP: a lookahead for "(".)
    if let Some(prefix) = CURRENCY.find(&text)
        && text[prefix.end()..].starts_with('(')
    {
        text = text[prefix.end()..].to_owned();
    }
    if let Some(inside) = BRACKETS.captures(&text) {
        negative = true;
        text = php_trim(&inside[1]).to_owned();
    }
    text = CURRENCY.replace(&text, "").into_owned();
    if GROUPED.is_match(&text) {
        text = text.replace(',', "");
    }
    if negative && !text.starts_with('-') {
        format!("-{text}")
    } else {
        text
    }
}

/// PHP's `trim()` with its default characters: spaces, tabs, line breaks, NUL and vertical tab.
pub fn php_trim(text: &str) -> &str {
    text.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
}

/// PHP's `rtrim()` with its default characters.
pub fn php_trim_end(text: &str) -> &str {
    text.trim_end_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn written(value: &str, exponent: bool) -> Option<String> {
        parse(value, exponent).map(|p| format!("{}{}.{}", if p.negative { "-" } else { "" }, p.integer, p.fraction))
    }

    #[test]
    fn writes_out_exponents_exactly() {
        assert_eq!(written("1e3", true).as_deref(), Some("1000."));
        assert_eq!(written("12.5E-3", true).as_deref(), Some("0.0125"));
        assert_eq!(written("-0.00", false).as_deref(), Some("0.00")); // minus zero is not negative
        assert_eq!(written("1e3", false), None);
        assert_eq!(written("1e4097", true), None);
        assert!(written("1e4096", true).is_some());
        assert_eq!(written("00042", false).as_deref(), Some("42."));
    }

    #[test]
    fn makes_money_plain() {
        assert_eq!(plain_money("1,234.50"), "1234.50");
        assert_eq!(plain_money("KES 500"), "500");
        assert_eq!(plain_money("(250.00)"), "-250.00");
        assert_eq!(plain_money("KES (300)"), "-300");
        assert_eq!(plain_money("(KES 300)"), "-300");
        assert_eq!(plain_money("(-5)"), "-5");
        assert_eq!(plain_money("KESX"), "X");
    }
}
