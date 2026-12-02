//! A Rust port of `App\Imports\Customers\CustomerImportNormalizer`: validates and normalises one source row of a
//! customer import; the PHP `CustomerImporter` decides what to create from it.
//!
//! The PHP class is the reference, and its comments are kept on the matching rules here.
//! `tests/php_parity.rs` checks this against PHP's answers for thousands of rows.
//!
//! PCRE details that matter and are reproduced: patterns without the `u` flag are ASCII-only (their `\s`,
//! `\d` and case-insensitivity included); with `u`, PHP also turns on UCP, so `\s` is "a Unicode separator, or
//! tab, line feed, vertical tab, form feed, carriage return"; and `trim()` with a character list works on
//! bytes, not characters.

pub mod decimal;

use regex::Regex;
use serde_json::{Map, Value, json};
use std::sync::LazyLock;

pub const HEADERS: [&str; 16] = [
    "CustomerID",
    "Name",
    "MeterNo",
    "Phone",
    "Zone",
    "Address",
    "ConnectionDate",
    "OpeningReading",
    "OpeningReadingDate",
    "OpeningArrears",
    "Status",
    "DisconnectedDate",
    "DisconnectedReason",
    "ReconnectedDate",
    "DisconnectedBy",
    "DisconnectedNote",
];

const DATE_FIELDS: [&str; 4] = ["ConnectionDate", "OpeningReadingDate", "DisconnectedDate", "ReconnectedDate"];
const IDENTIFIERS: [&str; 3] = ["CustomerID", "MeterNo", "Phone"];
const TYPES: [&str; 5] = ["text", "number", "date", "formula", "error"];
const MAX_LENGTH: usize = 4096;

// PCRE's `\s` with UCP, and Unicode separators: the class PHP's trimText() strips.
const SPACE: &str = r"[\t\n\x0B\x0C\r\p{Z}]";
static TRIM: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"\A{SPACE}+|{SPACE}+\z")).unwrap());
static CONTROL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{Cc}\p{Cf}]").unwrap());
static DECIMAL_ZERO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A[0-9]+\.0+\z").unwrap());
static THOUSANDS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A[0-9]{1,3}(?:,[0-9]{3})+\z").unwrap());
static SCIENTIFIC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A[+-]?(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)[eE][+-]?[0-9]+\z").unwrap());
static ISO_DATE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A([0-9]{4})-([0-9]{2})-([0-9]{2})\z").unwrap());
// With `u` in PHP: Unicode case-insensitivity (K also matches the Kelvin sign) and UCP `\s`.
static BRACKETED: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"(?i)\A(?:(?:KES|KSHS?|SH)\.?{SPACE}*)?\(.*\)\z")).unwrap());

/// One problem with one field. Errors keep the field out of the import; warnings are only said.
#[derive(Debug, PartialEq, Clone)]
pub struct Issue {
    pub code: &'static str,
    pub field: &'static str,
    pub message: String,
    pub severity: &'static str,
}

#[derive(Debug, PartialEq)]
pub struct Normalized {
    /// One value per field of [`HEADERS`], in that order.
    pub values: Vec<Option<String>>,
    pub issues: Vec<Issue>,
}

impl Normalized {
    /// The shape PHP returns: {"normalized": {field: value|null}, "issues": [{code, field, message, severity}]}.
    pub fn to_json(&self) -> Value {
        let normalized: Map<String, Value> = HEADERS
            .iter()
            .zip(&self.values)
            .map(|(field, value)| ((*field).to_owned(), json!(value)))
            .collect();
        let issues: Vec<Value> = self
            .issues
            .iter()
            .map(|i| json!({"code": i.code, "field": i.field, "message": i.message, "severity": i.severity}))
            .collect();
        json!({"normalized": normalized, "issues": issues})
    }
}

/// `CustomerImportNormalizer::normalize()`. `values` and `types` are the row's cells by header, as PHP receives
/// them; `today` is the business date, YYYY-MM-DD.
///
/// Numeric cells must supply their raw numeric token, not a binary floating-point value. Missing type metadata
/// defaults to text; missing/empty optional cells become null. Text identifiers are never trimmed, including
/// when whitespace makes them invalid.
pub fn normalize(values: &Map<String, Value>, types: &Map<String, Value>, today: &str) -> Normalized {
    let mut issues = Vec::new();
    let mut normalized = Vec::with_capacity(HEADERS.len());
    for field in HEADERS {
        let value = values.get(field).unwrap_or(&Value::Null);
        let text_type = Value::String("text".into());
        let cell_type = match types.get(field) {
            None | Some(Value::Null) => &text_type,
            Some(t) => t,
        };
        normalized.push(normalize_cell(field, value, cell_type, today, &mut issues));
    }
    for (index, field) in [(0, "CustomerID"), (1, "Name")] {
        if normalized[index].is_none() {
            issues.push(issue("REQUIRED", field, "This source field is required."));
        }
    }
    validate_chronology(&normalized, &mut issues);
    Normalized {
        values: normalized,
        issues,
    }
}

fn normalize_cell(field: &'static str, value: &Value, cell_type: &Value, today: &str, issues: &mut Vec<Issue>) -> Option<String> {
    let Some(cell_type) = cell_type.as_str().filter(|t| TYPES.contains(t)) else {
        issues.push(issue("INVALID_CELL_TYPE", field, "The source cell type is not supported."));
        return None;
    };
    if cell_type == "formula" || cell_type == "error" {
        issues.push(if cell_type == "formula" {
            issue(
                "FORMULA_NOT_ALLOWED",
                field,
                "Formula cells cannot be used, including cached results.",
            )
        } else {
            issue("SOURCE_CELL_ERROR", field, "The source cell contains an error.")
        });
        return None;
    }
    let value = match value {
        Value::Null => return None,
        Value::String(text) if text.is_empty() => return None,
        Value::String(text) => text.clone(),
        // A whole number in a number cell (PHP's is_int: within 64 bits; larger JSON numbers are floats there).
        Value::Number(number) if cell_type == "number" && number.is_i64() => number.to_string(),
        _ => {
            issues.push(issue(
                "INVALID_CELL_VALUE",
                field,
                "An exact source string is required; floating-point and other non-string values are not accepted.",
            ));
            return None;
        }
    };
    // (PHP's INVALID_TEXT_ENCODING cannot happen here: a Rust string is always valid UTF-8.)
    if value.chars().count() > MAX_LENGTH {
        issues.push(issue(
            "TEXT_TOO_LONG",
            field,
            "The source cell exceeds the 4096-character safety limit.",
        ));
        return None;
    }

    let mut control_check = if field == "Address" || field == "DisconnectedNote" {
        value.replace(['\r', '\n', '\t'], "")
    } else {
        value.clone()
    };
    // Emoji joiners and variation selectors are part of names people really have (a family emoji, ❤️):
    // they are formatting characters, but harmless in free text.
    if !IDENTIFIERS.contains(&field) {
        control_check = control_check.replace(['\u{200D}', '\u{200C}', '\u{FE0F}'], "");
    }
    if CONTROL.is_match(&control_check) {
        issues.push(issue(
            "CONTROL_CHARACTER",
            field,
            "The source cell contains a prohibited control or formatting character.",
        ));
        return None;
    }

    if IDENTIFIERS.contains(&field) {
        return normalize_identifier(field, value, cell_type, issues);
    }
    if DATE_FIELDS.contains(&field) {
        return normalize_date(field, value, cell_type, today, issues);
    }
    if field == "OpeningReading" || field == "OpeningArrears" {
        return normalize_decimal(field, &value, cell_type, issues);
    }
    if cell_type == "date" {
        issues.push(issue(
            "INVALID_CELL_TYPE",
            field,
            "A date-typed source cell cannot be used as a free-text field.",
        ));
        return None;
    }

    let mut text = trim_text(&value).to_owned();
    if text != value {
        issues.push(warning(
            "TEXT_TRIMMED",
            field,
            "Surrounding whitespace was removed from this text field.",
        ));
    }
    if text.is_empty() {
        return None;
    }
    // The disconnection reason is stored in a 255-character column: shorten it rather than fail the row.
    if field == "DisconnectedReason" && text.chars().count() > 255 {
        issues.push(warning(
            "TEXT_SHORTENED",
            field,
            "The disconnection reason was shortened to 255 characters.",
        ));
        text = decimal::php_trim_end(&text.chars().take(255).collect::<String>()).to_owned();
    }
    let limit = match field {
        "Name" => 150,
        "Zone" => 100,
        _ => MAX_LENGTH,
    };
    if text.chars().count() > limit {
        issues.push(issue(
            "TEXT_TOO_LONG",
            field,
            &format!("The text field exceeds its {limit}-character limit."),
        ));
        return None;
    }
    if field == "Status" {
        let status = text.to_ascii_uppercase();
        if !["ACTIVE", "DISCONNECTED", "PENDING", "CLOSED"].contains(&status.as_str()) {
            issues.push(issue(
                "INVALID_STATUS",
                field,
                "Source status must be ACTIVE, DISCONNECTED, PENDING, or CLOSED.",
            ));
            return None;
        }
        if status != text {
            issues.push(warning(
                "STATUS_NORMALIZED",
                field,
                "Source status was converted to uppercase; it does not set customer status.",
            ));
        }
        return Some(status);
    }
    Some(text)
}

fn normalize_identifier(field: &'static str, mut value: String, cell_type: &str, issues: &mut Vec<Issue>) -> Option<String> {
    if cell_type == "number" {
        if field == "Phone" {
            issues.push(issue(
                "NUMERIC_PHONE",
                field,
                "A numeric phone cannot be verified because original leading zeroes cannot be recovered.",
            ));
            return None;
        }
        let parsed = decimal::parse(&value, true);
        let Some(parsed) = parsed.filter(|p| !p.negative && p.fraction.trim_matches('0').is_empty()) else {
            issues.push(issue(
                "INVALID_NUMERIC_IDENTIFIER",
                field,
                "Numeric identifiers must be exact nonnegative integers within the bounded exponent range.",
            ));
            return None;
        };
        if parsed.integer.len() > 15 {
            issues.push(issue(
                "NUMERIC_IDENTIFIER_PRECISION",
                field,
                "Numeric identifiers exceeding 15 digits cannot be trusted for spreadsheet precision.",
            ));
            return None;
        }
        issues.push(warning(
            "NUMERIC_IDENTIFIER_CONVERTED",
            field,
            "Numeric storage was converted using the exact source token; verify the original identifier and any leading zeroes.",
        ));
        return Some(parsed.integer);
    }
    if cell_type != "text" {
        issues.push(issue(
            "INVALID_CELL_TYPE",
            field,
            "Identifiers and phone numbers require text source storage, except supported numeric identifiers.",
        ));
        return None;
    }
    if trim_text(&value) != value {
        issues.push(issue(
            "IDENTIFIER_WHITESPACE",
            field,
            "Surrounding whitespace must be resolved in the source; this exact-text value was not trimmed.",
        ));
    }
    let limit = if field == "Phone" { 30 } else { 50 };
    if value.chars().count() > limit {
        issues.push(issue(
            "TEXT_TOO_LONG",
            field,
            &format!("The exact-text field exceeds its {limit}-character limit."),
        ));
    }

    // Excel re-saves turn identifiers into "1781431429743.0" or "1,781,432,392,467": the same ID, which
    // used to be imported as a new customer (or a second meter). Read them as the plain number, with a note.
    if field != "Phone" && DECIMAL_ZERO.is_match(&value) {
        let whole = value[..value.find('.').expect("the pattern has a point")].to_owned();
        issues.push(warning(
            "IDENTIFIER_DECIMAL_DROPPED",
            field,
            &format!("Read \"{value}\" as {whole} (Excel had added \".0\")."),
        ));
        value = whole;
    } else if field != "Phone" && THOUSANDS.is_match(&value) {
        let plain = value.replace(',', "");
        issues.push(warning(
            "IDENTIFIER_COMMAS_DROPPED",
            field,
            &format!("Read \"{value}\" as {plain} (Excel had added thousands commas)."),
        ));
        value = plain;
    }

    if field == "Phone" {
        // Only a number texts cannot reach is worth a note: "0725 597 104" and "+254 725 597 104" are fine.
        let ten_digits = value.len() == 10 && value.bytes().all(|b| b.is_ascii_digit());
        if !ten_digits && kenyan_phone(&value).is_none() {
            issues.push(warning(
                "PHONE_FORMAT",
                field,
                "This phone is not a Kenyan mobile number texts can reach; it was kept as written.",
            ));
        }
    } else if SCIENTIFIC.is_match(&value) {
        issues.push(issue(
            "SCIENTIFIC_TEXT_IDENTIFIER",
            field,
            "Scientific notation in a text identifier cannot be safely interpreted.",
        ));
    }
    Some(value)
}

fn normalize_date(field: &'static str, value: String, cell_type: &str, today: &str, issues: &mut Vec<Issue>) -> Option<String> {
    let valid = (cell_type == "text" || cell_type == "date")
        && ISO_DATE.captures(&value).is_some_and(|p| {
            let (year, month, day) = (p[1].parse().unwrap_or(0), p[2].parse().unwrap_or(0), p[3].parse().unwrap_or(0));
            checkdate(month, day, year)
        });
    if !valid {
        issues.push(issue(
            "INVALID_DATE",
            field,
            "A valid, unambiguous ISO calendar date (YYYY-MM-DD) is required.",
        ));
        return None;
    }
    if value.as_str() > today {
        issues.push(issue("FUTURE_DATE", field, "Dates cannot be after today."));
        return None;
    }
    // A mistyped year (2002 for 2022, 1924 for 2024) is still a valid date: say so rather than import it silently.
    if value.as_str() < "2000-01-01" {
        issues.push(warning(
            "OLD_DATE",
            field,
            &format!("The date {value} is before 2000: check the year."),
        ));
    }
    Some(value)
}

fn normalize_decimal(field: &'static str, value: &str, cell_type: &str, issues: &mut Vec<Issue>) -> Option<String> {
    let reading = field == "OpeningReading";
    let invalid = |issues: &mut Vec<Issue>| {
        issues.push(issue(
            "INVALID_DECIMAL",
            field,
            "Not a number the import can read (write it like 1250.50, without letters or symbols).",
        ));
        None
    };
    // Spaces around a typed number ("318.13 ") are not part of it. (PHP's trim($value, " \t\u{00A0}") strips
    // those bytes one by one, so it can cut a character in half; what is left then cannot be a number.)
    let value = if cell_type == "text" {
        match std::str::from_utf8(trim_bytes(value.as_bytes(), b" \t\xC2\xA0")) {
            Ok(trimmed) => trimmed.to_owned(),
            Err(_) => return invalid(issues),
        }
    } else {
        value.to_owned()
    };
    let mut value = value;
    // Arrears as Excel shows money: "1,234.50", "KES 500", "(250.00)" for a negative. Only for text cells,
    // and only when what is left is still an exact decimal (parsed below as usual).
    if !reading && cell_type == "text" {
        // (Said on the review: a sheet misread this way became a refundable credit with nothing to show for it.)
        if BRACKETED.is_match(&value) {
            issues.push(warning(
                "BRACKETED_CREDIT",
                field,
                "Brackets are read as minus: the go-live checklist will show these arrears as a credit. Check the sheet meant a credit.",
            ));
        }
        value = decimal::plain_money(&value);
    }
    let parsed = if cell_type == "text" || cell_type == "number" {
        decimal::parse(&value, cell_type == "number")
    } else {
        None
    };
    let Some(parsed) = parsed else {
        return invalid(issues);
    };
    if reading && parsed.negative {
        issues.push(issue(
            "NEGATIVE_OPENING_READING",
            field,
            "The source opening reading must be nonnegative.",
        ));
        return None;
    }
    let scale = if reading { 4 } else { 2 };
    // XML numbers have no declared scale; discard only redundant zeroes, never round.
    let fraction = if cell_type == "number" {
        parsed.fraction.trim_end_matches('0')
    } else {
        parsed.fraction.as_str()
    };
    if fraction.len() > scale {
        issues.push(issue(
            "DECIMAL_PRECISION",
            field,
            &format!("The source decimal exceeds {scale} fractional places; it was not rounded."),
        ));
        return None;
    }
    if parsed.integer.len() > if reading { 8 } else { 10 } {
        issues.push(issue(
            "DECIMAL_RANGE",
            field,
            if reading {
                "The source opening reading exceeds 99999999.9999."
            } else {
                "The source opening arrears magnitude exceeds 9999999999.99."
            },
        ));
        return None;
    }
    Some(format!(
        "{}{}.{fraction:0<scale$}",
        if parsed.negative { "-" } else { "" },
        parsed.integer
    ))
}

fn validate_chronology(normalized: &[Option<String>], issues: &mut Vec<Issue>) {
    let at = |field: &str| normalized[HEADERS.iter().position(|h| *h == field).expect("a header")].as_deref();
    let (connection, disconnect, reconnect) = (at("ConnectionDate"), at("DisconnectedDate"), at("ReconnectedDate"));
    for (field, date) in [("DisconnectedDate", disconnect), ("ReconnectedDate", reconnect)] {
        if let (Some(connection), Some(date)) = (connection, date)
            && date < connection
        {
            issues.push(issue(
                "DATE_CHRONOLOGY",
                field,
                "The historical service date cannot precede the source connection date.",
            ));
        }
    }
    if let (Some(disconnect), Some(reconnect)) = (disconnect, reconnect)
        && reconnect < disconnect
    {
        issues.push(issue(
            "DATE_CHRONOLOGY",
            "ReconnectedDate",
            "The historical reconnection date cannot precede the source disconnection date.",
        ));
    }
}

/// `App\Sms\PhoneNumber::kenyan()`: a Kenyan mobile as +2547… or +2541…, however it was typed; `None` otherwise.
pub fn kenyan_phone(phone: &str) -> Option<String> {
    let digits: String = phone.chars().filter(char::is_ascii_digit).collect();
    let local = match digits.len() {
        12 if digits.starts_with("254") => &digits[3..],
        10 if digits.starts_with('0') => &digits[1..],
        9 => &digits[..],
        _ => return None,
    };
    (matches!(local.as_bytes()[0], b'1' | b'7')).then(|| format!("+254{local}"))
}

/// PHP's `checkdate()`: a real day of the Gregorian calendar, years 1 to 32767.
fn checkdate(month: u32, day: u32, year: u32) -> bool {
    let leap = (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=32767).contains(&year) && (1..=days).contains(&day)
}

fn trim_text(value: &str) -> &str {
    let start = TRIM.find(value).filter(|m| m.start() == 0).map_or(0, |m| m.end());
    let rest = &value[start..];
    match TRIM.find_iter(rest).last().filter(|m| m.end() == rest.len()) {
        Some(m) => &rest[..m.start()],
        None => rest,
    }
}

fn trim_bytes<'a>(bytes: &'a [u8], strip: &[u8]) -> &'a [u8] {
    let start = bytes.iter().position(|b| !strip.contains(b)).unwrap_or(bytes.len());
    let end = bytes.iter().rposition(|b| !strip.contains(b)).map_or(start, |i| i + 1);
    &bytes[start..end.max(start)]
}

fn issue(code: &'static str, field: &'static str, message: &str) -> Issue {
    Issue {
        code,
        field,
        message: message.to_owned(),
        severity: "error",
    }
}

fn warning(code: &'static str, field: &'static str, message: &str) -> Issue {
    Issue {
        code,
        field,
        message: message.to_owned(),
        severity: "warning",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(values: Value, types: Value) -> Normalized {
        normalize(values.as_object().unwrap(), types.as_object().unwrap(), "2030-06-15")
    }

    fn codes(result: &Normalized) -> Vec<&str> {
        result.issues.iter().map(|i| i.code).collect()
    }

    #[test]
    fn customer_id_and_name_are_required() {
        let result = row(json!({}), json!({}));
        assert_eq!(codes(&result), ["REQUIRED", "REQUIRED"]);
        assert!(result.values.iter().all(Option::is_none));
    }

    #[test]
    fn excel_resaved_identifiers_are_read_as_the_plain_number() {
        let result = row(
            json!({"CustomerID": "1781431429743.0", "Name": "A", "MeterNo": "1,781,432,392,467"}),
            json!({}),
        );
        assert_eq!(result.values[0].as_deref(), Some("1781431429743"));
        assert_eq!(result.values[2].as_deref(), Some("1781432392467"));
        assert_eq!(codes(&result), ["IDENTIFIER_DECIMAL_DROPPED", "IDENTIFIER_COMMAS_DROPPED"]);
    }

    #[test]
    fn arrears_in_brackets_are_a_credit_with_a_warning() {
        let result = row(
            json!({"CustomerID": "C", "Name": "A", "OpeningArrears": "KES (1,250.5)"}),
            json!({}),
        );
        assert_eq!(result.values[9].as_deref(), Some("-1250.50"));
        assert_eq!(codes(&result), ["BRACKETED_CREDIT"]);
    }

    #[test]
    fn trims_unicode_spaces_but_not_identifiers() {
        let result = row(json!({"CustomerID": " C1", "Name": "\u{3000}Alice  "}), json!({}));
        assert_eq!(result.values[0].as_deref(), Some(" C1"));
        assert_eq!(result.values[1].as_deref(), Some("Alice"));
        assert_eq!(codes(&result), ["IDENTIFIER_WHITESPACE", "TEXT_TRIMMED"]);
    }

    #[test]
    fn kenyan_phones() {
        assert_eq!(kenyan_phone("0725 597 104").as_deref(), Some("+254725597104"));
        assert_eq!(kenyan_phone("+254 112 345 678").as_deref(), Some("+254112345678"));
        assert_eq!(kenyan_phone("0812345678"), None);
    }

    #[test]
    fn real_calendar_days_only() {
        assert!(checkdate(2, 29, 2024));
        assert!(!checkdate(2, 29, 2026));
        assert!(!checkdate(1, 1, 0));
    }
}
