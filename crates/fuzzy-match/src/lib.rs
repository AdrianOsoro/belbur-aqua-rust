//! Two questions the office asks by hand today, answered with the reasons:
//!
//! - **Whose is this payment?** An M-Pesa payment whose account number matched nobody (the payer mistyped their
//!   customer number) waits for the office. For each one this ranks the customers it most likely belongs to (at most
//!   three): the account typed is one or two keystrokes from a customer's number, the payer's phone is the
//!   customer's phone, the payer's name has the customer's names in it, the amount is what the customer owes or
//!   usually pays. A suggestion is only a suggestion: the office assigns, never this tool.
//! - **Is this the same person twice?** Pairs of customer records that probably are one person (very similar names
//!   and the same phone, or the same phone and the same address, ...), for the data health page.
//!
//! It compares names and phone numbers, which the other tools never see; that is the job. The export carries only
//! what the comparison needs (account numbers, name, phone digits, connection addresses, amounts), and the report
//! names customers and payments by id only: no name, phone number or address is ever written out.
//!
//! Money is exact (cents, `i64`). Scores are floats: they rank, they never pay anything.

use std::collections::{BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use strsim::{jaro_winkler, levenshtein, osa_distance};

pub const FORMAT: u32 = 1;

/// Most customers suggested for one payment.
const MOST_CANDIDATES: usize = 3;

/// How strongly each reason points at a customer (0 to 1). Reasons combine as independent evidence:
/// score = 1 − Π(1 − weight), so two middling reasons together beat either alone and nothing reaches 1.
const WEIGHT_ACCOUNT_EXACT: f64 = 0.9;
const WEIGHT_ACCOUNT_SWAPPED: f64 = 0.6;
const WEIGHT_ACCOUNT_ONE_SLIP: f64 = 0.55;
const WEIGHT_ACCOUNT_TWO_SLIPS: f64 = 0.3;
const WEIGHT_PHONE: f64 = 0.6;
/// M-Pesa statements hide the middle of the number (2547****678): many customers fit, so it only supports.
const WEIGHT_PHONE_MASKED: f64 = 0.1;
const WEIGHT_NAME_ALL: f64 = 0.4;
const WEIGHT_NAME_SOME: f64 = 0.25;
const WEIGHT_NAME_RARE: f64 = 0.15;
const WEIGHT_AMOUNT_OWED: f64 = 0.25;
const WEIGHT_AMOUNT_USUAL: f64 = 0.2;
const WEIGHT_AMOUNT_ONCE: f64 = 0.1;

/// The confidence words, from the score. Below `POSSIBLE` a customer is not suggested at all.
const VERY_LIKELY: f64 = 0.75;
const LIKELY: f64 = 0.5;
const POSSIBLE: f64 = 0.3;
/// Another customer whose score is this close fits about as well.
const ABOUT_AS_WELL: f64 = 0.05;

/// Two name words are the same word, allowing a spelling slip (Mwagni for Mwangi), from this Jaro-Winkler
/// similarity. Only for words of 4 letters or more: short words must match exactly (Ann is not Ian).
const SAME_WORD: f64 = 0.92;
const SLIP_MIN_LETTERS: usize = 4;
/// One name word in common counts only when at most this many customers have that word: Wanjiru or Otieno is
/// shared by dozens and says nothing.
const RARE_NAME_CUSTOMERS: usize = 2;
/// A phone number or an address shared by more customers than this is a landlord's, a caretaker's or a block of
/// flats: it says nothing about two of them being one person.
const CROWD: usize = 4;
/// Account numbers shorter than this are not compared (a slip in "12" could be anything).
const SHORTEST_NUMBER: usize = 4;
/// Two keystrokes away counts only for numbers at least this long.
const TWO_SLIPS_MIN_LENGTH: usize = 5;

#[derive(Debug, Deserialize)]
pub struct Export {
    pub format: u32,
    /// Active customers only.
    pub customers: Vec<Customer>,
    /// The payments nobody could match.
    #[serde(default)]
    pub payments: Vec<Payment>,
}

#[derive(Debug, Deserialize)]
pub struct Customer {
    pub id: u64,
    /// Every number that reaches this customer when typed as the account: the customer number first, then any
    /// earlier customer number and connection numbers. Upper case, letters and digits only ("CUS0042").
    pub numbers: Vec<String>,
    pub name: String,
    /// The last nine digits of each phone number ("712345678").
    #[serde(default)]
    pub phones: Vec<String>,
    /// The address of each of the customer's connections.
    #[serde(default)]
    pub addresses: Vec<String>,
    /// Amounts of the customer's latest payments, newest first ("1500.00").
    #[serde(default)]
    pub recent_payments: Vec<String>,
    /// What is still unpaid on each open bill.
    #[serde(default)]
    pub open_bills: Vec<String>,
    /// What the customer owes in all, when anything.
    #[serde(default)]
    pub owed: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct Payment {
    pub id: u64,
    /// The account typed, upper case, letters and digits only; none when nothing usable was typed.
    #[serde(default)]
    pub account: Option<String>,
    /// The payer's name as M-Pesa or the bank gave it.
    #[serde(default)]
    pub payer_name: Option<String>,
    /// The payer's phone, last nine digits ("712345678"), or with the hidden middle as one `*` ("7*678").
    #[serde(default)]
    pub payer_phone: Option<String>,
    pub amount: String,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub format: u32,
    pub payments_checked: usize,
    pub customers_compared: usize,
    /// Only payments with at least one likely customer.
    pub suggestions: Vec<Suggestion>,
    pub duplicates: Vec<Duplicate>,
}

#[derive(Debug, Serialize)]
pub struct Suggestion {
    pub transaction_id: u64,
    /// Most likely first, at most three.
    pub candidates: Vec<Candidate>,
}

#[derive(Debug, Serialize)]
pub struct Candidate {
    pub customer_id: u64,
    /// "very likely", "likely" or "possible": what the office sees.
    pub confidence: &'static str,
    /// For ordering only (0 to 1, two decimals).
    pub score: f64,
    /// Sentences for the office, strongest first.
    pub reasons: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct Duplicate {
    /// Lower id first.
    pub customer_ids: [u64; 2],
    pub confidence: &'static str,
    pub reasons: Vec<String>,
}

#[derive(Debug, PartialEq)]
pub struct Invalid(pub String);

/// A customer made ready for comparing once, not again for every payment.
struct Prepared<'a> {
    customer: &'a Customer,
    numbers: Vec<String>,
    words: Vec<String>,
    addresses: Vec<String>,
    recent: Vec<i64>,
    open_bills: Vec<i64>,
    owed: Option<i64>,
}

pub fn check(export: &Export) -> Result<Report, Invalid> {
    if export.format != FORMAT {
        return Err(Invalid(format!("this reads export format {FORMAT}, not {}", export.format)));
    }
    let customers = prepare(export)?;
    let mut seen = HashSet::new();
    for payment in &export.payments {
        if !seen.insert(payment.id) {
            return Err(Invalid(format!("payment {} is in the export twice", payment.id)));
        }
    }

    // How many customers have each name word, and each phone (worked out once).
    let mut word_customers: HashMap<&str, usize> = HashMap::new();
    let mut phone_customers: HashMap<&str, usize> = HashMap::new();
    for c in &customers {
        for word in c.words.iter().collect::<BTreeSet<_>>() {
            *word_customers.entry(word).or_default() += 1;
        }
        for phone in c.customer.phones.iter().collect::<BTreeSet<_>>() {
            *phone_customers.entry(phone).or_default() += 1;
        }
    }

    let mut suggestions = Vec::new();
    for payment in &export.payments {
        let candidates = suggest(payment, &customers, &word_customers, &phone_customers)?;
        if !candidates.is_empty() {
            suggestions.push(Suggestion {
                transaction_id: payment.id,
                candidates,
            });
        }
    }

    Ok(Report {
        format: FORMAT,
        payments_checked: export.payments.len(),
        customers_compared: customers.len(),
        suggestions,
        duplicates: duplicates(&customers),
    })
}

fn prepare(export: &Export) -> Result<Vec<Prepared<'_>>, Invalid> {
    let mut seen = HashSet::new();
    export
        .customers
        .iter()
        .map(|customer| {
            if !seen.insert(customer.id) {
                return Err(Invalid(format!("customer {} is in the export twice", customer.id)));
            }
            if let Some(phone) = customer.phones.iter().find(|p| !is_phone(p)) {
                return Err(Invalid(format!("customer {}: {phone:?} is not nine digits", customer.id)));
            }
            let amounts = |list: &[String]| list.iter().map(|a| money(a, customer.id)).collect::<Result<Vec<_>, _>>();
            Ok(Prepared {
                customer,
                numbers: customer.numbers.iter().map(|n| account_key(n)).filter(|n| !n.is_empty()).collect(),
                words: name_words(&customer.name),
                addresses: customer.addresses.iter().filter_map(|a| address_key(a)).collect(),
                recent: amounts(&customer.recent_payments)?,
                open_bills: amounts(&customer.open_bills)?,
                owed: customer.owed.as_deref().map(|a| money(a, customer.id)).transpose()?,
            })
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------------------------
// Whose is this payment?

/// One reason a payment points at a customer.
struct Clue {
    weight: f64,
    reason: String,
    /// The account, phone or name: without one of these, an amount alone never suggests anybody (hundreds of
    /// customers pay 1,000).
    identifies: bool,
}

fn suggest(
    payment: &Payment,
    customers: &[Prepared],
    word_customers: &HashMap<&str, usize>,
    phone_customers: &HashMap<&str, usize>,
) -> Result<Vec<Candidate>, Invalid> {
    let amount = money(&payment.amount, payment.id)?;
    let typed = payment.account.as_deref().map(account_key).unwrap_or_default();
    let phone = match payment.payer_phone.as_deref() {
        None | Some("") => None,
        Some(p) => Some(PayerPhone::parse(p).ok_or_else(|| Invalid(format!("payment {}: payer phone {p:?} cannot be read", payment.id)))?),
    };
    let payer_words = payment.payer_name.as_deref().map(name_words).unwrap_or_default();

    let mut candidates: Vec<Candidate> = Vec::new();
    for c in customers {
        let mut clues: Vec<Clue> = Vec::new();
        if let Some(clue) = account_clue(&typed, &c.numbers) {
            clues.push(clue);
        }
        if let Some(phone) = &phone
            && let Some(clue) = phone_clue(phone, &c.customer.phones, phone_customers)
        {
            clues.push(clue);
        }
        if let Some(clue) = name_clue(&payer_words, &c.words, word_customers) {
            clues.push(clue);
        }
        if !clues.iter().any(|clue| clue.identifies) {
            continue;
        }
        if let Some(clue) = amount_clue(amount, c) {
            clues.push(clue);
        }
        clues.sort_by(|a, b| b.weight.total_cmp(&a.weight));
        let score = 1.0 - clues.iter().map(|clue| 1.0 - clue.weight).product::<f64>();
        if score < POSSIBLE {
            continue;
        }
        candidates.push(Candidate {
            customer_id: c.customer.id,
            confidence: confidence(score),
            score: (score * 100.0).round() / 100.0,
            reasons: clues.into_iter().map(|clue| clue.reason).collect(),
        });
    }
    candidates.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.customer_id.cmp(&b.customer_id)));
    // A confidence word must be true of the customer, not just of the clues: when another customer fits about as
    // well, each is one step less sure (two "very likely" customers are each only "likely").
    let scores: Vec<f64> = candidates.iter().map(|c| c.score).collect();
    for (i, c) in candidates.iter_mut().enumerate() {
        if scores
            .iter()
            .enumerate()
            .any(|(j, s)| j != i && (s - c.score).abs() <= ABOUT_AS_WELL)
        {
            c.confidence = match c.confidence {
                "very likely" => "likely",
                _ => "possible",
            };
            c.reasons
                .push("Another customer fits this payment about as well: check which one before assigning.".into());
        }
    }
    candidates.truncate(MOST_CANDIDATES);
    Ok(candidates)
}

fn confidence(score: f64) -> &'static str {
    if score >= VERY_LIKELY {
        "very likely"
    } else if score >= LIKELY {
        "likely"
    } else {
        "possible"
    }
}

/// The best way the account typed reaches one of the customer's numbers.
fn account_clue(typed: &str, numbers: &[String]) -> Option<Clue> {
    if typed.chars().count() < SHORTEST_NUMBER {
        return None;
    }
    let mut best: Option<Clue> = None;
    for number in numbers.iter().filter(|n| n.chars().count() >= SHORTEST_NUMBER) {
        let clue = if typed == number {
            Some((
                WEIGHT_ACCOUNT_EXACT,
                format!("The account typed, {typed}, is this customer's number."),
            ))
        } else if swapped_neighbours(typed, number) {
            Some((
                WEIGHT_ACCOUNT_SWAPPED,
                format!("The account typed, {typed}, is this customer's number {number} with two neighbouring digits swapped."),
            ))
        } else if levenshtein(typed, number) == 1 {
            let slip = match typed.chars().count().cmp(&number.chars().count()) {
                std::cmp::Ordering::Equal => "one digit different",
                std::cmp::Ordering::Less => "one digit left out",
                std::cmp::Ordering::Greater => "one digit too many",
            };
            Some((
                WEIGHT_ACCOUNT_ONE_SLIP,
                format!("The account typed, {typed}, is this customer's number {number} with {slip}."),
            ))
        } else if typed.chars().count().min(number.chars().count()) >= TWO_SLIPS_MIN_LENGTH && osa_distance(typed, number) == 2 {
            Some((
                WEIGHT_ACCOUNT_TWO_SLIPS,
                format!("The account typed, {typed}, is two keystrokes away from this customer's number {number}."),
            ))
        } else {
            None
        };
        if let Some((weight, reason)) = clue
            && best.as_ref().is_none_or(|b| weight > b.weight)
        {
            best = Some(Clue {
                weight,
                reason,
                identifies: true,
            });
        }
    }
    best
}

/// The same characters with exactly one pair of neighbours swapped (12354 for 12345).
fn swapped_neighbours(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.len() != b.len() {
        return false;
    }
    let differ: Vec<usize> = (0..a.len()).filter(|&i| a[i] != b[i]).collect();
    matches!(differ.as_slice(), [i, j] if *j == i + 1 && a[*i] == b[*j] && a[*j] == b[*i])
}

/// The payer's phone as M-Pesa gave it: all nine digits, or the start and end with the middle hidden.
enum PayerPhone {
    Full(String),
    Masked { start: String, end: String },
}

/// Fewest digits a hidden number must show to be compared at all.
const MASKED_MIN_SHOWN: usize = 4;

impl PayerPhone {
    fn parse(text: &str) -> Option<PayerPhone> {
        if is_phone(text) {
            return Some(PayerPhone::Full(text.to_owned()));
        }
        let (start, end) = text.split_once('*')?;
        let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
        (digits(start) && digits(end) && start.len() + end.len() < 9).then(|| PayerPhone::Masked {
            start: start.to_owned(),
            end: end.to_owned(),
        })
    }
}

fn phone_clue(payer: &PayerPhone, phones: &[String], phone_customers: &HashMap<&str, usize>) -> Option<Clue> {
    match payer {
        PayerPhone::Full(number) => phones.iter().any(|p| p == number).then(|| {
            let sharing = phone_customers.get(number.as_str()).copied().unwrap_or(1);
            Clue {
                weight: WEIGHT_PHONE,
                reason: if sharing > 1 {
                    format!("The payer's phone number is this customer's phone number ({sharing} customers have this number).")
                } else {
                    "The payer's phone number is this customer's phone number.".into()
                },
                identifies: true,
            }
        }),
        PayerPhone::Masked { start, end } => (start.len() + end.len() >= MASKED_MIN_SHOWN
            && phones.iter().any(|p| p.starts_with(start.as_str()) && p.ends_with(end.as_str())))
        .then(|| Clue {
            weight: WEIGHT_PHONE_MASKED,
            reason: "The digits M-Pesa shows of the payer's phone number fit this customer's phone number.".into(),
            identifies: false,
        }),
    }
}

fn name_clue(payer: &[String], customer: &[String], word_customers: &HashMap<&str, usize>) -> Option<Clue> {
    if payer.is_empty() || customer.is_empty() {
        return None;
    }
    let (found, slips) = matched_words(customer, payer);
    let of = customer.len();
    let spelt = if slips > 0 { ", allowing for a spelling slip" } else { "" };
    let (weight, reason) = if found >= 2 && found == of {
        (
            WEIGHT_NAME_ALL,
            format!("The payer's name has all of this customer's names in it{spelt}."),
        )
    } else if found >= 3 {
        (
            WEIGHT_NAME_ALL,
            format!("The payer's name has {found} of this customer's {of} names in it{spelt}."),
        )
    } else if found == 2 {
        (
            WEIGHT_NAME_SOME,
            format!("The payer's name has 2 of this customer's {of} names in it{spelt}."),
        )
    } else if found == 1 {
        // Which word matched: the rarest of the customer's words the payer has.
        let rarest = customer
            .iter()
            .filter(|w| payer.iter().any(|p| same_word(w, p)))
            .map(|w| word_customers.get(w.as_str()).copied().unwrap_or(1))
            .min()?;
        if rarest > RARE_NAME_CUSTOMERS {
            return None;
        }
        let few = if rarest == 1 {
            "no other customer has".to_owned()
        } else {
            format!("only {rarest} customers have")
        };
        (
            WEIGHT_NAME_RARE,
            format!("The payer's name shares one name with this customer, a name {few}."),
        )
    } else {
        return None;
    };
    Some(Clue {
        weight,
        reason,
        identifies: true,
    })
}

fn amount_clue(amount: i64, c: &Prepared) -> Option<Clue> {
    let shown = kes(amount);
    let clue = |weight: f64, reason: String| {
        Some(Clue {
            weight,
            reason,
            identifies: false,
        })
    };
    if c.owed == Some(amount) && amount > 0 {
        return clue(WEIGHT_AMOUNT_OWED, format!("{shown} is exactly what this customer owes in all."));
    }
    if c.open_bills.contains(&amount) {
        return clue(
            WEIGHT_AMOUNT_OWED,
            format!("{shown} is exactly what is unpaid on one of this customer's bills."),
        );
    }
    let times = c.recent.iter().filter(|&&a| a == amount).count();
    let of = c.recent.len();
    match times {
        0 => None,
        1 => clue(
            WEIGHT_AMOUNT_ONCE,
            format!("This customer paid {shown} once in their last {of} payments."),
        ),
        _ => clue(
            WEIGHT_AMOUNT_USUAL,
            format!("This customer paid {shown} {times} times in their last {of} payments."),
        ),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Is this the same person twice?

#[derive(PartialEq)]
enum Names {
    Same(String),
    Alike(String),
    Different,
}

fn compare_names(a: &[String], b: &[String]) -> Names {
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    if short.is_empty() {
        return Names::Different;
    }
    let (found, slips) = matched_words(short, long);
    if found == short.len() && (short.len() >= 2 || long.len() == 1) {
        Names::Same(if short.len() < long.len() {
            "All of one customer's names are in the other's name (a name left out or added).".into()
        } else if slips > 0 {
            "Their names are the same but for a small spelling difference.".into()
        } else {
            "Their names are the same.".into()
        })
    } else if found >= 2 {
        Names::Alike(format!("Their names have {found} names in common."))
    } else if short.len() == 1 && found == 1 {
        Names::Alike("One customer's one-word name is in the other's name.".into())
    } else {
        Names::Different
    }
}

fn duplicates(customers: &[Prepared]) -> Vec<Duplicate> {
    // Only customers sharing a phone or an address are compared: every rule below needs one of them.
    let mut by_phone: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut by_address: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, c) in customers.iter().enumerate() {
        for phone in c.customer.phones.iter().collect::<BTreeSet<_>>() {
            by_phone.entry(phone).or_default().push(i);
        }
        for address in c.addresses.iter().collect::<BTreeSet<_>>() {
            by_address.entry(address).or_default().push(i);
        }
    }
    let mut phone_pairs = BTreeSet::new();
    let mut address_pairs = BTreeSet::new();
    for (groups, pairs) in [(&by_phone, &mut phone_pairs), (&by_address, &mut address_pairs)] {
        for group in groups.values().filter(|g| g.len() > 1 && g.len() <= CROWD) {
            for (n, &i) in group.iter().enumerate() {
                for &j in &group[n + 1..] {
                    pairs.insert((i.min(j), i.max(j)));
                }
            }
        }
    }

    let mut found = Vec::new();
    for &(i, j) in phone_pairs.union(&address_pairs) {
        let (phone, address) = (phone_pairs.contains(&(i, j)), address_pairs.contains(&(i, j)));
        let names = compare_names(&customers[i].words, &customers[j].words);
        let confidence = match (&names, phone, address) {
            (Names::Same(_), true, _) => "very likely",
            (Names::Same(_), false, true) | (Names::Alike(_), true, _) => "likely",
            (Names::Alike(_), false, true) | (Names::Different, true, true) => "possible",
            _ => continue,
        };
        let mut reasons = Vec::new();
        if let Names::Same(reason) | Names::Alike(reason) = names {
            reasons.push(reason);
        }
        if phone {
            reasons.push("They have the same phone number.".into());
        }
        if address {
            reasons.push("They each have a connection at the same address.".into());
        }
        let (a, b) = (customers[i].customer.id, customers[j].customer.id);
        found.push(Duplicate {
            customer_ids: [a.min(b), a.max(b)],
            confidence,
            reasons,
        });
    }
    let rank = |c: &str| ["very likely", "likely", "possible"].iter().position(|w| *w == c);
    found.sort_by(|a, b| {
        rank(a.confidence)
            .cmp(&rank(b.confidence))
            .then(a.customer_ids.cmp(&b.customer_ids))
    });
    found
}

// ---------------------------------------------------------------------------------------------------------------
// Shared pieces

/// How many of `words` have a partner in `among` (each partner used once), and how many of those only with a
/// spelling slip.
fn matched_words(words: &[String], among: &[String]) -> (usize, usize) {
    let mut used = vec![false; among.len()];
    let (mut found, mut slips) = (0, 0);
    for word in words {
        let exact = (0..among.len()).find(|&k| !used[k] && among[k] == *word);
        let partner = exact.or_else(|| (0..among.len()).find(|&k| !used[k] && same_word(word, &among[k])));
        if let Some(k) = partner {
            used[k] = true;
            found += 1;
            if exact.is_none() {
                slips += 1;
            }
        }
    }
    (found, slips)
}

fn same_word(a: &str, b: &str) -> bool {
    a == b || (a.chars().count() >= SLIP_MIN_LETTERS && b.chars().count() >= SLIP_MIN_LETTERS && jaro_winkler(a, b) >= SAME_WORD)
}

/// Titles say nothing about who someone is.
const TITLES: [&str; 6] = ["mr", "mrs", "ms", "miss", "dr", "rev"];

/// Lower-case words of two letters or more, without titles. Initials ("W") are left out: too many people share one.
fn name_words(name: &str) -> Vec<String> {
    name.split(|c: char| !c.is_alphabetic())
        .map(str::to_lowercase)
        .filter(|w| w.chars().count() >= 2 && !TITLES.contains(&w.as_str()))
        .collect()
}

fn account_key(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// Lower-case words of an address with common short forms spelt out; none when too vague to mean one place
/// (a single word such as an estate's name).
fn address_key(address: &str) -> Option<String> {
    let words: Vec<String> = address
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| match w.to_lowercase().as_str() {
            "rd" => "road".to_owned(),
            "st" => "street".to_owned(),
            "ave" | "av" => "avenue".to_owned(),
            "apt" | "apts" => "apartments".to_owned(),
            other => other.to_owned(),
        })
        .collect();
    (words.len() >= 2).then(|| words.join(" "))
}

fn is_phone(text: &str) -> bool {
    text.len() == 9 && text.bytes().all(|b| b.is_ascii_digit())
}

/// "1500.00" → 150000 cents. Exact: never through a float.
fn money(amount: &str, id: u64) -> Result<i64, Invalid> {
    let (whole, fraction) = amount.split_once('.').unwrap_or((amount, ""));
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty() || whole.len() > 12 || fraction.len() > 2 || !digits(whole) || !digits(fraction) {
        return Err(Invalid(format!("{id}: {amount:?} is not an amount")));
    }
    let fraction = format!("{fraction:0<2}");
    Ok(whole.parse::<i64>().unwrap_or(0) * 100 + fraction.parse::<i64>().unwrap_or(0))
}

/// "KES 1,500" or "KES 1,234.50", as the office writes amounts.
fn kes(cents: i64) -> String {
    let whole = (cents / 100).to_string();
    let mut grouped = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(c);
    }
    match cents % 100 {
        0 => format!("KES {grouped}"),
        rest => format!("KES {grouped}.{rest:02}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn customer(id: u64, number: &str, name: &str, phone: Option<&str>) -> Customer {
        Customer {
            id,
            numbers: vec![number.into()],
            name: name.into(),
            phones: phone.map(|p| vec![p.to_owned()]).unwrap_or_default(),
            addresses: vec![],
            recent_payments: vec![],
            open_bills: vec![],
            owed: None,
        }
    }

    fn payment(account: Option<&str>, name: Option<&str>, phone: Option<&str>, amount: &str) -> Payment {
        Payment {
            id: 1,
            account: account.map(Into::into),
            payer_name: name.map(Into::into),
            payer_phone: phone.map(Into::into),
            amount: amount.into(),
        }
    }

    fn run(customers: Vec<Customer>, payments: Vec<Payment>) -> Report {
        check(&Export {
            format: FORMAT,
            customers,
            payments,
        })
        .expect("a valid export")
    }

    fn candidates(report: &Report) -> Vec<(u64, &'static str)> {
        report
            .suggestions
            .first()
            .map(|s| s.candidates.iter().map(|c| (c.customer_id, c.confidence)).collect())
            .unwrap_or_default()
    }

    #[test]
    fn refuses_another_format() {
        let export = Export {
            format: 2,
            customers: vec![],
            payments: vec![],
        };
        assert_eq!(check(&export).unwrap_err(), Invalid("this reads export format 1, not 2".into()));
    }

    #[test]
    fn refuses_an_amount_that_is_not_exact_money() {
        let export = Export {
            format: FORMAT,
            customers: vec![customer(1, "12345", "Jane Mwangi", None)],
            payments: vec![payment(Some("12354"), None, None, "1e3")],
        };
        assert!(check(&export).is_err());
    }

    #[test]
    fn refuses_a_phone_that_is_not_nine_digits() {
        let export = Export {
            format: FORMAT,
            customers: vec![customer(1, "12345", "Jane Mwangi", Some("0712345678"))],
            payments: vec![],
        };
        assert!(check(&export).is_err());
    }

    #[test]
    fn two_neighbouring_digits_swapped_is_likely() {
        let report = run(
            vec![
                customer(1, "12345", "Jane Mwangi", None),
                customer(2, "67890", "Peter Otieno", None),
            ],
            vec![payment(Some("12354"), None, None, "500.00")],
        );
        assert_eq!(candidates(&report), vec![(1, "likely")]);
        assert_eq!(
            report.suggestions[0].candidates[0].reasons,
            vec!["The account typed, 12354, is this customer's number 12345 with two neighbouring digits swapped."]
        );
    }

    #[test]
    fn one_digit_left_out_or_wrong_is_likely() {
        let report = run(
            vec![customer(1, "12345", "A B", None)],
            vec![payment(Some("1245"), None, None, "1.00")],
        );
        assert_eq!(candidates(&report), vec![(1, "likely")]);
        assert!(report.suggestions[0].candidates[0].reasons[0].ends_with("with one digit left out."));
        let report = run(
            vec![customer(1, "12345", "A B", None)],
            vec![payment(Some("12395"), None, None, "1.00")],
        );
        assert!(report.suggestions[0].candidates[0].reasons[0].ends_with("with one digit different."));
    }

    #[test]
    fn two_keystrokes_away_is_only_possible() {
        let report = run(
            vec![customer(1, "12345", "A B", None)],
            vec![payment(Some("12399"), None, None, "1.00")],
        );
        assert_eq!(candidates(&report), vec![(1, "possible")]);
    }

    #[test]
    fn a_short_number_is_not_compared() {
        let report = run(
            vec![customer(1, "123", "A B", None)],
            vec![payment(Some("124"), None, None, "1.00")],
        );
        assert!(report.suggestions.is_empty());
    }

    #[test]
    fn the_same_phone_and_name_is_very_likely() {
        let report = run(
            vec![customer(1, "12345", "Jane Wanjiru Mwangi", Some("712345678"))],
            vec![payment(Some("99999"), Some("JANE W MWANGI"), Some("712345678"), "500.00")],
        );
        // Jane and Mwangi of the customer's three names: the phone and two names.
        assert_eq!(candidates(&report), vec![(1, "likely")]);
        let report = run(
            vec![customer(1, "12345", "Jane Mwangi", Some("712345678"))],
            vec![payment(Some("99999"), Some("JANE MWANGI"), Some("712345678"), "500.00")],
        );
        assert_eq!(candidates(&report), vec![(1, "very likely")]);
    }

    #[test]
    fn a_masked_phone_alone_suggests_nobody() {
        let report = run(
            vec![customer(1, "12345", "Jane Mwangi", Some("712345678"))],
            vec![payment(None, Some("PETER OTIENO"), Some("7*678"), "500.00")],
        );
        assert!(report.suggestions.is_empty());
    }

    #[test]
    fn an_amount_alone_suggests_nobody() {
        let mut c = customer(1, "12345", "Jane Mwangi", None);
        c.owed = Some("500.00".into());
        let report = run(vec![c], vec![payment(Some("88888"), Some("PETER OTIENO"), None, "500.00")]);
        assert!(report.suggestions.is_empty());
    }

    #[test]
    fn the_amount_owed_strengthens_a_mistyped_number() {
        let mut c = customer(1, "12345", "Jane Mwangi", None);
        c.owed = Some("1500".into());
        c.recent_payments = vec!["1500.00".into(), "1500.00".into()];
        let report = run(vec![c], vec![payment(Some("12354"), None, None, "1500.00")]);
        let found = &report.suggestions[0].candidates[0];
        assert_eq!(found.score, 0.7);
        assert_eq!(found.reasons[1], "KES 1,500 is exactly what this customer owes in all.");
    }

    #[test]
    fn a_usual_amount_is_said_with_how_often() {
        let mut c = customer(1, "12345", "Jane Mwangi", None);
        c.recent_payments = vec!["1234.50".into(), "1234.50".into(), "800.00".into()];
        let report = run(vec![c], vec![payment(Some("12354"), None, None, "1234.50")]);
        assert_eq!(
            report.suggestions[0].candidates[0].reasons[1],
            "This customer paid KES 1,234.50 2 times in their last 3 payments."
        );
    }

    #[test]
    fn a_spelling_slip_in_the_name_still_counts() {
        let report = run(
            vec![customer(1, "12345", "Jane Mwangi", None)],
            vec![payment(Some("12354"), Some("JANE MWAGNI"), None, "1.00")],
        );
        let found = &report.suggestions[0].candidates[0];
        assert_eq!(found.confidence, "very likely");
        assert_eq!(
            found.reasons[1],
            "The payer's name has all of this customer's names in it, allowing for a spelling slip."
        );
    }

    #[test]
    fn one_common_name_in_common_says_nothing() {
        let customers = vec![
            customer(1, "11111", "Jane Mwangi", None),
            customer(2, "22222", "Peter Mwangi", None),
            customer(3, "33333", "Mary Mwangi", None),
        ];
        let report = run(customers, vec![payment(None, Some("JOHN MWANGI"), None, "1.00")]);
        assert!(report.suggestions.is_empty());
    }

    #[test]
    fn customers_fitting_about_as_well_are_each_less_sure() {
        let customers = vec![
            customer(1, "12345", "Jane Mwangi", Some("712345678")),
            customer(2, "54321", "Jane Mwangi", Some("712345678")),
        ];
        let report = run(customers, vec![payment(None, Some("JANE MWANGI"), Some("712345678"), "1.00")]);
        assert_eq!(candidates(&report), vec![(1, "likely"), (2, "likely")]);
        assert!(
            report.suggestions[0].candidates[0]
                .reasons
                .last()
                .unwrap()
                .starts_with("Another customer fits")
        );
    }

    #[test]
    fn at_most_three_customers_most_likely_first() {
        let customers = (1..=5).map(|i| customer(i, &format!("1234{i}"), "A B", None)).collect();
        let report = run(customers, vec![payment(Some("12340"), None, None, "1.00")]);
        assert_eq!(report.suggestions[0].candidates.len(), 3);
    }

    #[test]
    fn the_report_names_no_name_or_phone() {
        let mut c = customer(1, "12345", "Jane Wanjiru Mwangi", Some("712345678"));
        c.addresses = vec!["Plot 12 Kiambu Road".into()];
        let mut twin = customer(2, "12999", "Jane W Mwangi", Some("712345678"));
        twin.addresses = vec!["plot 12, kiambu rd".into()];
        let report = run(
            vec![c, twin],
            vec![payment(Some("12354"), Some("JANE MWANGI"), Some("712345678"), "1.00")],
        );
        let json = serde_json::to_string(&report).unwrap().to_lowercase();
        assert!(!report.suggestions.is_empty() && !report.duplicates.is_empty());
        for private in ["jane", "mwangi", "wanjiru", "712345678", "kiambu", "plot"] {
            assert!(!json.contains(private), "{private} is in the report");
        }
    }

    #[test]
    fn duplicate_same_phone_and_same_name_is_very_likely() {
        let report = run(
            vec![
                customer(1, "11111", "Jane Mwangi", Some("712345678")),
                customer(2, "22222", "JANE MWANGI", Some("712345678")),
            ],
            vec![],
        );
        assert_eq!(report.duplicates.len(), 1);
        assert_eq!(report.duplicates[0].customer_ids, [1, 2]);
        assert_eq!(report.duplicates[0].confidence, "very likely");
        assert_eq!(
            report.duplicates[0].reasons,
            vec!["Their names are the same.", "They have the same phone number."]
        );
    }

    #[test]
    fn duplicate_same_phone_and_address_with_different_names_is_possible() {
        let mut a = customer(1, "11111", "Jane Mwangi", Some("712345678"));
        let mut b = customer(2, "22222", "Peter Otieno", Some("712345678"));
        a.addresses = vec!["Plot 12 Kiambu Road".into()];
        b.addresses = vec!["plot 12, Kiambu Rd".into()];
        let report = run(vec![a, b], vec![]);
        assert_eq!(report.duplicates[0].confidence, "possible");
    }

    #[test]
    fn duplicate_same_name_and_address_is_likely() {
        let mut a = customer(1, "11111", "Jane Wanjiru Mwangi", None);
        let mut b = customer(2, "22222", "Jane Mwangi", None);
        a.addresses = vec!["Plot 12 Kiambu Road".into()];
        b.addresses = vec!["Plot 12 Kiambu Road".into()];
        let report = run(vec![a, b], vec![]);
        assert_eq!(report.duplicates[0].confidence, "likely");
        assert_eq!(
            report.duplicates[0].reasons[0],
            "All of one customer's names are in the other's name (a name left out or added)."
        );
    }

    #[test]
    fn a_shared_phone_alone_is_not_a_duplicate() {
        let report = run(
            vec![
                customer(1, "11111", "Jane Mwangi", Some("712345678")),
                customer(2, "22222", "Peter Otieno", Some("712345678")),
            ],
            vec![],
        );
        assert!(report.duplicates.is_empty());
    }

    #[test]
    fn a_phone_shared_by_a_crowd_is_not_evidence() {
        // A landlord's number on five tenants' accounts, two of them named alike.
        let customers = (1..=5)
            .map(|i| {
                customer(
                    i,
                    &format!("1000{i}"),
                    if i <= 2 { "Jane Mwangi" } else { "Someone Else" },
                    Some("712345678"),
                )
            })
            .collect();
        assert!(run(customers, vec![]).duplicates.is_empty());
    }

    #[test]
    fn a_vague_address_is_not_compared() {
        let mut a = customer(1, "11111", "Jane Mwangi", None);
        let mut b = customer(2, "22222", "Jane Mwangi", None);
        a.addresses = vec!["Kahawa".into()];
        b.addresses = vec!["Kahawa".into()];
        assert!(run(vec![a, b], vec![]).duplicates.is_empty());
    }

    #[test]
    fn swapped_neighbours_only_for_one_adjacent_swap() {
        assert!(swapped_neighbours("12354", "12345"));
        assert!(!swapped_neighbours("15342", "12345"));
        assert!(!swapped_neighbours("12345", "12345"));
    }

    #[test]
    fn money_is_exact_and_shown_as_kes() {
        assert_eq!(money("1500", 1), Ok(150_000));
        assert_eq!(money("0.5", 1), Ok(50));
        assert!(money("-1", 1).is_err() && money("1.234", 1).is_err() && money("", 1).is_err());
        assert_eq!(kes(123_456_789), "KES 1,234,567.89");
        assert_eq!(kes(100_000), "KES 1,000");
    }
}
