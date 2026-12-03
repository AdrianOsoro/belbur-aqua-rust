mod overlap;
pub use overlap::reconcile_pair;

use std::collections::{BTreeSet, HashSet};

use belbur_rules::fixed::{self, MONEY};
use chrono::DateTime;
use chrono_tz::Tz;
use indexmap::IndexMap;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
pub struct Ledger {
    pub format: u32,
    pub from: String,
    pub to: String,
    pub codes: BTreeSet<String>,
    pub payments: Vec<Payment>,
    pub ignored: HashSet<String>,
    #[serde(default)]
    pub ranges: Vec<[String; 2]>,
}

#[derive(Deserialize)]
pub struct Payment {
    pub id: u64,
    pub code: String,
    pub amount: String,
    pub in_period: bool,
}

#[derive(Deserialize)]
struct Receipt {
    #[serde(skip)]
    file: Option<usize>,
    receipt: String,
    amount: String,
    paid_at: String,
    row: usize,
}

#[derive(Deserialize)]
struct Reversal {
    receipt: String,
    row: usize,
    amount: Option<String>,
}

#[derive(Deserialize)]
struct Parsed {
    rows: Vec<Receipt>,
    reversals: Vec<Reversal>,
}

fn cents(amount: &str) -> Result<i128, String> {
    fixed::parse(amount, MONEY).ok_or_else(|| "Invalid decimal amount.".into())
}

fn money(amount: i128) -> String {
    fixed::format(amount, MONEY)
}

pub const EMPTY: &str = "The statement has no money received to check against.";

pub fn reconcile(bytes: &[u8], limit: usize, zone: Tz, ledger: Ledger) -> Result<Value, String> {
    if ledger.format != 1 {
        return Err("Unsupported ledger format.".into());
    }
    let parsed = statement_reader::read(bytes, limit, zone).map_err(|e| e.0)?;
    let parsed: Parsed = serde_json::from_value(parsed).map_err(|_| "Unreadable statement-reader result.")?;
    calculate(parsed, zone, ledger, &mut IndexMap::new(), None)
}

fn calculate(
    parsed: Parsed,
    zone: Tz,
    ledger: Ledger,
    conflicts: &mut IndexMap<String, Vec<u64>>,
    period: Option<(String, String)>,
) -> Result<Value, String> {
    let reversed: HashSet<_> = parsed.reversals.into_iter().map(|row| row.receipt).collect();
    let mut received = IndexMap::new();
    let mut dates = BTreeSet::new();
    let mut statement_total = 0;
    for row in parsed.rows {
        let paid_at = DateTime::parse_from_rfc3339(&row.paid_at)
            .map_err(|_| "Invalid receipt date.")?
            .with_timezone(&zone);
        dates.insert(paid_at.date_naive());
        let amount = cents(&row.amount)?;
        statement_total += amount;
        // A repeated receipt in one file sums; the last line supplies the display details, as in PHP.
        let source = (row.file, row.row);
        let entry = received.entry(row.receipt).or_insert((0, source));
        entry.0 += amount;
        entry.1 = source;
    }
    let (from, to) = match period {
        Some(p) => p,
        None => (dates.first().ok_or(EMPTY)?.to_string(), dates.last().ok_or(EMPTY)?.to_string()),
    };
    let codes = received.keys().chain(&reversed).chain(conflicts.keys()).cloned().collect();
    if ledger.from != from || ledger.to != to || ledger.codes != codes {
        return Err("The supplied ledger covers different days or receipt codes.".into());
    }
    let mut recorded = IndexMap::new();
    let mut recorded_total = 0;
    let mut recorded_count = 0;
    let mut without_code = Vec::new();
    let mut seen = HashSet::new();
    for payment in ledger.payments {
        if !seen.insert(payment.id) {
            return Err("A payment ID was exported twice.".into());
        }
        if payment.code.bytes().any(|c| c.is_ascii_lowercase() || c.is_ascii_whitespace()) {
            return Err(format!("Payment {} code must be uppercase and contain no whitespace.", payment.id));
        }
        if !payment.in_period && !ledger.codes.contains(&payment.code) {
            return Err(format!("Payment {} outside the covered period has no statement code.", payment.id));
        }
        if !payment.code.is_empty()
            && !ledger.codes.contains(&payment.code)
            && !payment
                .code
                .strip_prefix('#')
                .is_some_and(|alias| !alias.is_empty() && alias.bytes().all(|c| c.is_ascii_digit()))
        {
            return Err(format!("Payment {} has an unrecognised ledger reference alias.", payment.id));
        }
        let amount = cents(&payment.amount).map_err(|_| {
            format!(
                "Payment {} amount is not a non-negative decimal with at most two places.",
                payment.id
            )
        })?;
        if payment.in_period {
            recorded_count += 1;
            recorded_total += amount;
        }
        if payment.code.is_empty() {
            without_code.push(payment.id);
        } else {
            let (total, ids) = recorded.entry(payment.code).or_insert_with(|| (0, Vec::new()));
            *total += amount;
            ids.push(payment.id);
        }
    }
    let mut not_on_statement: Vec<u64> = Vec::new();
    let mut amounts_differ = Vec::new();
    let mut reversed_but_recorded = Vec::new();
    for (code, (total, ids)) in &recorded {
        if let Some(payments) = conflicts.get_mut(code) {
            payments.clone_from(ids);
        }
        if reversed.contains(code) {
            reversed_but_recorded.push(json!({"receipt":code,"recorded":money(*total),"payment_ids":ids}));
        } else if conflicts.contains_key(code) {
            continue;
        } else if let Some(&(amount, _)) = received.get(code) {
            if *total != amount {
                amounts_differ.push(json!({"receipt":code,"statement":money(amount),"recorded":money(*total),"payment_ids":ids}));
            }
        } else {
            not_on_statement.extend(ids);
        }
    }
    let not_recorded: Vec<_> = received
        .iter()
        .filter(|(code, _)| !recorded.contains_key(*code) && !ledger.ignored.contains(*code) && !reversed.contains(*code))
        .map(|(code, (amount, (file, row)))| {
            let mut item = json!({"receipt":code,"amount":money(*amount),"row":row});
            if let Some(file) = file {
                item["file"] = json!(file);
            }
            item
        })
        .collect();
    Ok(
        json!({"from":from,"to":to,"statement_total":money(statement_total),"statement_count":received.len(),
        "recorded_total":money(recorded_total),"recorded_count":recorded_count,"not_on_statement":not_on_statement,
        "not_recorded":not_recorded,"amounts_differ":amounts_differ,"reversed_but_recorded":reversed_but_recorded,"without_code":without_code}),
    )
}

pub fn has_findings(report: &Value) -> bool {
    [
        "review_receipts",
        "without_code",
        "amounts_differ",
        "not_on_statement",
        "not_recorded",
        "reversed_but_recorded",
    ]
    .iter()
    .any(|key| report[key].as_array().is_some_and(|rows| !rows.is_empty()))
}
