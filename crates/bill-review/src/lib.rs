//! Ranks a month's bills by what is at stake if they are wrong, so the office checks the riskiest first, before
//! the bill texts go out. The app already holds bill texts for approval and flags a reading against the meter's
//! last three bills; this looks wider (a customer's last six read bills, the other customers in the zone, the run
//! of estimates, the bill's total) and puts a sum of money on each, so 400 texts are not checked in street order.
//!
//! Each finding is a *reason to check*, never a verdict: a reading can be right and still unusual. The signals,
//! and why each earns its place (each is tuned to stay quiet on ordinary bills; see the constants):
//!
//! - **high_use**: this bill's water a month far above the customer's own usual (the median of its last six read
//!   bills), and well clear of the highest of them. A misread dial or a typed digit; or a leak the customer should hear about.
//! - **low_use**: far below its usual and well under the lowest of them (not zero). A reading taken too low is paid for
//!   later: the next actual reading carries the difference, a large true-up the customer did not expect.
//! - **zero_use**: next to nothing on a connection that is on, from a customer who usually uses water. A stuck
//!   meter, a bypass, an unread meter, or a house left empty; the true-up again if the reading was wrong.
//! - **zone_high** / **zone_low**: far from the other customers of the same category in the same zone this month.
//!   For a customer with no history of its own (three read bills needed), the only comparison there is; for one
//!   with history, only said beside high_use or low_use/zero_use, so a household that always uses three times its
//!   neighbours is not flagged every month.
//! - **estimates_in_a_row**: the second estimated bill in a row or more. One estimate is routine (the billing run
//!   lists them, and the next reading settles it); a run of them is money billed on guesses that one reading will
//!   settle at once.
//! - **total_jump**: the bill's total far above the customer's usual bill when its water does not explain it (a
//!   wrong tariff or category, a minimum charge, a fee).
//! - **first_bill_large**: a connection's first bill far above what comparable customers in its zone paid: usually
//!   an out-of-date opening reading, which charges every m³ since.
//!
//! Every amount is in cents (integers). The money at stake on a bill is the largest of its reasons': the
//! difference between this bill and the bill the comparison expects (for estimates, what was billed since the
//! meter was last read). Bills come largest first, at most [`MAX_LISTED`] of them.
//!
//! It only reads an export (the app's `BillReviewExport`) and writes a report: no names or phone numbers, only
//! bill and connection ids.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

pub const FORMAT: u32 = 1;

/// Read bills before this one that say what a customer's usual is: the latest this many...
const USUAL_FROM: usize = 6;
/// ...and at least this many (fewer says too little: one odd month would set "usual").
const USUAL_MIN: usize = 3;
/// high_use: at least this many times its usual, this many m³ a month more, and clear of every bill it is compared
/// with (a customer whose use already swung that high is not flagged for doing it again: 18.6 m³ after a month of
/// 18.3 is that customer's own range, not a misread).
const HIGH_FACTOR: f64 = 2.0;
const HIGH_MIN_M3: f64 = 5.0;
/// "Clear of": above its highest by this factor (or below its lowest by LOW_CLEAR).
const HIGH_CLEAR: f64 = 1.25;
/// low_use: at most this share of its usual, this many m³ a month less, and clear below every bill compared with.
const LOW_FACTOR: f64 = 0.5;
const LOW_MIN_M3: f64 = 5.0;
const LOW_CLEAR: f64 = 0.8;
/// Under this many m³ a month is "next to nothing" (zero_use, not low_use)...
const NEAR_ZERO_M3: f64 = 1.0;
/// ...worth a check when the customer usually uses at least this much.
const ZERO_USUAL_MIN_M3: f64 = 3.0;
/// Zone comparisons need this many other read bills of the same zone and category this month.
const ZONE_MIN_BILLS: usize = 10;
/// zone_high: at least this many times the zone's median and this many m³ a month more.
const ZONE_HIGH_FACTOR: f64 = 3.0;
const ZONE_HIGH_MIN_M3: f64 = 10.0;
/// zone_low: at most this share of the zone's median and this many m³ a month less.
const ZONE_LOW_FACTOR: f64 = 0.25;
const ZONE_LOW_MIN_M3: f64 = 5.0;
/// estimates_in_a_row: this many estimated bills in a row, this one included.
const ESTIMATES_RUN: usize = 2;
/// total_jump and first_bill_large: at least this many times the usual (or the zone's) bill, and this much more.
const TOTAL_FACTOR: i64 = 2;
const TOTAL_MIN_CENTS: i64 = 100_000;
/// total_jump is for a total the water does not explain: its water at most this many times its usual.
const TOTAL_WATER_FACTOR: f64 = 1.5;
/// At most this many bills listed: the office checks from the top, and a list of 400 is no ordering at all.
pub const MAX_LISTED: usize = 50;

#[derive(Debug, Deserialize)]
pub struct Export {
    pub format: u32,
    /// The billing month reviewed, "2026-10-01".
    pub period: String,
    pub bills: Vec<Bill>,
}

#[derive(Debug, Deserialize)]
pub struct Bill {
    pub bill_id: u64,
    pub connection_id: u64,
    /// The connection's zone and tariff category (none: not compared with a zone).
    pub zone: Option<String>,
    pub category: Option<String>,
    /// Whether the connection is on now (zero use on a disconnected one is expected).
    pub active: bool,
    pub months: u32,
    /// The reading the bill was measured from (said for a first bill), and the water billed, as stored ("41.0000").
    pub previous_reading: String,
    pub consumption: String,
    pub total_cents: i64,
    pub estimated: bool,
    /// The connection's bills before this month, oldest first (the app sends at most twelve).
    #[serde(default)]
    pub earlier: Vec<Earlier>,
}

#[derive(Debug, Deserialize)]
pub struct Earlier {
    pub period: String,
    pub months: u32,
    pub consumption: String,
    pub total_cents: i64,
    pub estimated: bool,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Reason {
    pub kind: &'static str,
    /// Said for the office, in sentences, ending with what to check.
    pub detail: String,
    pub at_stake_cents: i64,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Flagged {
    pub bill_id: u64,
    pub connection_id: u64,
    /// The largest of its reasons'.
    pub at_stake_cents: i64,
    /// Largest first.
    pub reasons: Vec<Reason>,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub format: u32,
    pub period: String,
    pub bills_reviewed: usize,
    /// Bills with a reason to check, all of them; `bills` lists at most MAX_LISTED.
    pub flagged: usize,
    pub bills: Vec<Flagged>,
}

#[derive(Debug, PartialEq)]
pub struct Invalid(pub String);

/// One bill's figures, parsed: water in ten-thousandths of a m³.
struct Figures<'a> {
    period: &'a str,
    months: u32,
    water: i64,
    total: i64,
    estimated: bool,
}

impl Figures<'_> {
    fn per_month(&self) -> f64 {
        self.water as f64 / 10_000.0 / f64::from(self.months)
    }

    fn total_per_month(&self) -> i64 {
        self.total / i64::from(self.months)
    }
}

/// A customer's usual, from its latest read bills.
struct Usual {
    bills: usize,
    use_per_month: f64,
    highest: f64,
    lowest: f64,
    total_per_month: i64,
    had_near_zero: bool,
}

/// The read bills of one zone and category this month.
struct Zone {
    bills: usize,
    use_per_month: f64,
    total_per_month: i64,
}

pub fn review(export: &Export) -> Result<Report, Invalid> {
    if export.format != FORMAT {
        return Err(Invalid(format!("this reads export format {FORMAT}, not {}", export.format)));
    }
    if !is_month(&export.period) {
        return Err(Invalid(format!("period {:?} is not a billing month (YYYY-MM-01)", export.period)));
    }
    let mut seen = HashSet::new();
    let mut parsed = Vec::with_capacity(export.bills.len());
    for bill in &export.bills {
        if !seen.insert(bill.bill_id) {
            return Err(Invalid(format!("bill {} is in the export twice", bill.bill_id)));
        }
        parsed.push(parse(bill, &export.period)?);
    }

    // Each zone's medians once (not again for every bill in it).
    // (zone, category) → each read bill's m³ a month and total a month.
    type Group = (Vec<f64>, Vec<i64>);
    let mut groups: HashMap<(&str, &str), Group> = HashMap::new();
    for (bill, (this, _)) in export.bills.iter().zip(&parsed) {
        if let (Some(zone), Some(category), false) = (bill.zone.as_deref(), bill.category.as_deref(), this.estimated) {
            let group = groups.entry((zone, category)).or_default();
            group.0.push(this.per_month());
            group.1.push(this.total_per_month());
        }
    }
    let zones: HashMap<(&str, &str), Zone> = groups
        .into_iter()
        // (The bill compared is one of them: ten others besides it.)
        .filter(|(_, (uses, _))| uses.len() > ZONE_MIN_BILLS)
        .map(|(key, (uses, totals))| {
            let zone = Zone {
                bills: uses.len(),
                use_per_month: median(&uses),
                total_per_month: median_cents(&totals),
            };
            (key, zone)
        })
        .collect();

    let mut flagged = Vec::new();
    for (bill, (this, earlier)) in export.bills.iter().zip(&parsed) {
        let zone = match (bill.zone.as_deref(), bill.category.as_deref()) {
            (Some(zone), Some(category)) => zones.get(&(zone, category)).map(|z| (zone, category, z)),
            _ => None,
        };
        let reasons = reasons(bill, this, earlier, zone);
        if !reasons.is_empty() {
            flagged.push(Flagged {
                bill_id: bill.bill_id,
                connection_id: bill.connection_id,
                at_stake_cents: reasons.iter().map(|r| r.at_stake_cents).max().unwrap_or(0),
                reasons,
            });
        }
    }
    // Most money first; the same sum in bill order, so a run gives the same list every time.
    flagged.sort_by(|a, b| b.at_stake_cents.cmp(&a.at_stake_cents).then(a.bill_id.cmp(&b.bill_id)));
    let count = flagged.len();
    flagged.truncate(MAX_LISTED);
    Ok(Report {
        format: FORMAT,
        period: export.period.clone(),
        bills_reviewed: export.bills.len(),
        flagged: count,
        bills: flagged,
    })
}

fn reasons(bill: &Bill, this: &Figures, earlier: &[Figures], zone: Option<(&str, &str, &Zone)>) -> Vec<Reason> {
    let mut reasons = Vec::new();
    let usual = usual(earlier);
    let per_month = this.per_month();
    let months = i64::from(this.months);
    let water = water_said(this);
    let total = kes(this.total);
    let read_bills = |u: &Usual| format!("{} read bill{}", u.bills, if u.bills == 1 { "" } else { "s" });

    // Use against its own usual: only a read bill says what was used (an estimate is the app's own guess).
    let mut own_high = false;
    let mut own_low = false;
    if let (Some(u), false) = (&usual, this.estimated) {
        let expected = u.total_per_month * months;
        if per_month >= HIGH_FACTOR * u.use_per_month && per_month - u.use_per_month >= HIGH_MIN_M3 && per_month > HIGH_CLEAR * u.highest {
            own_high = true;
            let more = (this.total - expected).max(0);
            reasons.push(Reason {
                kind: "high_use",
                detail: format!(
                    "Used about {} m³ a month in its last {}; this bill is for {water} (KES {total}{}). Check the reading before the text goes out.",
                    one_decimal(u.use_per_month),
                    read_bills(u),
                    more_or_less(more, "more than its usual bill"),
                ),
                at_stake_cents: more,
            });
        } else if per_month < NEAR_ZERO_M3 && u.use_per_month >= ZERO_USUAL_MIN_M3 && bill.active && !u.had_near_zero {
            own_low = true;
            let less = (expected - this.total).max(0);
            reasons.push(Reason {
                kind: "zero_use",
                detail: format!(
                    "Used about {} m³ a month in its last {}, but this bill is for {water} on a connection that is on (KES {total}{}). If the reading is too low, the next bill makes up the difference. Check the meter is working and was read before the text goes out.",
                    one_decimal(u.use_per_month),
                    read_bills(u),
                    more_or_less(less, "less than its usual bill"),
                ),
                at_stake_cents: less,
            });
        } else if per_month >= NEAR_ZERO_M3
            && per_month <= LOW_FACTOR * u.use_per_month
            && u.use_per_month - per_month >= LOW_MIN_M3
            && per_month < LOW_CLEAR * u.lowest
        {
            own_low = true;
            let less = (expected - this.total).max(0);
            reasons.push(Reason {
                kind: "low_use",
                detail: format!(
                    "Used about {} m³ a month in its last {}; this bill is for {water} (KES {total}{}). If the reading is too low, the next bill makes up the difference. Check the reading before the text goes out.",
                    one_decimal(u.use_per_month),
                    read_bills(u),
                    more_or_less(less, "less than its usual bill"),
                ),
                at_stake_cents: less,
            });
        }
    }

    // A first bill: the opening reading it was measured from is the usual mistake.
    let first = earlier.is_empty();
    let mut first_large = false;
    if let (true, Some((name, _, z))) = (first, zone) {
        let expected = z.total_per_month * months;
        if this.total >= TOTAL_FACTOR * expected && this.total - expected >= TOTAL_MIN_CENTS {
            first_large = true;
            reasons.push(Reason {
                kind: "first_bill_large",
                detail: format!(
                    "First bill on this connection: KES {total} for {water}, measured from the opening reading {}. Comparable customers in {name} were billed about KES {} {}this month. Check the opening reading before the text goes out.",
                    show(reading(&bill.previous_reading).unwrap_or(0)),
                    kes_about(expected),
                    if months > 1 { format!("for {months} months ") } else { String::new() },
                ),
                at_stake_cents: this.total - expected,
            });
        }
    }

    // Against the zone: the only comparison for a customer with no history of its own; beside its own otherwise.
    if let (Some((name, category, z)), false) = (zone, this.estimated) {
        let expected = z.total_per_month * months;
        let compared = format!(
            "The {} other {} connections read in {name} this month used about {} m³ a month",
            z.bills - 1,
            category.to_lowercase(),
            one_decimal(z.use_per_month)
        );
        let alone = if usual.is_none() {
            " It has no history of its own to compare with."
        } else {
            ""
        };
        if per_month >= ZONE_HIGH_FACTOR * z.use_per_month
            && per_month - z.use_per_month >= ZONE_HIGH_MIN_M3
            && (usual.is_none() || own_high)
            && !first_large
        {
            let more = (this.total - expected).max(0);
            reasons.push(Reason {
                kind: "zone_high",
                detail: format!(
                    "{compared}; this bill is for {water} (KES {total}{}).{alone} Check the reading before the text goes out.",
                    more_or_less(more, "more than their typical bill")
                ),
                at_stake_cents: more,
            });
        } else if per_month <= ZONE_LOW_FACTOR * z.use_per_month
            && z.use_per_month - per_month >= ZONE_LOW_MIN_M3
            && bill.active
            && (usual.is_none() || own_low)
        {
            let less = (expected - this.total).max(0);
            reasons.push(Reason {
                kind: "zone_low",
                detail: format!(
                    "{compared}; this bill is for {water} (KES {total}{}).{alone} If the reading is too low, the next bill makes up the difference. Check the reading before the text goes out.",
                    more_or_less(less, "less than their typical bill")
                ),
                at_stake_cents: less,
            });
        }
    }

    // A run of estimates: what one actual reading will settle.
    if this.estimated {
        let run: Vec<&Figures> = earlier.iter().rev().take_while(|b| b.estimated).collect();
        let count = run.len() + 1;
        if count >= ESTIMATES_RUN {
            let since = run.last().map_or(this.period, |b| b.period);
            let billed = this.total + run.iter().map(|b| b.total).sum::<i64>();
            let last_read = earlier.iter().rev().find(|b| !b.estimated).map(|b| b.period);
            reasons.push(Reason {
                kind: "estimates_in_a_row",
                detail: format!(
                    "The last {count} bills ({}) were all estimated: KES {} billed {}. The next actual reading settles the difference in one bill. Check why the meter could not be read, so it is read next month.",
                    span(since, this.period),
                    kes(billed),
                    last_read.map_or_else(
                        || "and none of its bills so far was on an actual reading".to_owned(),
                        |p| format!("since its last actual reading, for {}", month(p))
                    ),
                ),
                at_stake_cents: billed,
            });
        }
    }

    // The total, when the water does not explain it.
    if let (Some(u), false) = (&usual, own_high) {
        let expected = u.total_per_month * months;
        if per_month <= TOTAL_WATER_FACTOR * u.use_per_month
            && this.total >= TOTAL_FACTOR * expected
            && this.total - expected >= TOTAL_MIN_CENTS
        {
            reasons.push(Reason {
                kind: "total_jump",
                detail: format!(
                    "Its last {} came to about KES {} a month; this bill is KES {total} for {water} (it used about {} m³ a month in those bills). Check the tariff and charges on this bill before the text goes out.",
                    read_bills(u),
                    kes_about(u.total_per_month),
                    one_decimal(u.use_per_month),
                ),
                at_stake_cents: this.total - expected,
            });
        }
    }

    reasons.sort_by_key(|r| std::cmp::Reverse(r.at_stake_cents));
    reasons
}

/// The customer's usual from its latest read bills (estimates are the app's guesses, not what was used).
fn usual(earlier: &[Figures]) -> Option<Usual> {
    let read: Vec<&Figures> = earlier.iter().rev().filter(|b| !b.estimated).take(USUAL_FROM).collect();
    if read.len() < USUAL_MIN {
        return None;
    }
    let uses: Vec<f64> = read.iter().map(|b| b.per_month()).collect();
    let totals: Vec<i64> = read.iter().map(|b| b.total_per_month()).collect();
    Some(Usual {
        bills: read.len(),
        use_per_month: median(&uses),
        highest: uses.iter().copied().fold(f64::MIN, f64::max),
        lowest: uses.iter().copied().fold(f64::MAX, f64::min),
        total_per_month: median_cents(&totals),
        had_near_zero: uses.iter().any(|&u| u < NEAR_ZERO_M3),
    })
}

fn parse<'a>(bill: &'a Bill, period: &'a str) -> Result<(Figures<'a>, Vec<Figures<'a>>), Invalid> {
    let bad = |what: String| Invalid(format!("bill {}: {what}", bill.bill_id));
    let water = |text: &str| reading(text).ok_or_else(|| bad(format!("{text:?} is not an amount of water")));
    let figures = |period: &'a str, months: u32, consumption: &str, total: i64, estimated: bool| -> Result<Figures<'a>, Invalid> {
        if months == 0 {
            return Err(bad("months must be at least 1".to_owned()));
        }
        if total < 0 {
            return Err(bad("a total below zero".to_owned()));
        }
        Ok(Figures {
            period,
            months,
            water: water(consumption)?,
            total,
            estimated,
        })
    };
    reading(&bill.previous_reading).ok_or_else(|| bad(format!("{:?} is not a reading", bill.previous_reading)))?;
    let this = figures("", bill.months, &bill.consumption, bill.total_cents, bill.estimated)?;
    let mut earlier = Vec::with_capacity(bill.earlier.len());
    let mut last: Option<&str> = None;
    for e in &bill.earlier {
        if !is_month(&e.period) || e.period.as_str() >= period || last.is_some_and(|l| l > e.period.as_str()) {
            return Err(bad(format!(
                "earlier bill period {:?} is not a month before {period}, oldest first",
                e.period
            )));
        }
        last = Some(&e.period);
        earlier.push(figures(&e.period, e.months, &e.consumption, e.total_cents, e.estimated)?);
    }
    Ok((Figures { period, ..this }, earlier))
}

fn is_month(period: &str) -> bool {
    let b = period.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && &period[8..] == "01"
        && b.iter().enumerate().all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
        && matches!(period[5..7].parse::<u32>(), Ok(1..=12))
}

/// "41 m³", or "41 m³ over 2 months (about 20.5 a month)".
fn water_said(bill: &Figures) -> String {
    if bill.months == 1 {
        format!("{} m³", show(bill.water))
    } else {
        format!(
            "{} m³ over {} months (about {} a month)",
            show(bill.water),
            bill.months,
            one_decimal(bill.per_month())
        )
    }
}

/// ", about KES 6,700 more than its usual bill", or nothing when the difference is under a shilling.
fn more_or_less(cents: i64, than: &str) -> String {
    if cents < 100 {
        return String::new();
    }
    format!(", about KES {} {than}", kes_about(cents))
}

fn median(values: &[f64]) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let middle = sorted.len() / 2;
    if sorted.len() % 2 == 1 {
        sorted[middle]
    } else {
        (sorted[middle - 1] + sorted[middle]) / 2.0
    }
}

fn median_cents(values: &[i64]) -> i64 {
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    let middle = sorted.len() / 2;
    if sorted.len() % 2 == 1 {
        sorted[middle]
    } else {
        (sorted[middle - 1] + sorted[middle]) / 2
    }
}

/// A stored decimal ("41.0000") as whole ten-thousandths.
fn reading(text: &str) -> Option<i64> {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    // More than twelve whole digits is no meter's reading, and would overflow below.
    if whole.is_empty() || whole.len() > 12 || fraction.len() > 4 || !whole.bytes().chain(fraction.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(whole.parse::<i64>().ok()? * 10_000 + format!("{fraction:0<4}").parse::<i64>().ok()?)
}

/// Ten-thousandths as the figure, without trailing zeros: "41", "12.35".
fn show(ten_thousandths: i64) -> String {
    let text = format!("{}.{:04}", ten_thousandths / 10_000, ten_thousandths % 10_000);
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn one_decimal(value: f64) -> String {
    let text = format!("{value:.1}");
    text.strip_suffix(".0").map(str::to_owned).unwrap_or(text)
}

/// An exact amount: "7,995", or "7,995.50" when it has cents.
pub fn kes(cents: i64) -> String {
    let whole = thousands(cents / 100);
    match cents % 100 {
        0 => whole,
        c => format!("{whole}.{c:02}"),
    }
}

/// A rough amount, to the shilling: "6,755".
fn kes_about(cents: i64) -> String {
    thousands((cents + 50) / 100)
}

fn thousands(n: i64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// "August to October 2026", "December 2025 to February 2026".
fn span(from: &str, to: &str) -> String {
    if from[..4] == to[..4] {
        format!("{} to {}", month(from).split(' ').next().unwrap_or(""), month(to))
    } else {
        format!("{} to {}", month(from), month(to))
    }
}

fn month(period: &str) -> String {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let year = period.get(..4).unwrap_or(period);
    let index = period
        .get(5..7)
        .and_then(|m| m.parse::<usize>().ok())
        .filter(|m| (1..=12).contains(m));
    index.map_or_else(|| period.to_owned(), |m| format!("{} {year}", MONTHS[m - 1]))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PERIOD: &str = "2026-10-01";

    /// A read bill a month: m³ and KES (whole shillings).
    fn read(period: &str, m3: u32, kes: i64) -> Earlier {
        Earlier {
            period: period.to_owned(),
            months: 1,
            consumption: format!("{m3}.0000"),
            total_cents: kes * 100,
            estimated: false,
        }
    }

    fn estimate(period: &str, m3: u32, kes: i64) -> Earlier {
        Earlier {
            estimated: true,
            ..read(period, m3, kes)
        }
    }

    /// Six ordinary months at about `m3` a month, KES 150 a m³ (April to September).
    fn usual_history(m3: u32) -> Vec<Earlier> {
        let months = ["2026-04-01", "2026-05-01", "2026-06-01", "2026-07-01", "2026-08-01", "2026-09-01"];
        let wobble = [0i64, 1, -1, 0, 1, -1];
        months
            .iter()
            .zip(wobble)
            .map(|(p, w)| {
                let used = (i64::from(m3) + w).max(0) as u32;
                read(p, used, i64::from(used) * 150)
            })
            .collect()
    }

    fn bill(id: u64, m3: &str, kes: i64, earlier: Vec<Earlier>) -> Bill {
        Bill {
            bill_id: id,
            connection_id: id + 1000,
            zone: None,
            category: Some("DOMESTIC".to_owned()),
            active: true,
            months: 1,
            previous_reading: "100.0000".to_owned(),
            consumption: m3.to_owned(),
            total_cents: kes * 100,
            estimated: false,
            earlier,
        }
    }

    fn in_zone(mut b: Bill) -> Bill {
        b.zone = Some("Zone A".to_owned());
        b
    }

    /// Twelve ordinary customers in Zone A this month, 12 m³ and KES 1,800 each, ids 900 on.
    fn neighbours() -> Vec<Bill> {
        (0..12)
            .map(|i| in_zone(bill(900 + i, "12.0000", 1_800, usual_history(12))))
            .collect()
    }

    fn run(bills: Vec<Bill>) -> Report {
        review(&Export {
            format: 1,
            period: PERIOD.to_owned(),
            bills,
        })
        .expect("a good export")
    }

    fn kinds(report: &Report, id: u64) -> Vec<&'static str> {
        report
            .bills
            .iter()
            .find(|b| b.bill_id == id)
            .map(|b| b.reasons.iter().map(|r| r.kind).collect())
            .unwrap_or_default()
    }

    #[test]
    fn a_reading_far_above_the_customers_usual_is_high_use_with_the_money_and_a_check() {
        let report = run(vec![bill(1, "41.0000", 7_995, usual_history(8))]);
        assert_eq!(kinds(&report, 1), vec!["high_use"]);
        let flagged = &report.bills[0];
        // Its usual bill: the median of 1,050 1,200 1,200 1,200 1,350 1,350 a month = 1,200.
        assert_eq!(flagged.at_stake_cents, 799_500 - 120_000);
        assert_eq!(
            flagged.reasons[0].detail,
            "Used about 8 m³ a month in its last 6 read bills; this bill is for 41 m³ (KES 7,995, about KES 6,795 more than its usual bill). Check the reading before the text goes out."
        );
    }

    #[test]
    fn a_customer_whose_use_already_swung_that_high_is_not_flagged_for_doing_it_again() {
        let mut history = usual_history(8);
        history[2] = read("2026-06-01", 20, 3_000);
        let report = run(vec![bill(1, "18.0000", 2_700, history)]);
        assert!(report.bills.is_empty(), "{:?}", report.bills);
    }

    #[test]
    fn a_bill_just_above_the_customers_own_highest_is_its_range_not_a_misread() {
        // Measured on the dev data: 3.3, 18.3, 4.7, then 18.6 m³ was flagged by "above every bill" alone.
        let mut history = vec![
            read("2026-07-01", 3, 512),
            read("2026-08-01", 18, 3_776),
            read("2026-09-01", 5, 791),
        ];
        history[1].consumption = "18.3400".to_owned();
        assert!(run(vec![bill(1, "18.6000", 3_827, history)]).bills.is_empty());
    }

    #[test]
    fn a_small_rise_on_a_small_user_is_not_high_use() {
        // 2 → 5 m³ is more than double, but only 3 m³ more: not worth a check.
        let report = run(vec![bill(1, "5.0000", 750, usual_history(2))]);
        assert!(report.bills.is_empty());
    }

    #[test]
    fn a_two_month_bill_is_compared_a_month_at_a_time() {
        // 20 m³ over two months is 10 a month: ordinary for a 10 m³ customer, not "high".
        let mut b = bill(1, "20.0000", 3_000, usual_history(10));
        b.months = 2;
        assert!(run(vec![b]).bills.is_empty());
        // 60 m³ over two months is 30 a month: high, and said as such.
        let mut b = bill(1, "60.0000", 9_000, usual_history(10));
        b.months = 2;
        let report = run(vec![b]);
        assert_eq!(kinds(&report, 1), vec!["high_use"]);
        assert!(
            report.bills[0].reasons[0]
                .detail
                .contains("this bill is for 60 m³ over 2 months (about 30 a month)")
        );
        // The usual for two months is twice a month's: 9,000 - 2 × 1,500.
        assert_eq!(report.bills[0].at_stake_cents, 600_000);
    }

    #[test]
    fn estimates_do_not_count_as_what_a_customer_usually_uses() {
        // Two read bills and four estimates: too little real history to call anything usual.
        let history = vec![
            read("2026-04-01", 8, 1_200),
            read("2026-05-01", 8, 1_200),
            estimate("2026-06-01", 8, 1_200),
            estimate("2026-07-01", 8, 1_200),
            estimate("2026-08-01", 8, 1_200),
            read("2026-09-01", 8, 1_200),
        ];
        assert_eq!(kinds(&run(vec![bill(1, "41.0000", 6_150, history)]), 1), vec!["high_use"]);
        let history = vec![
            read("2026-04-01", 8, 1_200),
            estimate("2026-05-01", 8, 1_200),
            read("2026-09-01", 8, 1_200),
        ];
        assert!(run(vec![bill(1, "41.0000", 6_150, history)]).bills.is_empty());
    }

    #[test]
    fn a_reading_far_below_usual_is_low_use_and_says_the_next_bill_makes_it_up() {
        let report = run(vec![bill(1, "3.0000", 450, usual_history(14))]);
        assert_eq!(kinds(&report, 1), vec!["low_use"]);
        assert_eq!(report.bills[0].at_stake_cents, 14 * 15_000 - 45_000);
        assert_eq!(
            report.bills[0].reasons[0].detail,
            "Used about 14 m³ a month in its last 6 read bills; this bill is for 3 m³ (KES 450, about KES 1,650 less than its usual bill). If the reading is too low, the next bill makes up the difference. Check the reading before the text goes out."
        );
    }

    #[test]
    fn a_customer_who_used_that_little_before_is_not_low_use() {
        let mut history = usual_history(14);
        history[1] = read("2026-05-01", 2, 300);
        assert!(run(vec![bill(1, "3.0000", 450, history)]).bills.is_empty());
    }

    #[test]
    fn zero_on_a_connection_that_is_on_is_zero_use() {
        let report = run(vec![bill(1, "0.0000", 0, usual_history(9))]);
        assert_eq!(kinds(&report, 1), vec!["zero_use"]);
        assert!(
            report.bills[0].reasons[0]
                .detail
                .starts_with("Used about 9 m³ a month in its last 6 read bills, but this bill is for 0 m³ on a connection that is on")
        );
        assert_eq!(report.bills[0].at_stake_cents, 9 * 15_000);
    }

    #[test]
    fn zero_is_not_flagged_on_a_disconnected_connection_nor_where_zero_was_usual_before() {
        let mut off = bill(1, "0.0000", 0, usual_history(9));
        off.active = false;
        assert!(run(vec![off]).bills.is_empty());
        let mut history = usual_history(9);
        history[3] = read("2026-07-01", 0, 0);
        assert!(run(vec![bill(1, "0.0000", 0, history)]).bills.is_empty());
        // Nor on a customer who uses next to nothing anyway.
        assert!(run(vec![bill(1, "0.0000", 0, usual_history(2))]).bills.is_empty());
    }

    #[test]
    fn a_new_customer_far_above_its_zone_is_zone_high() {
        let mut bills = neighbours();
        let mut b = in_zone(bill(1, "60.0000", 9_000, vec![read("2026-09-01", 50, 7_500)]));
        b.previous_reading = "40.0000".to_owned();
        bills.push(b);
        let report = run(bills);
        assert_eq!(kinds(&report, 1), vec!["zone_high"]);
        assert_eq!(
            report.bills[0].reasons[0].detail,
            "The 12 other domestic connections read in Zone A this month used about 12 m³ a month; this bill is for 60 m³ (KES 9,000, about KES 7,200 more than their typical bill). It has no history of its own to compare with. Check the reading before the text goes out."
        );
        assert_eq!(report.bills.len(), 1, "the neighbours are ordinary");
    }

    #[test]
    fn a_customer_who_always_uses_a_lot_is_not_flagged_against_its_zone() {
        let mut bills = neighbours();
        bills.push(in_zone(bill(1, "60.0000", 9_000, usual_history(58))));
        assert!(run(bills).bills.is_empty());
    }

    #[test]
    fn the_zone_is_said_beside_high_use_when_both_agree() {
        let mut bills = neighbours();
        bills.push(in_zone(bill(1, "60.0000", 9_000, usual_history(12))));
        let report = run(bills);
        let mut got = kinds(&report, 1);
        got.sort_unstable();
        assert_eq!(got, vec!["high_use", "zone_high"]);
    }

    #[test]
    fn a_zone_is_compared_only_with_enough_read_bills_of_the_same_category() {
        let mut bills: Vec<Bill> = neighbours().into_iter().take(9).collect();
        bills.push(in_zone(bill(1, "60.0000", 9_000, vec![])));
        assert!(run(bills).bills.is_empty(), "nine neighbours are too few");
        let mut bills: Vec<Bill> = neighbours().into_iter().take(10).collect();
        bills.push(in_zone(bill(1, "60.0000", 9_000, vec![])));
        assert_eq!(kinds(&run(bills), 1), vec!["first_bill_large"], "ten are enough");
        let mut bills = neighbours();
        let mut b = in_zone(bill(1, "60.0000", 9_000, vec![read("2026-09-01", 50, 7_500)]));
        b.category = Some("COMMERCIAL".to_owned());
        bills.push(b);
        assert!(
            run(bills).bills.is_empty(),
            "a commercial connection is not compared with domestic ones"
        );
    }

    #[test]
    fn a_new_customer_with_almost_nothing_against_its_zone_is_zone_low() {
        let mut bills = neighbours();
        bills.push(in_zone(bill(1, "0.5000", 200, vec![])));
        let report = run(bills);
        // A first bill: zone_low, and not first_bill_large (it is small).
        assert_eq!(kinds(&report, 1), vec!["zone_low"]);
        assert!(
            report.bills[0].reasons[0]
                .detail
                .contains("If the reading is too low, the next bill makes up the difference.")
        );
    }

    #[test]
    fn a_large_first_bill_names_the_opening_reading() {
        let mut bills = neighbours();
        let mut b = in_zone(bill(1, "62.0000", 9_400, vec![]));
        b.previous_reading = "1234.5000".to_owned();
        bills.push(b);
        let report = run(bills);
        // Not zone_high as well: the same story, told once.
        assert_eq!(kinds(&report, 1), vec!["first_bill_large"]);
        assert_eq!(
            report.bills[0].reasons[0].detail,
            "First bill on this connection: KES 9,400 for 62 m³, measured from the opening reading 1234.5. Comparable customers in Zone A were billed about KES 1,800 this month. Check the opening reading before the text goes out."
        );
        assert_eq!(report.bills[0].at_stake_cents, 940_000 - 180_000);
    }

    #[test]
    fn one_estimate_is_routine_but_a_run_of_them_is_flagged_with_what_they_billed() {
        let mut one = bill(1, "8.0000", 1_200, usual_history(8));
        one.estimated = true;
        assert!(run(vec![one]).bills.is_empty());

        let mut history = usual_history(8);
        history[4] = estimate("2026-08-01", 8, 1_200);
        history[5] = estimate("2026-09-01", 8, 1_200);
        let mut third = bill(1, "8.0000", 1_200, history);
        third.estimated = true;
        let report = run(vec![third]);
        assert_eq!(kinds(&report, 1), vec!["estimates_in_a_row"]);
        assert_eq!(report.bills[0].at_stake_cents, 360_000);
        assert_eq!(
            report.bills[0].reasons[0].detail,
            "The last 3 bills (August to October 2026) were all estimated: KES 3,600 billed since its last actual reading, for July 2026. The next actual reading settles the difference in one bill. Check why the meter could not be read, so it is read next month."
        );
    }

    #[test]
    fn a_run_of_estimates_with_no_actual_reading_ever_says_so() {
        let mut b = bill(1, "8.0000", 1_200, vec![estimate("2026-12-01", 8, 1_200)]);
        b.earlier[0].period = "2025-12-01".to_owned();
        b.estimated = true;
        let report = run(vec![b]);
        assert!(
            report.bills[0].reasons[0]
                .detail
                .starts_with("The last 2 bills (December 2025 to October 2026) were all estimated: KES 2,400 billed and none of its bills so far was on an actual reading.")
        );
    }

    #[test]
    fn a_total_far_above_usual_that_the_water_does_not_explain_is_total_jump() {
        // Ordinary water (8 m³), but KES 4,800: a wrong tariff, a minimum charge, a fee.
        let report = run(vec![bill(1, "8.0000", 4_800, usual_history(8))]);
        assert_eq!(kinds(&report, 1), vec!["total_jump"]);
        assert_eq!(report.bills[0].at_stake_cents, 480_000 - 120_000);
        assert_eq!(
            report.bills[0].reasons[0].detail,
            "Its last 6 read bills came to about KES 1,200 a month; this bill is KES 4,800 for 8 m³ (it used about 8 m³ a month in those bills). Check the tariff and charges on this bill before the text goes out."
        );
        // When the water explains it, high_use says so and total_jump does not repeat it.
        assert_eq!(kinds(&run(vec![bill(1, "41.0000", 7_995, usual_history(8))]), 1), vec!["high_use"]);
        // A small rise in money is not a jump: KES 2,100 against 1,200 is under KES 1,000 more.
        assert!(run(vec![bill(1, "8.0000", 2_100, usual_history(8))]).bills.is_empty());
    }

    #[test]
    fn ordinary_bills_are_left_alone() {
        let report = run(neighbours());
        assert_eq!(report.bills_reviewed, 12);
        assert_eq!(report.flagged, 0);
        assert!(report.bills.is_empty());
    }

    #[test]
    fn bills_come_most_money_first_capped_with_the_full_count_kept() {
        let mut bills = vec![
            bill(1, "8.0000", 4_800, usual_history(8)),  // total_jump: 3,600
            bill(2, "41.0000", 7_995, usual_history(8)), // high_use: 6,795
            bill(3, "3.0000", 450, usual_history(14)),   // low_use: 1,650
            bill(4, "41.0000", 7_995, usual_history(8)), // the same as 2: bill order breaks the tie
        ];
        let report = run(std::mem::take(&mut bills));
        let order: Vec<u64> = report.bills.iter().map(|b| b.bill_id).collect();
        assert_eq!(order, vec![2, 4, 1, 3]);

        let many: Vec<Bill> = (0..(MAX_LISTED as u64 + 7))
            .map(|i| bill(i, "41.0000", 7_995, usual_history(8)))
            .collect();
        let report = run(many);
        assert_eq!(report.flagged, MAX_LISTED + 7);
        assert_eq!(report.bills.len(), MAX_LISTED);
    }

    #[test]
    fn a_bill_with_several_reasons_is_ranked_by_the_largest() {
        let mut bills = neighbours();
        bills.push(in_zone(bill(1, "60.0000", 9_000, usual_history(12))));
        let report = run(bills);
        let flagged = &report.bills[0];
        assert_eq!(
            flagged.at_stake_cents,
            flagged.reasons.iter().map(|r| r.at_stake_cents).max().unwrap()
        );
        assert!(flagged.reasons.windows(2).all(|w| w[0].at_stake_cents >= w[1].at_stake_cents));
    }

    #[test]
    fn every_finding_asks_for_a_check() {
        let mut bills = neighbours();
        bills.push(bill(1, "41.0000", 7_995, usual_history(8)));
        bills.push(bill(2, "3.0000", 450, usual_history(14)));
        bills.push(bill(3, "0.0000", 0, usual_history(9)));
        bills.push(bill(4, "8.0000", 4_800, usual_history(8)));
        bills.push(in_zone(bill(5, "62.0000", 9_400, vec![])));
        let report = run(bills);
        for b in &report.bills {
            for r in &b.reasons {
                assert!(r.detail.contains("Check "), "{}", r.detail);
            }
        }
    }

    #[test]
    fn bad_exports_are_refused() {
        let export = |period: &str, bills: Vec<Bill>| Export {
            format: 1,
            period: period.to_owned(),
            bills,
        };
        assert!(
            review(&Export {
                format: 2,
                ..export(PERIOD, vec![])
            })
            .is_err()
        );
        assert!(review(&export("2026-10-15", vec![])).is_err());
        assert!(review(&export("2026-13-01", vec![])).is_err());
        assert!(
            review(&export(
                PERIOD,
                vec![bill(1, "8.0000", 1_200, vec![]), bill(1, "8.0000", 1_200, vec![])]
            ))
            .is_err()
        );
        assert!(review(&export(PERIOD, vec![bill(1, "8.00000", 1_200, vec![])])).is_err());
        assert!(review(&export(PERIOD, vec![bill(1, "-8", 1_200, vec![])])).is_err());
        assert!(review(&export(PERIOD, vec![bill(1, "8", -1, vec![])])).is_err());
        let mut zero_months = bill(1, "8", 1_200, vec![]);
        zero_months.months = 0;
        assert!(review(&export(PERIOD, vec![zero_months])).is_err());
        // Earlier bills must be earlier, oldest first.
        assert!(review(&export(PERIOD, vec![bill(1, "8", 1_200, vec![read(PERIOD, 8, 1_200)])])).is_err());
        assert!(
            review(&export(
                PERIOD,
                vec![bill(
                    1,
                    "8",
                    1_200,
                    vec![read("2026-09-01", 8, 1_200), read("2026-08-01", 8, 1_200)]
                )]
            ))
            .is_err()
        );
    }

    #[test]
    fn money_is_written_with_thousands_and_cents_only_when_there_are_some() {
        assert_eq!(kes(799_500), "7,995");
        assert_eq!(kes(799_550), "7,995.50");
        assert_eq!(kes(123_456_789), "1,234,567.89");
        assert_eq!(kes(5), "0.05");
        assert_eq!(kes_about(679_549), "6,795");
        assert_eq!(kes_about(679_550), "6,796");
        assert_eq!(show(410_000), "41");
        assert_eq!(show(123_500), "12.35");
    }
}
