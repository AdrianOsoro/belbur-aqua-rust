//! Staff actions worth a look. Reads what staff did through the app over a recent window (reading corrections,
//! credits, write-offs, refunds, payment reversals and moves, and how much other work each person did) and lists
//! patterns an administrator may want to look at, each with the reasons in plain English and the money involved:
//!
//! - **many downward corrections**: one person lowered far more meter readings than their colleagues, for the
//!   amount of work each did in the app;
//! - **many credits**: the same for credits and write-offs taken off customers' accounts;
//! - **just under the approval limit**: write-offs, refunds and reversals bunched just below the amount that needs
//!   the other administrator's approval, against the bands either side of it;
//! - **split under the approval limit**: one customer's write-off or refund made in parts within a week, each part
//!   under the limit but together at or over it (for two customers or more);
//! - **month-end credits**: credits and write-offs bunched in the last days of the month, against the calendar and
//!   colleagues;
//! - **quick reversals**: payments reversed or moved by the person who recorded them, soon after, far more often
//!   than colleagues;
//! - **after hours**: a large share of a person's money-lowering actions made at night (Nairobi time).
//!
//! It is deliberately cautious. A handful of events means little, so every pattern needs a minimum count; a rate is
//! compared with colleagues in the same role (and says nothing without enough of their work to compare with); and
//! a pattern must be well beyond what chance would give (a Poisson tail below [`CHANCE`]). Findings say "worth a
//! look", never that anyone did wrong: there is often an innocent reason (one person handles corrections by
//! arrangement, month-end tidying), and each finding says so.
//!
//! Staff are user ids and roles only, customers their customer numbers: no names, emails or phone numbers. It reads
//! an export and writes a report; it never touches the database.

use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, HashMap, HashSet};

pub const FORMAT: u32 = 1;

/// Fewest events of one kind by one person before a rate is compared at all (corrections, credits).
const MIN_EVENTS: usize = 10;
/// Fewest things done in the app by colleagues in the same role before their rate is a baseline.
const MIN_PEER_WORK: u64 = 100;
/// A rate must be at least this many times the baseline...
const RATE_FACTOR: f64 = 3.0;
/// ...and that many events or more must have a chance below this, were the person working like the baseline.
pub const CHANCE: f64 = 0.001;

/// Just under the approval limit: the band below the limit (a tenth of it), the fewest actions in it, and how many
/// times the busier of the two neighbouring bands (the tenth below it, the tenth from the limit up) it must hold.
const BAND_TENTHS: i64 = 1;
const MIN_UNDER: usize = 5;
const UNDER_FACTOR: usize = 3;
/// Split under the limit: parts of one customer's write-off or refund within this many days, for this many
/// customers or more.
const SPLIT_DAYS: i64 = 7;
const MIN_SPLIT_CUSTOMERS: usize = 2;

/// Month end: the last days of a month, and the fewest credits in them.
const MONTH_END_DAYS: u32 = 3;
const MIN_MONTH_END: usize = 8;
/// Colleagues' credits needed before their month-end share is a baseline (else the calendar's alone).
const MIN_PEER_CREDITS: usize = 10;

/// Quick reversals: within this many hours of recording, at least this many; colleagues' payments recorded
/// needed as a baseline.
const QUICK_HOURS: i64 = 72;
const MIN_QUICK: usize = 5;
const MIN_PEER_PAYMENTS: u64 = 100;

/// Night, Nairobi time: from 21:00 to before 06:00. At least this many money-lowering actions at night, making up
/// at least this share of the person's; with enough of colleagues' actions to compare, also this many times theirs.
const NIGHT_FROM: u32 = 21;
const NIGHT_TO: u32 = 6;
const MIN_NIGHT: usize = 5;
const NIGHT_SHARE: f64 = 0.25;
const MIN_PEER_ACTIONS: usize = 10;

pub const KINDS: [&str; 7] = [
    "many_downward_corrections",
    "many_credits",
    "just_under_threshold",
    "split_under_threshold",
    "month_end_credits",
    "quick_reversals",
    "after_hours",
];

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Export {
    pub format: u32,
    /// The window, Nairobi dates, both included ("2026-09-04", "2026-12-02").
    pub from: String,
    pub to: String,
    /// Write-offs, refunds, reversals and moves of at least this much wait for another administrator's approval;
    /// none: no limit (0 in the app's settings).
    #[serde(default)]
    pub approval_threshold_cents: Option<i64>,
    pub staff: Vec<Staff>,
    pub corrections: Vec<Correction>,
    pub adjustments: Vec<Adjustment>,
    pub reversals: Vec<Reversal>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Staff {
    pub user_id: u64,
    /// "ADMIN" or "METER_AGENT": colleagues are those in the same role.
    pub role: String,
    pub active: bool,
    /// What else they did in the window: the denominator of every rate.
    pub work: Work,
}

/// Things a person did through the app in the window, by kind.
#[derive(Debug, Deserialize, Serialize, Clone, Copy, Default)]
#[serde(deny_unknown_fields)]
pub struct Work {
    pub readings: u64,
    pub payments: u64,
    pub adjustments: u64,
    pub corrections: u64,
    pub offline_resolved: u64,
    /// Other changes in the activity log (customers, meters, approvals, ...).
    pub logged: u64,
}

impl Work {
    pub fn total(&self) -> u64 {
        self.readings + self.payments + self.adjustments + self.corrections + self.offline_resolved + self.logged
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Correction {
    pub id: u64,
    pub by: u64,
    /// Nairobi wall time, "2026-11-30T22:15:00".
    pub at: String,
    /// "manual" (Reading corrections), "estimate_true_up" or "estimate_replaced" (made by recording a reading;
    /// not counted as anyone's choice).
    pub kind: String,
    /// Readings in ten-thousandths of a m³.
    pub previous: i64,
    pub corrected: i64,
    /// What the bills it changed went up (+) or down (-) by.
    pub bill_change_cents: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Adjustment {
    pub id: u64,
    /// Who made it, or asked for it when another administrator approved it.
    pub by: u64,
    #[serde(default)]
    pub approved_by: Option<u64>,
    pub at: String,
    /// The customer number.
    pub customer: String,
    /// "credit", "write_off", "refund" or "debit".
    pub kind: String,
    pub amount_cents: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reversal {
    pub payment_id: u64,
    /// Who recorded the payment; none for payments recorded automatically (M-Pesa).
    pub recorded_by: Option<u64>,
    pub recorded_at: String,
    /// Who reversed or moved it, or asked for it when another administrator approved it.
    pub by: u64,
    #[serde(default)]
    pub approved_by: Option<u64>,
    pub at: String,
    pub customer: String,
    /// Moved to another customer (a transfer) rather than only reversed.
    pub moved: bool,
    pub amount_cents: i64,
}

#[derive(Debug, Serialize)]
pub struct Finding {
    pub user_id: u64,
    pub kind: &'static str,
    /// What was found, in a sentence.
    pub detail: String,
    /// Why it stands out, and what may explain it, a sentence each.
    pub reasons: Vec<String>,
    /// The money involved, in cents (never negative).
    pub money_cents: i64,
    /// How many actions the finding is about.
    pub events: usize,
    pub evidence: serde_json::Value,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub format: u32,
    pub from: String,
    pub to: String,
    pub staff_checked: usize,
    pub findings: Vec<Finding>,
}

#[derive(Debug, PartialEq)]
pub struct Invalid(pub String);

/// A Nairobi wall time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct When {
    minutes: i64,
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
}

impl When {
    fn parse(text: &str) -> Option<When> {
        let b = text.as_bytes();
        if b.len() != 19 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' {
            return None;
        }
        let num = |r: std::ops::Range<usize>| -> Option<u32> {
            let s = text.get(r)?;
            if s.bytes().all(|c| c.is_ascii_digit()) {
                s.parse().ok()
            } else {
                None
            }
        };
        let (year, month, day) = (num(0..4)? as i32, num(5..7)?, num(8..10)?);
        let (hour, minute, second) = (num(11..13)?, num(14..16)?, num(17..19)?);
        if !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month) || hour > 23 || minute > 59 || second > 59 {
            return None;
        }
        let minutes = days_from_civil(year, month, day) * 1440 + i64::from(hour * 60 + minute);
        Some(When {
            minutes,
            year,
            month,
            day,
            hour,
            minute,
        })
    }

    fn date(text: &str) -> Option<When> {
        if text.len() != 10 {
            return None;
        }
        When::parse(&format!("{text}T00:00:00"))
    }

    fn night(&self) -> bool {
        self.hour >= NIGHT_FROM || self.hour < NIGHT_TO
    }

    fn month_end(&self) -> bool {
        self.day > days_in_month(self.year, self.month) - MONTH_END_DAYS
    }

    fn long_date(&self) -> String {
        format!("{} {} {}", self.day, MONTHS[self.month as usize - 1], self.year)
    }

    fn clock(&self) -> String {
        format!("{:02}:{:02}", self.hour, self.minute)
    }
}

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

fn leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        2 if leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Days since 1970-01-01 (Howard Hinnant's algorithm).
fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The chance of `k` or more events when `lambda` are expected (Poisson upper tail), summed from `k` upwards in
/// log space so that neither a large `lambda` nor a large `k` overflows.
pub fn poisson_tail(k: usize, lambda: f64) -> f64 {
    if k == 0 {
        return 1.0;
    }
    if lambda <= 0.0 {
        return 0.0;
    }
    let ln_factorial = |n: usize| -> f64 { (1..=n).map(|i| (i as f64).ln()).sum() };
    let mut term = (-lambda + k as f64 * lambda.ln() - ln_factorial(k)).exp();
    let mut sum = 0.0;
    let mut i = k;
    loop {
        sum += term;
        i += 1;
        term *= lambda / i as f64;
        if (i as f64 > lambda && term < sum * 1e-15) || i > k + 100_000 {
            break;
        }
    }
    sum.min(1.0)
}

/// Whether `events` stand out against `expected` (what the baseline would give): at least [`RATE_FACTOR`] times as
/// many, and less likely than [`CHANCE`].
fn stands_out(events: usize, expected: f64) -> bool {
    events as f64 >= RATE_FACTOR * expected && poisson_tail(events, expected) < CHANCE
}

/// "KES 12,340" or "KES 12,340.50".
pub fn kes(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let cents = cents.unsigned_abs();
    let whole = (cents / 100).to_string();
    let mut grouped = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(c);
    }
    match cents % 100 {
        0 => format!("KES {sign}{grouped}"),
        rest => format!("KES {sign}{grouped}.{rest:02}"),
    }
}

/// "1,234".
fn count(n: u64) -> String {
    kes(n as i64 * 100).trim_start_matches("KES ").to_owned()
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", count(n as u64), if n == 1 { one } else { many })
}

/// Per 100, to one decimal ("4.2"); "under 0.1" rather than a misleading 0.0.
fn per_100(events: f64, of: f64) -> String {
    let rate = if of > 0.0 { events * 100.0 / of } else { 0.0 };
    if rate == 0.0 {
        "0".to_owned()
    } else if rate < 0.05 {
        "under 0.1".to_owned()
    } else {
        format!("{rate:.1}")
    }
}

fn colleagues(role: &str) -> &'static str {
    match role {
        "ADMIN" => "the other administrators",
        "METER_AGENT" => "the other meter agents",
        _ => "their colleagues in the same role",
    }
}

struct Checked<'a> {
    export: &'a Export,
    from: When,
    to: When,
    staff: HashMap<u64, &'a Staff>,
    corrections: Vec<(&'a Correction, When)>,
    adjustments: Vec<(&'a Adjustment, When)>,
    reversals: Vec<(&'a Reversal, When, When)>,
}

fn validate(export: &Export) -> Result<Checked<'_>, Invalid> {
    if export.format != FORMAT {
        return Err(Invalid(format!("this reads export format {FORMAT}, not {}", export.format)));
    }
    let bad = |what: String| Err(Invalid(what));
    let (Some(from), Some(to)) = (When::date(&export.from), When::date(&export.to)) else {
        return bad(format!(
            "the window {:?} to {:?} is not two dates (YYYY-MM-DD)",
            export.from, export.to
        ));
    };
    if from > to {
        return bad("the window ends before it starts".to_owned());
    }
    if let Some(t) = export.approval_threshold_cents
        && t <= 0
    {
        return bad(format!("approval_threshold_cents {t} must be above 0 (leave it out for no limit)"));
    }
    let mut staff = HashMap::new();
    for s in &export.staff {
        if s.role.trim().is_empty() {
            return bad(format!("staff {} has no role", s.user_id));
        }
        if staff.insert(s.user_id, s).is_some() {
            return bad(format!("staff {} is listed twice", s.user_id));
        }
    }
    let known = |id: u64, what: &str| -> Result<(), Invalid> {
        if staff.contains_key(&id) {
            Ok(())
        } else {
            Err(Invalid(format!("{what} names staff {id}, who is not in the staff list")))
        }
    };
    let time = |text: &str, what: &str| -> Result<When, Invalid> {
        When::parse(text).ok_or_else(|| Invalid(format!("{what} has the time {text:?}, not YYYY-MM-DDTHH:MM:SS")))
    };
    let mut corrections = Vec::new();
    for c in &export.corrections {
        let what = format!("correction {}", c.id);
        known(c.by, &what)?;
        if !["manual", "estimate_true_up", "estimate_replaced"].contains(&c.kind.as_str()) {
            return bad(format!("{what} is of an unknown kind {:?}", c.kind));
        }
        if c.previous < 0 || c.corrected < 0 {
            return bad(format!("{what} has a negative reading"));
        }
        corrections.push((c, time(&c.at, &what)?));
    }
    let mut adjustments = Vec::new();
    for a in &export.adjustments {
        let what = format!("adjustment {}", a.id);
        known(a.by, &what)?;
        if let Some(by) = a.approved_by {
            known(by, &what)?;
        }
        if !["credit", "write_off", "refund", "debit"].contains(&a.kind.as_str()) {
            return bad(format!("{what} is of an unknown kind {:?}", a.kind));
        }
        if a.amount_cents <= 0 {
            return bad(format!("{what} is for {} cents; amounts are above 0", a.amount_cents));
        }
        adjustments.push((a, time(&a.at, &what)?));
    }
    let mut reversals = Vec::new();
    for r in &export.reversals {
        let what = format!("reversal of payment {}", r.payment_id);
        known(r.by, &what)?;
        if let Some(by) = r.recorded_by {
            known(by, &what)?;
        }
        if let Some(by) = r.approved_by {
            known(by, &what)?;
        }
        if r.amount_cents <= 0 {
            return bad(format!("{what} is for {} cents; amounts are above 0", r.amount_cents));
        }
        reversals.push((r, time(&r.recorded_at, &what)?, time(&r.at, &what)?));
    }
    Ok(Checked {
        export,
        from,
        to,
        staff,
        corrections,
        adjustments,
        reversals,
    })
}

pub fn check(export: &Export) -> Result<Report, Invalid> {
    let data = validate(export)?;
    let window = format!("between {} and {}", data.from.long_date(), data.to.long_date());
    let mut findings = Vec::new();
    // Each person in a stable order, so the report is the same for the same export.
    let ids: Vec<u64> = data
        .staff
        .keys()
        .copied()
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    for &id in &ids {
        let me = data.staff[&id];
        let peers: Vec<&Staff> = export.staff.iter().filter(|s| s.user_id != id && s.role == me.role).collect();
        let peer_ids: HashSet<u64> = peers.iter().map(|s| s.user_id).collect();
        let peer_work: u64 = peers.iter().map(|s| s.work.total()).sum();
        let ctx = Person {
            data: &data,
            me,
            peer_ids: &peer_ids,
            peer_work,
            window: &window,
        };
        findings.extend(ctx.downward_corrections());
        findings.extend(ctx.many_credits());
        findings.extend(ctx.just_under_threshold());
        findings.extend(ctx.split_under_threshold());
        findings.extend(ctx.month_end_credits());
        findings.extend(ctx.quick_reversals());
        findings.extend(ctx.after_hours());
    }
    // The most money first.
    findings.sort_by(|a, b| {
        b.money_cents
            .cmp(&a.money_cents)
            .then(a.user_id.cmp(&b.user_id))
            .then(a.kind.cmp(b.kind))
    });
    Ok(Report {
        format: FORMAT,
        from: export.from.clone(),
        to: export.to.clone(),
        staff_checked: export.staff.len(),
        findings,
    })
}

struct Person<'a> {
    data: &'a Checked<'a>,
    me: &'a Staff,
    peer_ids: &'a HashSet<u64>,
    peer_work: u64,
    window: &'a str,
}

/// One money-lowering action, for the patterns that look across kinds.
struct Action {
    when: When,
    cents: i64,
    what: &'static str,
}

impl Person<'_> {
    fn id(&self) -> u64 {
        self.me.user_id
    }

    fn finding(
        &self,
        kind: &'static str,
        detail: String,
        reasons: Vec<String>,
        money_cents: i64,
        events: usize,
        evidence: serde_json::Value,
    ) -> Finding {
        Finding {
            user_id: self.id(),
            kind,
            detail,
            reasons,
            money_cents: money_cents.max(0),
            events,
            evidence,
        }
    }

    /// A rate compared with colleagues: their events per thing done (one added, so none is not taken as a rate of
    /// zero), times this person's work. None when colleagues did too little to compare with.
    fn expected_from_peers(&self, peer_events: usize) -> Option<f64> {
        if self.peer_work < MIN_PEER_WORK {
            return None;
        }
        Some((peer_events as f64 + 1.0) / self.peer_work as f64 * self.me.work.total() as f64)
    }

    fn rate_reasons(&self, events: usize, peer_events: usize, noun: &str) -> Vec<String> {
        let work = self.me.work.total();
        vec![
            format!(
                "That is {} {noun} for every 100 things they did in the app ({} in all: readings, payments, adjustments, corrections and other changes), against {} for every 100 by {} ({} in {}).",
                per_100(events as f64, work as f64),
                count(work),
                per_100(peer_events as f64, self.peer_work as f64),
                colleagues(&self.me.role),
                count(peer_events as u64),
                count(self.peer_work),
            ),
            "That is several times their colleagues' rate, more than chance or a busy month would usually give.".to_owned(),
        ]
    }

    fn manual_downward(&self, by: impl Fn(u64) -> bool) -> Vec<&Correction> {
        self.data
            .corrections
            .iter()
            .map(|(c, _)| *c)
            .filter(|c| c.kind == "manual" && c.corrected < c.previous && by(c.by))
            .collect()
    }

    fn downward_corrections(&self) -> Option<Finding> {
        let mine = self.manual_downward(|by| by == self.id());
        if mine.len() < MIN_EVENTS {
            return None;
        }
        let peers = self.manual_downward(|by| self.peer_ids.contains(&by)).len();
        if !stands_out(mine.len(), self.expected_from_peers(peers)?) {
            return None;
        }
        let lowered: i64 = mine.iter().map(|c| (-c.bill_change_cents).max(0)).sum();
        let mut reasons = self.rate_reasons(mine.len(), peers, "corrections lowering a reading");
        reasons.push("Worth a look: check the reasons given on Reading corrections, and a photo or a second reading for the largest. If this person handles reading corrections by arrangement, that alone can explain it.".to_owned());
        Some(self.finding(
            "many_downward_corrections",
            format!(
                "Lowered {} by correcting them {}{}.",
                plural(mine.len(), "meter reading", "meter readings"),
                self.window,
                if lowered > 0 {
                    format!("; the bills went down by {} in all", kes(lowered))
                } else {
                    String::new()
                },
            ),
            reasons,
            lowered,
            mine.len(),
            json!({ "events": mine.len(), "work": self.me.work.total(), "peer_events": peers, "peer_work": self.peer_work,
                    "corrections": mine.iter().map(|c| c.id).collect::<Vec<_>>() }),
        ))
    }

    fn credits(&self, by: impl Fn(u64) -> bool) -> Vec<(&Adjustment, When)> {
        self.data
            .adjustments
            .iter()
            .filter(|(a, _)| (a.kind == "credit" || a.kind == "write_off") && by(a.by))
            .map(|(a, w)| (*a, *w))
            .collect()
    }

    fn many_credits(&self) -> Option<Finding> {
        let mine = self.credits(|by| by == self.id());
        if mine.len() < MIN_EVENTS {
            return None;
        }
        let peers = self.credits(|by| self.peer_ids.contains(&by)).len();
        if !stands_out(mine.len(), self.expected_from_peers(peers)?) {
            return None;
        }
        let total: i64 = mine.iter().map(|(a, _)| a.amount_cents).sum();
        let write_offs: Vec<_> = mine.iter().filter(|(a, _)| a.kind == "write_off").collect();
        let mut reasons = self.rate_reasons(mine.len(), peers, "credits or write-offs");
        reasons.push("Worth a look: check the reasons on the customers' accounts. If this person deals with customer queries and disputes by arrangement, that alone can explain it.".to_owned());
        Some(self.finding(
            "many_credits",
            format!(
                "Gave {} {}: {} off customers' accounts in all{}.",
                plural(mine.len(), "credit or write-off", "credits or write-offs"),
                self.window,
                kes(total),
                if write_offs.is_empty() {
                    String::new()
                } else {
                    format!(
                        ", of which {} for {}",
                        plural(write_offs.len(), "write-off", "write-offs"),
                        kes(write_offs.iter().map(|(a, _)| a.amount_cents).sum())
                    )
                },
            ),
            reasons,
            total,
            mine.len(),
            json!({ "events": mine.len(), "work": self.me.work.total(), "peer_events": peers, "peer_work": self.peer_work,
                    "adjustments": mine.iter().map(|(a, _)| a.id).collect::<Vec<_>>() }),
        ))
    }

    /// Whether anyone else could approve this person's large actions: without another active administrator,
    /// everything goes through at once and a limit means nothing to avoid.
    fn approval_applies(&self) -> Option<i64> {
        let limit = self.data.export.approval_threshold_cents?;
        let other = self
            .data
            .export
            .staff
            .iter()
            .any(|s| s.user_id != self.id() && s.active && s.role == "ADMIN");
        (other && self.me.role == "ADMIN").then_some(limit)
    }

    /// Write-offs, refunds, reversals and moves by this person: the actions the approval limit applies to.
    fn limited_actions(&self) -> Vec<(i64, &'static str, When)> {
        let mut actions: Vec<(i64, &'static str, When)> = self
            .data
            .adjustments
            .iter()
            .filter(|(a, _)| a.by == self.id())
            .filter_map(|(a, w)| match a.kind.as_str() {
                "write_off" => Some((a.amount_cents, "write-off", *w)),
                "refund" => Some((a.amount_cents, "refund", *w)),
                _ => None,
            })
            .collect();
        actions.extend(
            self.data
                .reversals
                .iter()
                .filter(|(r, _, _)| r.by == self.id())
                .map(|(r, _, w)| (r.amount_cents, if r.moved { "payment move" } else { "payment reversal" }, *w)),
        );
        actions
    }

    fn just_under_threshold(&self) -> Option<Finding> {
        let limit = self.approval_applies()?;
        let band = limit * BAND_TENTHS / 10;
        let actions = self.limited_actions();
        let within = |lo: i64, hi: i64| actions.iter().filter(|(a, _, _)| *a >= lo && *a < hi).collect::<Vec<_>>();
        let under = within(limit - band, limit);
        let below = within(limit - 2 * band, limit - band).len();
        let above = within(limit, limit + band).len();
        if under.len() < MIN_UNDER || under.len() < UNDER_FACTOR * below.max(above).max(1) {
            return None;
        }
        let total: i64 = under.iter().map(|(a, _, _)| a).sum();
        let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
        for (_, kind, _) in &under {
            *kinds.entry(kind).or_default() += 1;
        }
        Some(self.finding(
            "just_under_threshold",
            format!(
                "Made {} {} of between {} and {}, just under the {} that needs another administrator's approval: {} in all.",
                plural(under.len(), "write-off, refund or payment reversal", "write-offs, refunds or payment reversals"),
                self.window,
                kes(limit - band),
                kes(limit - 1),
                kes(limit),
                kes(total),
            ),
            vec![
                format!(
                    "Against {} between {} and {}, and {} from {} to {} (which needed approval).",
                    count(below as u64),
                    kes(limit - 2 * band),
                    kes(limit - band),
                    count(above as u64),
                    kes(limit),
                    kes(limit + band),
                ),
                format!(
                    "By kind: {}.",
                    kinds.iter().map(|(k, n)| plural(*n, k, &format!("{k}s"))).collect::<Vec<_>>().join(", ")
                ),
                "Amounts bunched just under a limit can mean the limit is being stepped around, or simply that accounts here are often about that size. Worth a look.".to_owned(),
            ],
            total,
            under.len(),
            json!({ "limit_cents": limit, "under": under.len(), "band_below": below, "band_above": above }),
        ))
    }

    fn split_under_threshold(&self) -> Option<Finding> {
        let limit = self.approval_applies()?;
        // One customer's write-offs (or refunds) by this person, oldest first.
        let mut groups: BTreeMap<(&str, &str), Vec<(When, i64)>> = BTreeMap::new();
        for (a, w) in &self.data.adjustments {
            if a.by == self.id() && (a.kind == "write_off" || a.kind == "refund") && a.amount_cents < limit {
                groups
                    .entry((a.customer.as_str(), a.kind.as_str()))
                    .or_default()
                    .push((*w, a.amount_cents));
            }
        }
        let mut split = Vec::new();
        for ((customer, kind), mut parts) in groups {
            parts.sort();
            // The first run of parts within SPLIT_DAYS of its first that together reach the limit.
            let found = (0..parts.len()).find_map(|i| {
                let run: Vec<(When, i64)> = parts[i..]
                    .iter()
                    .take_while(|(w, _)| w.minutes - parts[i].0.minutes <= SPLIT_DAYS * 1440)
                    .copied()
                    .collect();
                (run.len() >= 2 && run.iter().map(|(_, c)| c).sum::<i64>() >= limit).then_some(run)
            });
            if let Some(run) = found {
                split.push((customer, kind, run));
            }
        }
        if split.len() < MIN_SPLIT_CUSTOMERS {
            return None;
        }
        let total: i64 = split.iter().flat_map(|(_, _, run)| run.iter().map(|(_, c)| c)).sum();
        let events: usize = split.iter().map(|(_, _, run)| run.len()).sum();
        let mut reasons: Vec<String> = split
            .iter()
            .map(|(customer, kind, run)| {
                let what = if *kind == "write_off" { "write-offs" } else { "refunds" };
                format!(
                    "{customer}: {} {what} of {} on {}.",
                    count(run.len() as u64),
                    run.iter().map(|(_, c)| kes(*c)).collect::<Vec<_>>().join(" and "),
                    run.iter().map(|(w, _)| w.long_date()).collect::<Vec<_>>().join(" and "),
                )
            })
            .collect();
        reasons.push("A customer who paid part and had the rest written off later can explain one; parts that together pass the limit are worth a look.".to_owned());
        Some(self.finding(
            "split_under_threshold",
            format!(
                "For {}, wrote off or refunded in parts within {SPLIT_DAYS} days {}, each part under the {} that needs another administrator's approval but together {} or more: {} in all.",
                plural(split.len(), "customer", "customers"),
                self.window,
                kes(limit),
                kes(limit),
                kes(total),
            ),
            reasons,
            total,
            events,
            json!({ "limit_cents": limit, "customers": split.iter().map(|(c, _, _)| *c).collect::<Vec<_>>() }),
        ))
    }

    fn month_end_credits(&self) -> Option<Finding> {
        let mine = self.credits(|by| by == self.id());
        let at_end: Vec<_> = mine.iter().filter(|(_, w)| w.month_end()).collect();
        if at_end.len() < MIN_MONTH_END {
            return None;
        }
        // What the calendar alone would give (3 days in 28 to 31), or colleagues' share if higher.
        let calendar: f64 = mine
            .iter()
            .map(|(_, w)| f64::from(MONTH_END_DAYS) / f64::from(days_in_month(w.year, w.month)))
            .sum();
        let peers = self.credits(|by| self.peer_ids.contains(&by));
        let peers_at_end = peers.iter().filter(|(_, w)| w.month_end()).count();
        let from_peers = (peers.len() >= MIN_PEER_CREDITS).then(|| (peers_at_end as f64 + 1.0) / peers.len() as f64 * mine.len() as f64);
        let expected = calendar.max(from_peers.unwrap_or(0.0));
        if !stands_out(at_end.len(), expected) {
            return None;
        }
        let total: i64 = at_end.iter().map(|(a, _)| a.amount_cents).sum();
        let all: i64 = mine.iter().map(|(a, _)| a.amount_cents).sum();
        let mut reasons = vec!["By the calendar alone, about 1 in 10 would fall in those days.".to_owned()];
        if from_peers.is_some() {
            reasons.push(format!(
                "{} gave {} of their {} then.",
                capitalise(colleagues(&self.me.role)),
                count(peers_at_end as u64),
                plural(peers.len(), "credit or write-off", "credits and write-offs")
            ));
        }
        reasons.push("Month-end tidying before a month is closed can explain some of this. Worth a look.".to_owned());
        Some(self.finding(
            "month_end_credits",
            format!(
                "Gave {} of their {} {} in the last {MONTH_END_DAYS} days of a month: {} of {}.",
                count(at_end.len() as u64),
                plural(mine.len(), "credit or write-off", "credits and write-offs"),
                self.window,
                kes(total),
                kes(all),
            ),
            reasons,
            total,
            at_end.len(),
            json!({ "at_month_end": at_end.len(), "credits": mine.len(), "expected": (expected * 10.0).round() / 10.0,
                    "adjustments": at_end.iter().map(|(a, _)| a.id).collect::<Vec<_>>() }),
        ))
    }

    /// Payments this person reversed or moved within QUICK_HOURS of recording them themselves.
    fn quick(&self, by: impl Fn(u64) -> bool) -> Vec<&Reversal> {
        self.data
            .reversals
            .iter()
            .filter(|(r, recorded, at)| r.recorded_by == Some(r.by) && by(r.by) && at.minutes - recorded.minutes <= QUICK_HOURS * 60)
            .map(|(r, _, _)| *r)
            .collect()
    }

    fn quick_reversals(&self) -> Option<Finding> {
        let mine = self.quick(|by| by == self.id());
        if mine.len() < MIN_QUICK {
            return None;
        }
        let peers = self.quick(|by| self.peer_ids.contains(&by)).len();
        let peer_payments: u64 = self
            .data
            .export
            .staff
            .iter()
            .filter(|s| self.peer_ids.contains(&s.user_id))
            .map(|s| s.work.payments)
            .sum();
        if peer_payments < MIN_PEER_PAYMENTS {
            return None;
        }
        // (At least as many payments as were reversed: one recorded before the window still counts.)
        let recorded = self.me.work.payments.max(mine.len() as u64);
        let expected = (peers as f64 + 1.0) / peer_payments as f64 * recorded as f64;
        if !stands_out(mine.len(), expected) {
            return None;
        }
        let total: i64 = mine.iter().map(|r| r.amount_cents).sum();
        let moved = mine.iter().filter(|r| r.moved).count();
        Some(self.finding(
            "quick_reversals",
            format!(
                "Reversed or moved {} they had recorded themselves {}, each within {} days of recording it: {} in all ({} reversed, {} moved to another customer).",
                plural(mine.len(), "payment", "payments"),
                self.window,
                QUICK_HOURS / 24,
                kes(total),
                count((mine.len() - moved) as u64),
                count(moved as u64),
            ),
            vec![
                format!(
                    "That is {} for every 100 payments they recorded ({} in all), against {} for every 100 by {} ({} of {}).",
                    per_100(mine.len() as f64, recorded as f64),
                    count(recorded),
                    per_100(peers as f64, peer_payments as f64),
                    colleagues(&self.me.role),
                    count(peers as u64),
                    count(peer_payments),
                ),
                "Putting right one's own typing mistakes quickly is normal; a reversed cash payment is worth checking against the receipt book and the cash banked. Worth a look.".to_owned(),
            ],
            total,
            mine.len(),
            json!({ "events": mine.len(), "payments_recorded": recorded, "peer_events": peers, "peer_payments": peer_payments,
                    "payments": mine.iter().map(|r| r.payment_id).collect::<Vec<_>>() }),
        ))
    }

    /// Manual downward corrections, credits, write-offs, refunds, reversals and moves.
    fn money_actions(&self, by: impl Fn(u64) -> bool) -> Vec<Action> {
        let mut actions = Vec::new();
        for (c, w) in &self.data.corrections {
            if c.kind == "manual" && c.corrected < c.previous && by(c.by) {
                actions.push(Action {
                    when: *w,
                    cents: (-c.bill_change_cents).max(0),
                    what: "correction",
                });
            }
        }
        for (a, w) in &self.data.adjustments {
            if a.kind != "debit" && by(a.by) {
                actions.push(Action {
                    when: *w,
                    cents: a.amount_cents,
                    what: "adjustment",
                });
            }
        }
        for (r, _, w) in &self.data.reversals {
            if by(r.by) {
                actions.push(Action {
                    when: *w,
                    cents: r.amount_cents,
                    what: "reversal",
                });
            }
        }
        actions
    }

    fn after_hours(&self) -> Option<Finding> {
        let mine = self.money_actions(|by| by == self.id());
        let night: Vec<&Action> = mine.iter().filter(|a| a.when.night()).collect();
        let share = night.len() as f64 / mine.len().max(1) as f64;
        if night.len() < MIN_NIGHT || share < NIGHT_SHARE {
            return None;
        }
        let peers = self.money_actions(|by| self.peer_ids.contains(&by));
        let peers_night = peers.iter().filter(|a| a.when.night()).count();
        if peers.len() >= MIN_PEER_ACTIONS && share < RATE_FACTOR * (peers_night as f64 + 1.0) / peers.len() as f64 {
            return None;
        }
        let total: i64 = night.iter().map(|a| a.cents).sum();
        let latest = night.iter().map(|a| a.when).max()?;
        let mut what: BTreeMap<&str, usize> = BTreeMap::new();
        for a in &night {
            *what.entry(a.what).or_default() += 1;
        }
        let mut reasons = vec![format!(
            "The latest at {} on {} (Nairobi time). By kind: {}.",
            latest.clock(),
            latest.long_date(),
            what.iter()
                .map(|(k, n)| match *k {
                    "correction" => plural(*n, "reading lowered", "readings lowered"),
                    "adjustment" => plural(*n, "credit, write-off or refund", "credits, write-offs or refunds"),
                    _ => plural(*n, "payment reversed or moved", "payments reversed or moved"),
                })
                .collect::<Vec<_>>()
                .join(", ")
        )];
        if peers.len() >= MIN_PEER_ACTIONS {
            reasons.push(format!(
                "{} made {} of their {} at night.",
                capitalise(colleagues(&self.me.role)),
                count(peers_night as u64),
                count(peers.len() as u64)
            ));
        }
        reasons.push(
            "Working late is not wrong in itself; changes to money made when no one else is in the office are worth a look.".to_owned(),
        );
        Some(self.finding(
            "after_hours",
            format!(
                "Made {} of their {} to money (readings lowered, credits, write-offs, refunds, payments reversed or moved) {} between {}:00 and {:02}:00, Nairobi time: {} in all.",
                count(night.len() as u64),
                plural(mine.len(), "change", "changes"),
                self.window,
                NIGHT_FROM,
                NIGHT_TO,
                kes(total),
            ),
            reasons,
            total,
            night.len(),
            json!({ "at_night": night.len(), "actions": mine.len(), "peer_at_night": peers_night, "peer_actions": peers.len() }),
        ))
    }
}

fn capitalise(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests;
