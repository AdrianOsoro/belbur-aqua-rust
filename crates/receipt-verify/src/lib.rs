//! The signed code on a Belbur Aqua payment receipt, and how to check it.
//!
//! The app (belbur-aqua, `App\Receipts\ReceiptSignature`) prints a QR code on each receipt. It holds a link to the
//! app's public verify page with the receipt's facts and an Ed25519 signature after the `#`, so checking it sends
//! nothing to the server:
//!
//! ```text
//! https://<app>/verify#1~kOHYO0bC~R-01838~3728.75~2026-10-10~13672~MPESA~<signature>
//!                      │ │        │       │       │          │     │     └ 64 bytes, base64url, no padding
//!                      │ │        │       │       │          │     └ payment method code
//!                      │ │        │       │       │          └ customer number
//!                      │ │        │       │       └ date paid (business date, Nairobi)
//!                      │ │        │       └ amount, exact, two decimals
//!                      │ │        └ receipt (payment) number
//!                      │ └ key id: the first 8 characters of the signing key's public key (base64url)
//!                      └ payload version
//! ```
//!
//! What is signed is exactly the text before the last `~` (the *payload*), prefixed by [`DOMAIN`]: the signature
//! covers the very characters the page shows, so there is nothing to canonicalise on this side, and a payload
//! that is not in the strict form below is refused rather than read loosely. No names or phone numbers: the code
//! may be photographed.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::{Signature, VerifyingKey};
use serde::Serialize;

#[cfg(target_arch = "wasm32")]
pub mod wasm;

/// The only payload version this crate reads. A new field or rule is a new version, so an old page never shows a
/// receipt it only half understands.
pub const PAYLOAD_VERSION: &str = "1";

/// Put before the payload when signing, so the receipt key's signature can never be taken for one over
/// anything else the same key might one day sign.
pub const DOMAIN: &str = "belbur-receipt:";

/// The key id is this many characters of the public key (base64url): enough to tell our own keys apart, short
/// enough to read out over the phone and compare with the one on the verify page and System health.
pub const KEY_ID_LENGTH: usize = 8;

/// Longest receipt or customer number accepted: room for any numbering the office might adopt, while keeping
/// the QR code small.
const MAX_NUMBER_LENGTH: usize = 40;

/// A receipt's facts, as signed. Strings exactly as in the code; the `*_display` fields are for people.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Facts {
    pub receipt: String,
    pub amount: String,
    pub paid_on: String,
    pub customer: String,
    pub method: String,
    pub key_id: String,
    /// "KES 1,500.00"
    pub amount_display: String,
    /// "3 Dec 2026"
    pub paid_on_display: String,
    /// "M-Pesa"
    pub method_display: String,
}

#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Signed by a known key, and not changed since.
    Genuine,
    /// Readable, signed with a known key's id, but the signature does not match the details.
    Altered,
    /// Readable, but signed with a key the checker was not given.
    UnknownKey,
    /// Not a receipt code in the form above (or a version this crate does not read).
    Unreadable,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Outcome {
    pub status: Status,
    pub genuine: bool,
    /// What the code claims; `None` when it could not be read.
    pub facts: Option<Facts>,
    /// One sentence for the person checking.
    pub message: String,
}

/// A key or request that cannot be used (a usage error, not a finding).
#[derive(Debug, PartialEq)]
pub struct Invalid(pub String);

/// The public keys a checker accepts, each with its key id.
pub struct Keys(Vec<(String, VerifyingKey)>);

impl Keys {
    /// From public keys in base64url (43 characters; `=` padding tolerated).
    pub fn parse<S: AsRef<str>>(keys: &[S]) -> Result<Keys, Invalid> {
        let mut parsed = Vec::new();
        for key in keys {
            let text = key.as_ref().trim().trim_end_matches('=');
            let bytes = URL_SAFE_NO_PAD
                .decode(text)
                .map_err(|_| Invalid(format!("public key {text:?} is not base64url")))?;
            let bytes: [u8; 32] = bytes
                .try_into()
                .map_err(|_| Invalid(format!("public key {text:?} is not 32 bytes")))?;
            let key = VerifyingKey::from_bytes(&bytes).map_err(|_| Invalid(format!("public key {text:?} is not an Ed25519 key")))?;
            parsed.push((text[..KEY_ID_LENGTH].to_string(), key));
        }
        if parsed.is_empty() {
            return Err(Invalid("no public key given".into()));
        }
        Ok(Keys(parsed))
    }

    pub fn ids(&self) -> Vec<&str> {
        self.0.iter().map(|(id, _)| id.as_str()).collect()
    }
}

/// The bytes signed for a payload.
pub fn signed_message(payload: &str) -> Vec<u8> {
    [DOMAIN.as_bytes(), payload.as_bytes()].concat()
}

/// Checks a receipt code: the whole link from the QR code, just the part after `#`, or that part as a scanner
/// app or a browser may have percent-encoded it.
pub fn verify(code: &str, keys: &Keys) -> Outcome {
    let (payload, signature, facts) = match read(code) {
        Ok(read) => read,
        Err(problem) => {
            return Outcome {
                status: Status::Unreadable,
                genuine: false,
                facts: None,
                message: format!("This is not a Belbur Aqua receipt code that can be checked: {problem}."),
            };
        }
    };
    let claims = claims(&facts);
    let Some((_, key)) = keys.0.iter().find(|(id, _)| *id == facts.key_id) else {
        return Outcome {
            status: Status::UnknownKey,
            genuine: false,
            message: format!(
                "Cannot confirm: this code says {claims}, but it was signed with key {}, which is not one of \
                 Belbur Aqua's receipt keys listed here. Treat it as not genuine until the office confirms it.",
                facts.key_id
            ),
            facts: Some(facts),
        };
    };
    // verify_strict: also refuses the "weak" keys and non-canonical signatures plain verify lets through, as
    // libsodium (which signs these) does.
    if key.verify_strict(&signed_message(&payload), &signature).is_ok() {
        Outcome {
            status: Status::Genuine,
            genuine: true,
            message: format!("Genuine receipt: {claims}."),
            facts: Some(facts),
        }
    } else {
        Outcome {
            status: Status::Altered,
            genuine: false,
            message: format!(
                "NOT genuine: this code says {claims}, but Belbur Aqua's signature does not match those details. \
                 They have been changed, or the code was not made by Belbur Aqua."
            ),
            facts: Some(facts),
        }
    }
}

/// "KES 1,500.00 paid 3 Dec 2026 (M-Pesa), receipt R-01838 for customer 10234"
fn claims(f: &Facts) -> String {
    format!(
        "{} paid {} ({}), receipt {} for customer {}",
        f.amount_display, f.paid_on_display, f.method_display, f.receipt, f.customer
    )
}

/// The payload, the signature and the facts, or why the code cannot be read.
fn read(code: &str) -> Result<(String, Signature, Facts), String> {
    let code = code.trim();
    let fragment = code.split_once('#').map_or(code, |(_, after)| after);
    let fragment = percent_decode(fragment).ok_or("it has a broken %-escape")?;
    if fragment.is_empty() {
        return Err("there is nothing after the # in the link".into());
    }
    let (payload, signature) = fragment.rsplit_once('~').ok_or("it has no signature")?;
    let fields: Vec<&str> = payload.split('~').collect();
    if fields[0] != PAYLOAD_VERSION {
        return Err(format!(
            "it is version {:?}, and this checker reads version {PAYLOAD_VERSION} (a newer page may read it)",
            fields[0]
        ));
    }
    let [_, key_id, receipt, amount, paid_on, customer, method] = fields[..] else {
        return Err(format!("it has {} parts where 8 were expected", fields.len() + 1));
    };
    if key_id.len() != KEY_ID_LENGTH || !key_id.bytes().all(is_base64url) {
        return Err("its key id is not in the expected form".into());
    }
    for (what, number) in [("receipt", receipt), ("customer", customer)] {
        if number.is_empty() || number.len() > MAX_NUMBER_LENGTH || !number.bytes().all(is_number_char) {
            return Err(format!("its {what} number is not in the expected form"));
        }
    }
    let amount_display = amount_display(amount).ok_or("its amount is not in the expected form")?;
    let paid_on_display = date_display(paid_on).ok_or("its date is not a real date in the expected form")?;
    if method.is_empty() || method.len() > 12 || !method.bytes().all(|b| b.is_ascii_uppercase()) {
        return Err("its payment method is not in the expected form".into());
    }
    let signature: [u8; 64] = URL_SAFE_NO_PAD
        .decode(signature)
        .ok()
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or("its signature is not in the expected form")?;
    let facts = Facts {
        receipt: receipt.into(),
        amount: amount.into(),
        paid_on: paid_on.into(),
        customer: customer.into(),
        method: method.into(),
        key_id: key_id.into(),
        amount_display,
        paid_on_display,
        method_display: method_label(method),
    };
    Ok((payload.to_string(), Signature::from_bytes(&signature), facts))
}

fn is_base64url(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

/// Receipt and customer numbers: letters, digits and . _ / - (never the `~` separator, never a space).
fn is_number_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'/' | b'-')
}

/// "1500.00" → "KES 1,500.00". Exact text, never a float: digits, a point, two decimals, no leading zeros.
fn amount_display(amount: &str) -> Option<String> {
    let (whole, cents) = amount.split_once('.')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(whole) || whole.len() > 12 || (whole.len() > 1 && whole.starts_with('0')) || cents.len() != 2 || !digits(cents) {
        return None;
    }
    let mut grouped = String::new();
    for (i, digit) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    Some(format!("KES {grouped}.{cents}"))
}

/// "2026-12-03" → "3 Dec 2026", for a real calendar date only.
fn date_display(date: &str) -> Option<String> {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let bytes = date.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let number = |s: &str| s.bytes().all(|b| b.is_ascii_digit()).then(|| s.parse::<u32>().ok()).flatten();
    let (year, month, day) = (number(&date[0..4])?, number(&date[5..7])?, number(&date[8..10])?);
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    if year < 2000 || day == 0 || day > days {
        return None;
    }
    Some(format!("{day} {} {year}", MONTHS[month as usize - 1]))
}

/// As the app writes them (`Payment::METHOD_LABELS`); a code it adds later is shown as it is.
fn method_label(method: &str) -> String {
    match method {
        "MPESA" => "M-Pesa".into(),
        "CASH" => "cash".into(),
        "BANK" => "bank".into(),
        "OTHER" => "other".into(),
        other => other.into(),
    }
}

/// `%7E` → `~`: some scanner apps encode characters in the part after `#`. `None` for a broken escape or one that
/// does not make UTF-8.
fn percent_decode(text: &str) -> Option<String> {
    if !text.contains('%') {
        return Some(text.to_string());
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = bytes.get(i + 1..i + 3)?;
            if !hex.iter().all(u8::is_ascii_hexdigit) {
                return None;
            }
            out.push(u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amounts_are_grouped_exactly_and_odd_forms_refused() {
        assert_eq!(amount_display("1500.00").as_deref(), Some("KES 1,500.00"));
        assert_eq!(amount_display("0.50").as_deref(), Some("KES 0.50"));
        assert_eq!(amount_display("123456789.05").as_deref(), Some("KES 123,456,789.05"));
        for bad in [
            "1500", "1500.0", "01500.00", "-5.00", "1,500.00", "1500.000", ".50", "1e3.00", "+1.00",
        ] {
            assert_eq!(amount_display(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_real_dates_are_read() {
        assert_eq!(date_display("2026-12-03").as_deref(), Some("3 Dec 2026"));
        assert_eq!(date_display("2028-02-29").as_deref(), Some("29 Feb 2028"));
        for bad in [
            "2026-02-29",
            "2026-13-01",
            "2026-12-32",
            "2026-12-3",
            "26-12-03",
            "2026/12/03",
            "+026-12-03",
        ] {
            assert_eq!(date_display(bad), None, "{bad}");
        }
    }

    #[test]
    fn percent_escapes_are_undone_and_broken_ones_refused() {
        assert_eq!(percent_decode("1%7EA").as_deref(), Some("1~A"));
        assert_eq!(percent_decode("1%7"), None);
        assert_eq!(percent_decode("1%ZZ"), None);
        assert_eq!(percent_decode("1%+7"), None);
    }
}
