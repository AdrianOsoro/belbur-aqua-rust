//! A health score for every installed meter (0–100, higher: replace sooner) and the list of meters to replace
//! first, each with its reasons in plain English, for the yearly meter budget.
//!
//! The score adds up points from what the app actually records about a meter (see each constant for why it
//! counts and how much):
//!
//! - **age**: years since the earliest date the app has for the meter. Meters wear and slow with age, but age
//!   alone never puts a meter at the top: at most [`AGE_MAX`] points.
//! - **reported faulty**: the agent reported it broken, stopped or missing on the walk list, or a meter fault job
//!   was raised. The strongest sign there is.
//! - **could not be read**: the dial was unreadable (fogged, dirty) or the meter buried. A fogged dial is a
//!   classic sign of a meter near the end of its life; a buried one less so.
//! - **fell against its zone**: use falling month after month compared with the other meters in its zone (so
//!   a dry or wet month, which moves the whole zone, is not taken for the meter). Meters often run slow as they
//!   wear. The idea is meter-patterns' `fell_behind_zone`, over the whole history rather than the last two months.
//! - **stuck**: the reading has not moved for two readings or more, after the meter had been recording use.
//! - **swapped-digit questions**: the reading screen asked "did you mean …?" for this meter again and again:
//!   a dial that is hard to read.
//! - **jobs**: meter check jobs and billing queries on the connection while this meter has been on it.
//!
//! Most meters have only a few months of bills (the app started in July 2026), so every signal says what it
//! needs and degrades gracefully: comparisons need three monthly readings and count fully from six; the
//! report says how much history the scores rest on. Estimated bills are never taken as a meter's real use.
//!
//! It only reads an export (`php artisan meters:export-health`) and writes a report; the app stores it.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub const FORMAT: u32 = 1;

/// Age: no points before this many years in service, rising to [`AGE_MAX`] at [`AGE_FULL_YEARS`]. Domestic
/// meters are commonly replaced after five to ten years; age is a reason to look, not proof of a fault.
const AGE_FROM_YEARS: f64 = 2.0;
const AGE_FULL_YEARS: f64 = 10.0;
const AGE_MAX: f64 = 20.0;

/// Reported faulty (broken, stopped or missing; a meter fault job): a meter that does not work needs replacing
/// whatever else is true, so the first report alone puts it in "replace first". Each further month with a report
/// adds more. When it has been read since and no fault job is open (repaired, or the report was a mistake) it
/// counts for less.
const FAULT_FIRST: f64 = 50.0;
const FAULT_EACH_MORE: f64 = 10.0;
const FAULT_MAX: f64 = 70.0;
const FAULT_RESOLVED_FIRST: f64 = 25.0;
const FAULT_RESOLVED_EACH_MORE: f64 = 5.0;
const FAULT_RESOLVED_MAX: f64 = 35.0;

/// Could not be read: an unreadable dial is the meter's own condition (fogged or scratched glass); a buried or
/// covered meter is mostly its chamber, so it counts for little.
const DIAL_FIRST: f64 = 15.0;
const DIAL_EACH_MORE: f64 = 8.0;
const COVERED_EACH: f64 = 5.0;
const UNREADABLE_MAX: f64 = 30.0;

/// Against its zone: monthly readings needed, the months at which the comparison counts fully, zone meters
/// needed in a month to say what is typical there, the smallest fall that counts (a quarter: months vary), the
/// fall that earns all the points, and the meter's own use before (below 2 m³ a month a fall says little).
/// With fewer than [`ZONE_FULL_MONTHS`] months, two months against two say little (on the demo data a quarter's fall
/// flagged one meter in five), so a short history needs a fall of [`ZONE_SHORT_MIN_FALL`] with every later month
/// below every earlier one.
const ZONE_MIN_MONTHS: usize = 3;
const ZONE_FULL_MONTHS: usize = 6;
const ZONE_METERS: usize = 10;
const ZONE_MIN_FALL: f64 = 0.25;
const ZONE_SHORT_MIN_FALL: f64 = 0.4;
const ZONE_FULL_FALL: f64 = 0.6;
const ZONE_MAX: f64 = 25.0;
const ZONE_MIN_USE: f64 = 2.0;

/// Stuck: readings in a row that did not move, after use of at least 1 m³ a month before. With no payment
/// since it stopped the house may simply be empty, so it counts for half.
const STUCK_READINGS: usize = 2;
const STUCK_MIN_USE_BEFORE: f64 = 1.0;
const STUCK_FIRST: f64 = 20.0;
const STUCK_EACH_MORE: f64 = 5.0;
const STUCK_MAX: f64 = 35.0;
/// Never recorded any water in this many readings or more.
const NEVER_READINGS: usize = 3;
const NEVER_POINTS: f64 = 10.0;
const UNPAID_FACTOR: f64 = 0.5;

/// Swapped-digit questions: one is a slip of the thumb; from two on, each counts.
const SWAP_MIN: usize = 2;
const SWAP_EACH: f64 = 5.0;
const SWAP_MAX: f64 = 15.0;

/// Jobs on the connection while this meter has been on it: meter checks staff raised and billing queries. (Meter fault
/// jobs count under "reported faulty"; the app's automatic re-reads are not counted.)
const CHECK_JOB: f64 = 6.0;
const QUERY_JOB: f64 = 4.0;
const JOBS_MAX: f64 = 15.0;

/// Bands for the list: a score from here up is "replace first"; from [`PLAN_FROM`], "plan to replace".
pub const REPLACE_FIRST_FROM: u32 = 50;
pub const PLAN_FROM: u32 = 25;

#[derive(Debug, Deserialize)]
pub struct Export {
    pub format: u32,
    /// The business date the scores are worked out for, "2026-12-03".
    pub as_of: String,
    pub installations: Vec<Installation>,
}

#[derive(Debug, Deserialize)]
pub struct Installation {
    pub installation_id: u64,
    pub connection_id: u64,
    pub meter_id: u64,
    /// "CON-0042 / meter M-17".
    pub reference: String,
    #[serde(default)]
    pub zone: Option<String>,
    /// The earliest date the app has for the meter (its first installation anywhere).
    pub first_seen: String,
    /// The account's latest payment, if any (a sign someone lives there).
    #[serde(default)]
    pub last_paid: Option<String>,
    /// Oldest first.
    pub bills: Vec<Bill>,
    /// Months the meter could not be read, and why (the walk list's reasons).
    #[serde(default)]
    pub missed: Vec<Missed>,
    /// Jobs on the connection while this meter has been on it.
    #[serde(default)]
    pub jobs: Vec<Job>,
    /// Each time the reading screen asked "did you mean …?" for this meter.
    #[serde(default)]
    pub swap_prompts: Vec<SwapPrompt>,
}

#[derive(Debug, Deserialize)]
pub struct Bill {
    pub period: String,
    pub previous: String,
    pub reading: String,
    pub months: u32,
    pub estimated: bool,
}

#[derive(Debug, Deserialize)]
pub struct Missed {
    pub period: String,
    /// GATE_LOCKED, METER_COVERED, DIAL_UNREADABLE, METER_BROKEN, METER_MISSING, DOG, CUSTOMER_REFUSED, OTHER.
    pub reason: String,
}

#[derive(Debug, Deserialize)]
pub struct Job {
    /// "JOB-00012".
    pub number: String,
    /// The date it was raised.
    pub opened: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub status: String,
    /// Raised by the app (a re-read for a held bill text, a walk-list fault report), not by staff.
    #[serde(default)]
    pub automatic: bool,
}

#[derive(Debug, Deserialize)]
pub struct SwapPrompt {
    pub on: String,
    /// corrected, kept or changed.
    pub outcome: String,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub format: u32,
    pub as_of: String,
    pub meters_assessed: usize,
    pub history: History,
    /// Replace first at the top.
    pub meters: Vec<Assessment>,
}

/// How much billing history the scores rest on.
#[derive(Debug, Serialize, PartialEq)]
pub struct History {
    pub first_month: Option<String>,
    pub latest_month: Option<String>,
    pub median_months: f64,
    pub under_three_months: usize,
    pub six_months_or_more: usize,
}

#[derive(Debug, Serialize)]
pub struct Assessment {
    pub rank: usize,
    pub installation_id: u64,
    pub connection_id: u64,
    pub meter_id: u64,
    pub reference: String,
    pub zone: Option<String>,
    pub score: u32,
    /// replace_first, plan, watch or none.
    pub band: &'static str,
    pub months_of_bills: usize,
    pub history_from: Option<String>,
    pub history_to: Option<String>,
    pub age_years: f64,
    /// Most points first.
    pub reasons: Vec<Reason>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Reason {
    pub kind: &'static str,
    pub points: u32,
    pub detail: String,
}

#[derive(Debug, PartialEq)]
pub struct Invalid(pub String);

pub fn assess(export: &Export) -> Result<Report, Invalid> {
    if export.format != FORMAT {
        return Err(Invalid(format!("this reads export format {FORMAT}, not {}", export.format)));
    }
    let today = days(&export.as_of).ok_or_else(|| Invalid(format!("as_of {:?} is not a date", export.as_of)))?;
    let parsed: Vec<Vec<Read>> = export.installations.iter().map(parse).collect::<Result<_, _>>()?;
    let typical = zone_typical(&export.installations, &parsed);

    let mut meters = Vec::with_capacity(export.installations.len());
    for (installation, bills) in export.installations.iter().zip(&parsed) {
        let first_seen = days(&installation.first_seen).ok_or_else(|| {
            Invalid(format!(
                "installation {}: first_seen {:?} is not a date",
                installation.installation_id, installation.first_seen
            ))
        })?;
        let age = ((today - first_seen) as f64 / 365.25).max(0.0);
        let mut reasons: Vec<Reason> = Vec::new();
        let mut add = |kind: &'static str, points: f64, detail: String| {
            let points = points.round() as u32;
            if points > 0 {
                reasons.push(Reason { kind, points, detail });
            }
        };
        if let Some((points, detail)) = age_reason(age, &installation.first_seen) {
            add("age", points, detail);
        }
        if let Some((points, detail)) = reported_faulty(installation, bills) {
            add("reported_faulty", points, detail);
        }
        if let Some((points, detail)) = could_not_be_read(installation, bills) {
            add("could_not_be_read", points, detail);
        }
        let stuck = stuck(installation, bills);
        if let Some((points, detail)) = &stuck {
            add("stuck", *points, detail.clone());
        }
        // (Not when it is stuck: a meter at zero has also "fallen against its zone"; that is the same fault.)
        if stuck.is_none()
            && let Some(zone) = installation.zone.as_deref()
            && let Some((points, detail)) = fell_against_zone(zone, bills, &typical)
        {
            add("fell_against_zone", points, detail);
        }
        if let Some((points, detail)) = swap_questions(&installation.swap_prompts) {
            add("swapped_digit_questions", points, detail);
        }
        if let Some((points, detail)) = jobs(&installation.jobs) {
            add("jobs", points, detail);
        }
        reasons.sort_by_key(|r| std::cmp::Reverse(r.points));
        let score = reasons.iter().map(|r| r.points).sum::<u32>().min(100);
        meters.push(Assessment {
            rank: 0,
            installation_id: installation.installation_id,
            connection_id: installation.connection_id,
            meter_id: installation.meter_id,
            reference: installation.reference.clone(),
            zone: installation.zone.clone(),
            score,
            band: band(score),
            months_of_bills: bills.len(),
            history_from: bills.first().map(|b| b.period.to_owned()),
            history_to: bills.last().map(|b| b.period.to_owned()),
            age_years: (age * 10.0).round() / 10.0,
            reasons,
        });
    }
    // Highest score first; on a tie the older meter, then the lower id (so the order never changes by chance).
    meters.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then(b.age_years.total_cmp(&a.age_years))
            .then(a.installation_id.cmp(&b.installation_id))
    });
    for (at, meter) in meters.iter_mut().enumerate() {
        meter.rank = at + 1;
    }
    Ok(Report {
        format: FORMAT,
        as_of: export.as_of.clone(),
        meters_assessed: meters.len(),
        history: history(&parsed),
        meters,
    })
}

fn band(score: u32) -> &'static str {
    match score {
        s if s >= REPLACE_FIRST_FROM => "replace_first",
        s if s >= PLAN_FROM => "plan",
        0 => "none",
        _ => "watch",
    }
}

fn history(parsed: &[Vec<Read>]) -> History {
    let periods: BTreeSet<&str> = parsed.iter().flatten().map(|b| b.period).collect();
    let counts: Vec<f64> = parsed.iter().map(|b| b.len() as f64).collect();
    History {
        first_month: periods.first().map(|p| (*p).to_owned()),
        latest_month: periods.last().map(|p| (*p).to_owned()),
        median_months: if counts.is_empty() { 0.0 } else { median(&counts) },
        under_three_months: parsed.iter().filter(|b| b.len() < 3).count(),
        six_months_or_more: parsed.iter().filter(|b| b.len() >= 6).count(),
    }
}

fn age_reason(age: f64, first_seen: &str) -> Option<(f64, String)> {
    let points = ((age - AGE_FROM_YEARS) / (AGE_FULL_YEARS - AGE_FROM_YEARS) * AGE_MAX).clamp(0.0, AGE_MAX);
    (points >= 0.5).then(|| {
        (
            points,
            format!(
                "In service since {} ({} years), the earliest date the app has for this meter.",
                month(first_seen),
                one_decimal(age)
            ),
        )
    })
}

/// Broken, stopped or missing on the walk list, or a meter fault job (not cancelled): one report a month counts.
fn reported_faulty(installation: &Installation, bills: &[Read]) -> Option<(f64, String)> {
    let reports: Vec<&Missed> = installation
        .missed
        .iter()
        .filter(|m| matches!(m.reason.as_str(), "METER_BROKEN" | "METER_MISSING"))
        .collect();
    let fault_jobs: Vec<&Job> = installation
        .jobs
        .iter()
        .filter(|j| j.kind == "METER_FAULT" && j.status != "CANCELLED")
        .collect();
    // One report a month. A fault job raised in the month of a walk-list report, or the month after it (a round is
    // often walked early the next month), is that same report, not a second one.
    let reported: BTreeSet<i64> = reports.iter().filter_map(|m| month_index(&m.period)).collect();
    let mut months = reported.clone();
    for job in &fault_jobs {
        if let Some(m) = month_index(&job.opened)
            && !reported.contains(&m)
            && !reported.contains(&(m - 1))
        {
            months.insert(m);
        }
    }
    let latest = *months.last()?;
    let open_job = fault_jobs.iter().any(|j| matches!(j.status.as_str(), "OPEN" | "IN_PROGRESS"));
    // Read since the last report (an actual reading in a later month) with no fault job open: repaired, or the
    // report was a mistake.
    let read_since = bills
        .iter()
        .rfind(|b| !b.estimated && month_index(b.period).is_some_and(|m| m > latest));
    let resolved = !open_job && read_since.is_some();
    let more = (months.len() - 1) as f64;
    let points = if resolved {
        (FAULT_RESOLVED_FIRST + FAULT_RESOLVED_EACH_MORE * more).min(FAULT_RESOLVED_MAX)
    } else {
        (FAULT_FIRST + FAULT_EACH_MORE * more).min(FAULT_MAX)
    };
    let mut parts = Vec::new();
    for (reason, label) in [("METER_BROKEN", "broken or stopped"), ("METER_MISSING", "missing or tampered with")] {
        let in_months: Vec<&str> = reports.iter().filter(|m| m.reason == reason).map(|m| m.period.as_str()).collect();
        if !in_months.is_empty() {
            parts.push(format!("reported {label} on the walk list in {}", months_list(&in_months)));
        }
    }
    if !fault_jobs.is_empty() {
        let listed: Vec<String> = fault_jobs
            .iter()
            .map(|j| format!("{} ({}, raised {})", j.number, status_word(&j.status), day(&j.opened)))
            .collect();
        parts.push(format!(
            "meter fault {} {}",
            if fault_jobs.len() == 1 { "job" } else { "jobs" },
            listed.join(", ")
        ));
    }
    let mut detail = sentence(&parts.join("; "));
    if let Some(bill) = read_since.filter(|_| resolved) {
        detail.push_str(&format!(
            " It has been read since ({}), so it may have been repaired.",
            month(bill.period)
        ));
    }
    Some((points, detail))
}

/// Months it could not be read because of the meter itself (unreadable dial) or its chamber (buried, covered).
fn could_not_be_read(installation: &Installation, bills: &[Read]) -> Option<(f64, String)> {
    let mut points = 0.0;
    let mut parts = Vec::new();
    let mut months: Vec<&str> = Vec::new();
    for (reason, label) in [
        ("DIAL_UNREADABLE", "dial dirty, fogged or unreadable"),
        ("METER_COVERED", "meter buried or covered"),
    ] {
        let in_months: Vec<&str> = installation
            .missed
            .iter()
            .filter(|m| m.reason == reason)
            .map(|m| m.period.as_str())
            .collect();
        if in_months.is_empty() {
            continue;
        }
        let n = in_months.len() as f64;
        points += if reason == "DIAL_UNREADABLE" {
            DIAL_FIRST + DIAL_EACH_MORE * (n - 1.0)
        } else {
            COVERED_EACH * n
        };
        parts.push(format!("{label} ({})", months_list(&in_months)));
        months.extend(in_months);
    }
    if months.is_empty() {
        return None;
    }
    let estimated = months
        .iter()
        .filter(|m| bills.iter().any(|b| b.estimated && b.period == **m))
        .count();
    let mut detail = format!(
        "Could not be read in {} {}: {}.",
        months.len(),
        plural(months.len(), "month", "months"),
        parts.join("; ")
    );
    match (months.len(), estimated) {
        (_, 0) => {}
        (1, _) => detail.push_str(" That month was billed on an estimate."),
        (_, 1) => detail.push_str(" 1 of those months was billed on an estimate."),
        (_, k) => detail.push_str(&format!(" {k} of those months were billed on an estimate.")),
    }
    Some((points.min(UNREADABLE_MAX), detail))
}

/// The latest actual readings did not move, after the meter had recorded use; or it never recorded any.
fn stuck(installation: &Installation, bills: &[Read]) -> Option<(f64, String)> {
    let actual: Vec<&Read> = bills.iter().filter(|b| !b.estimated).collect();
    let still = actual.iter().rev().take_while(|b| b.reading == b.previous).count();
    if still < STUCK_READINGS {
        return None;
    }
    let first_still = actual[actual.len() - still];
    let paid = installation.last_paid.as_deref().is_some_and(|paid| paid >= first_still.period);
    let paid_words = if paid {
        "the account has been paid since"
    } else {
        "no payment since, so the house may be empty"
    };
    let factor = if paid { 1.0 } else { UNPAID_FACTOR };
    let before: Vec<f64> = actual[..actual.len() - still].iter().map(|b| b.use_per_month()).collect();
    if before.is_empty() {
        return (still >= NEVER_READINGS).then(|| {
            (
                NEVER_POINTS * factor,
                format!(
                    "No water recorded in any of its {still} readings since {}; {paid_words}. A meter that does not turn, or nobody living there: worth checking.",
                    month(first_still.period)
                ),
            )
        });
    }
    let usual = median(&before);
    if usual < STUCK_MIN_USE_BEFORE {
        return None;
    }
    let points = (STUCK_FIRST + STUCK_EACH_MORE * (still - STUCK_READINGS) as f64).min(STUCK_MAX) * factor;
    // The month the dial stopped: the reading it has stayed at was first taken in the bill before the first still one.
    let stopped_in = actual[actual.len() - still - 1].period;
    Some((
        points,
        format!(
            "The reading has stayed at {} since {} ({still} readings in a row with no water recorded), after about {} m³ a month before; {paid_words}. A stuck meter, or nobody living there: worth checking.",
            show(first_still.reading),
            month(stopped_in),
            one_decimal(usual)
        ),
    ))
}

/// Each zone's typical use (median m³) in each month, from actual one-month bills, where the zone has enough
/// meters that month to say. Worked out once for every meter.
fn zone_typical<'a>(installations: &'a [Installation], parsed: &[Vec<Read<'a>>]) -> HashMap<(&'a str, &'a str), f64> {
    let mut uses: HashMap<(&str, &str), Vec<f64>> = HashMap::new();
    for (installation, bills) in installations.iter().zip(parsed) {
        let Some(zone) = installation.zone.as_deref() else {
            continue;
        };
        for bill in bills.iter().filter(|b| !b.estimated && b.months == 1) {
            uses.entry((zone, bill.period)).or_default().push(bill.use_per_month());
        }
    }
    uses.into_iter()
        .filter(|(_, u)| u.len() >= ZONE_METERS)
        .map(|(key, u)| (key, median(&u)))
        .filter(|(_, typical)| *typical > 0.0)
        .collect()
}

/// Its use as a share of the zone's typical meter, month by month: the earlier half against the later half.
/// Not one low month (both of the last two must be below where it started; with a short history, every later month
/// below every earlier one), and from at least 2 m³ a month.
fn fell_against_zone(zone: &str, bills: &[Read], typical: &HashMap<(&str, &str), f64>) -> Option<(f64, String)> {
    let months: Vec<(&str, f64, f64)> = bills
        .iter()
        .filter(|b| !b.estimated && b.months == 1)
        .filter_map(|b| {
            typical
                .get(&(zone, b.period))
                .map(|t| (b.period, b.use_per_month(), b.use_per_month() / t))
        })
        .collect();
    let n = months.len();
    if n < ZONE_MIN_MONTHS {
        return None;
    }
    let half = n / 2;
    let (early, late) = (&months[..half], &months[n - half..]);
    let share = |part: &[(&str, f64, f64)]| median(&part.iter().map(|m| m.2).collect::<Vec<_>>());
    let used = |part: &[(&str, f64, f64)]| median(&part.iter().map(|m| m.1).collect::<Vec<_>>());
    let (before, since) = (share(early), share(late));
    let fall = 1.0 - since / before;
    let short = n < ZONE_FULL_MONTHS;
    let lowest_early = early.iter().map(|m| m.2).fold(f64::MAX, f64::min);
    let low_enough = if short {
        fall >= ZONE_SHORT_MIN_FALL && late.iter().all(|m| m.2 < lowest_early)
    } else {
        fall >= ZONE_MIN_FALL && months[n - 2..].iter().all(|m| m.2 < before)
    };
    if used(early) < ZONE_MIN_USE || !low_enough {
        return None;
    }
    let weight = (n as f64 / ZONE_FULL_MONTHS as f64).min(1.0);
    let points = (fall / ZONE_FULL_FALL).min(1.0) * ZONE_MAX * weight;
    let span = |part: &[(&str, f64, f64)]| {
        let (first, last) = (part[0].0, part[part.len() - 1].0);
        match (first == last, first.get(..4) == last.get(..4)) {
            (true, _) => month(first),
            // "July–August 2026", not "July 2026–August 2026".
            (false, true) => format!("{}–{}", month(first).split(' ').next().unwrap_or_default(), month(last)),
            (false, false) => format!("{}–{}", month(first), month(last)),
        }
    };
    Some((
        points,
        format!(
            "Compared with {zone}, its use fell from about {}% of the zone's typical meter ({} m³ a month, {}) to about {}% ({} m³, {}), {}: meters often run slow as they wear. Worth checking.{}",
            (before * 100.0).round() as i64,
            one_decimal(used(early)),
            span(early),
            (since * 100.0).round() as i64,
            one_decimal(used(late)),
            span(late),
            if short {
                "each later month below each earlier one"
            } else {
                "and both of the last two months were low"
            },
            if short {
                format!(" (From {n} months of readings, so it counts for less until there are {ZONE_FULL_MONTHS}.)")
            } else {
                String::new()
            }
        ),
    ))
}

fn swap_questions(prompts: &[SwapPrompt]) -> Option<(f64, String)> {
    if prompts.len() < SWAP_MIN {
        return None;
    }
    let mut dates: Vec<&str> = prompts.iter().map(|p| p.on.as_str()).collect();
    dates.sort_unstable();
    let corrected = prompts.iter().filter(|p| p.outcome == "corrected").count();
    Some((
        (SWAP_EACH * prompts.len() as f64).min(SWAP_MAX),
        format!(
            "{} readings typed for this meter looked like two digits swapped (the reading screen asked \"did you mean …?\"), from {} to {}; {} corrected after the question. A dial that is hard to read? Worth checking.",
            prompts.len(),
            day(dates[0]),
            day(dates[dates.len() - 1]),
            corrected
        ),
    ))
}

fn jobs(jobs: &[Job]) -> Option<(f64, String)> {
    let of = |kind: &str| -> Vec<&Job> { jobs.iter().filter(|j| j.kind == kind && j.status != "CANCELLED").collect() };
    // Only meter checks staff asked for: the app's own re-reads follow one held bill text (a missing photo among the
    // reasons), and what they found is in the readings.
    let checks: Vec<&Job> = of("METER_CHECK").into_iter().filter(|j| !j.automatic).collect();
    let queries = of("BILLING_QUERY");
    if checks.is_empty() && queries.is_empty() {
        return None;
    }
    let points = (CHECK_JOB * checks.len() as f64 + QUERY_JOB * queries.len() as f64).min(JOBS_MAX);
    let numbers = |list: &[&Job]| list.iter().map(|j| j.number.as_str()).collect::<Vec<_>>().join(", ");
    let mut parts = Vec::new();
    if !checks.is_empty() {
        parts.push(format!(
            "{} meter check {} ({})",
            checks.len(),
            plural(checks.len(), "job", "jobs"),
            numbers(&checks)
        ));
    }
    if !queries.is_empty() {
        parts.push(format!(
            "{} billing {} ({})",
            queries.len(),
            plural(queries.len(), "query", "queries"),
            numbers(&queries)
        ));
    }
    Some((
        points,
        format!("{} on this connection while this meter has been on it.", parts.join(" and ")),
    ))
}

/// One bill with its readings as whole ten-thousandths of a m³.
struct Read<'a> {
    period: &'a str,
    previous: i64,
    reading: i64,
    months: u32,
    estimated: bool,
}

impl Read<'_> {
    /// m³ a month.
    fn use_per_month(&self) -> f64 {
        (self.reading - self.previous) as f64 / 10_000.0 / f64::from(self.months.max(1))
    }
}

fn parse(installation: &Installation) -> Result<Vec<Read<'_>>, Invalid> {
    installation
        .bills
        .iter()
        .map(|b| {
            let invalid = |what: &str| Invalid(format!("installation {}: {what:?} is not a reading", installation.installation_id));
            if days(&b.period).is_none() {
                return Err(Invalid(format!(
                    "installation {}: period {:?} is not a date",
                    installation.installation_id, b.period
                )));
            }
            Ok(Read {
                period: &b.period,
                previous: reading(&b.previous).ok_or_else(|| invalid(&b.previous))?,
                reading: reading(&b.reading).ok_or_else(|| invalid(&b.reading))?,
                months: b.months,
                estimated: b.estimated,
            })
        })
        .collect()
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

/// "1245.0000" → 12_450_000.
fn reading(text: &str) -> Option<i64> {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    // More than twelve whole digits is no meter's reading, and would overflow below.
    if whole.is_empty() || whole.len() > 12 || fraction.len() > 4 || !whole.bytes().chain(fraction.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(whole.parse::<i64>().ok()? * 10_000 + format!("{fraction:0<4}").parse::<i64>().ok()?)
}

/// 12_450_000 → "1245", 125_000 → "12.5".
fn show(ten_thousandths: i64) -> String {
    let text = format!("{}.{:04}", ten_thousandths / 10_000, ten_thousandths % 10_000);
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn one_decimal(value: f64) -> String {
    let text = format!("{value:.1}");
    text.strip_suffix(".0").map(str::to_owned).unwrap_or(text)
}

fn plural(n: usize, one: &'static str, many: &'static str) -> &'static str {
    if n == 1 { one } else { many }
}

fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    let mut out: String = chars.next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
    out.push_str(chars.as_str());
    if !out.ends_with('.') {
        out.push('.');
    }
    out
}

fn status_word(status: &str) -> &'static str {
    match status {
        "OPEN" => "open",
        "IN_PROGRESS" => "in progress",
        "DONE" => "done",
        _ => "closed",
    }
}

/// "2026-11-03" → months since year 0, for comparing months.
fn month_index(date: &str) -> Option<i64> {
    Some(date.get(..4)?.parse::<i64>().ok()? * 12 + date.get(5..7)?.parse::<i64>().ok()? - 1)
}

/// Days since 1970-01-01 for "YYYY-MM-DD" (the proleptic Gregorian calendar), or None if it is not a date.
fn days(date: &str) -> Option<i64> {
    let bytes = date.as_bytes();
    if bytes.len() < 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let (y, m, d): (i64, i64, i64) = (date[..4].parse().ok()?, date[5..7].parse().ok()?, date[8..10].parse().ok()?);
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let month_days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if !(1..=12).contains(&m) || d < 1 || d > month_days[(m - 1) as usize] {
        return None;
    }
    // Howard Hinnant's days_from_civil.
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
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

/// "2026-11-01" → "November 2026".
fn month(date: &str) -> String {
    let index = date
        .get(5..7)
        .and_then(|m| m.parse::<usize>().ok())
        .filter(|m| (1..=12).contains(m));
    match (date.get(..4), index) {
        (Some(year), Some(m)) => format!("{} {year}", MONTHS[m - 1]),
        _ => date.to_owned(),
    }
}

/// "2026-11-03" → "3 November 2026".
fn day(date: &str) -> String {
    match date.get(8..10).and_then(|d| d.parse::<u32>().ok()) {
        Some(d) => format!("{d} {}", month(date)),
        None => date.to_owned(),
    }
}

/// ["2026-09-01", "2026-10-01", "2026-11-01"] → "September, October and November 2026" (by year).
fn months_list(periods: &[&str]) -> String {
    let mut by_year: BTreeMap<&str, BTreeSet<usize>> = BTreeMap::new();
    for p in periods {
        if let (Some(year), Some(m)) = (
            p.get(..4),
            p.get(5..7).and_then(|m| m.parse::<usize>().ok()).filter(|m| (1..=12).contains(m)),
        ) {
            by_year.entry(year).or_default().insert(m);
        }
    }
    let years: Vec<String> = by_year
        .iter()
        .map(|(year, months)| {
            let names: Vec<&str> = months.iter().map(|m| MONTHS[m - 1]).collect();
            format!("{} {year}", and_list(&names))
        })
        .collect();
    and_list(&years.iter().map(String::as_str).collect::<Vec<_>>())
}

fn and_list(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A meter on Zone A read monthly from July 2026: each figure is that month's use in whole m³.
    fn meter(id: u64, uses: &[i64]) -> Installation {
        let mut value = 1000;
        let bills = uses
            .iter()
            .enumerate()
            .map(|(i, used)| {
                let previous = value;
                value += used;
                Bill {
                    period: period(i),
                    previous: previous.to_string(),
                    reading: value.to_string(),
                    months: 1,
                    estimated: false,
                }
            })
            .collect();
        Installation {
            installation_id: id,
            connection_id: id + 100,
            meter_id: id + 200,
            reference: format!("CON-{id} / meter M-{id}"),
            zone: Some("Zone A".into()),
            first_seen: "2026-01-15".into(),
            last_paid: Some("2026-11-20".into()),
            bills,
            missed: vec![],
            jobs: vec![],
            swap_prompts: vec![],
        }
    }

    /// "2026-07-01" for the first month, then each month after.
    fn period(i: usize) -> String {
        let m = 7 + i;
        format!("{}-{:02}-01", 2026 + (m - 1) / 12, (m - 1) % 12 + 1)
    }

    /// `others` ordinary meters in Zone A (about 10 m³ a month, never the same twice running) over `months`.
    fn zone_with(mut subjects: Vec<Installation>, others: usize, months: usize) -> Export {
        for id in 0..others {
            let uses: Vec<i64> = (0..months).map(|m| 9 + ((id + m) % 3) as i64).collect();
            subjects.push(meter(1000 + id as u64, &uses));
        }
        Export {
            format: FORMAT,
            as_of: "2026-12-03".into(),
            installations: subjects,
        }
    }

    fn assessed(export: &Export, id: u64) -> Assessment {
        assess(export)
            .unwrap()
            .meters
            .into_iter()
            .find(|m| m.installation_id == id)
            .unwrap()
    }

    fn kinds(a: &Assessment) -> Vec<&'static str> {
        a.reasons.iter().map(|r| r.kind).collect()
    }

    fn one(installation: Installation) -> Assessment {
        let id = installation.installation_id;
        assessed(&zone_with(vec![installation], 0, 0), id)
    }

    #[test]
    fn an_ordinary_young_meter_scores_nothing() {
        let a = one(meter(1, &[10, 11, 9, 10]));
        assert_eq!((a.score, a.band, a.reasons.len()), (0, "none", 0));
    }

    #[test]
    fn age_counts_from_two_years_up_to_twenty_points_at_ten() {
        let aged = |first_seen: &str| {
            let mut m = meter(1, &[10, 11]);
            m.first_seen = first_seen.into();
            one(m)
        };
        assert_eq!(aged("2025-12-03").score, 0);
        // Six years: halfway from two to ten, so 10 points.
        let six = aged("2020-12-03");
        assert_eq!(six.reasons[0].points, 10);
        assert_eq!(
            six.reasons[0].detail,
            "In service since December 2020 (6 years), the earliest date the app has for this meter."
        );
        assert_eq!(aged("2001-01-01").score, 20);
    }

    #[test]
    fn a_meter_reported_broken_goes_straight_to_replace_first() {
        let mut m = meter(1, &[10, 11, 9]);
        m.missed.push(Missed {
            period: "2026-10-01".into(),
            reason: "METER_BROKEN".into(),
        });
        m.jobs.push(Job {
            number: "JOB-00012".into(),
            opened: "2026-10-28".into(),
            kind: "METER_FAULT".into(),
            status: "OPEN".into(),
            automatic: true,
        });
        let a = one(m);
        // The walk-list report and the job it raised are the same month: one report, 50 points.
        assert_eq!((a.score, a.band), (50, "replace_first"));
        // November's round reported early in December, and the job raised then: still one report (found by the app's
        // test: it counted 60).
        let mut m = meter(1, &[10, 11, 9]);
        m.missed.push(Missed {
            period: "2026-11-01".into(),
            reason: "METER_BROKEN".into(),
        });
        m.jobs.push(Job {
            number: "JOB-00013".into(),
            opened: "2026-12-03".into(),
            kind: "METER_FAULT".into(),
            status: "OPEN".into(),
            automatic: true,
        });
        assert_eq!(one(m).score, 50);
        assert_eq!(
            a.reasons[0].detail,
            "Reported broken or stopped on the walk list in October 2026; meter fault job JOB-00012 (open, raised 28 October 2026)."
        );
    }

    #[test]
    fn a_fault_read_normally_since_with_no_job_open_counts_for_less() {
        let mut m = meter(1, &[10, 11, 9, 10, 10]);
        m.missed.push(Missed {
            period: "2026-08-01".into(),
            reason: "METER_BROKEN".into(),
        });
        m.jobs.push(Job {
            number: "JOB-00003".into(),
            opened: "2026-10-02".into(),
            kind: "METER_FAULT".into(),
            status: "DONE".into(),
            automatic: false,
        });
        let a = one(m);
        // Two months with a report (August's walk list, a job in October), read since: 25 + 5.
        assert_eq!(a.score, 30);
        assert!(
            a.reasons[0]
                .detail
                .ends_with("It has been read since (November 2026), so it may have been repaired."),
            "{}",
            a.reasons[0].detail
        );
        // A cancelled job is not a report.
        let mut m = meter(1, &[10, 11]);
        m.jobs.push(Job {
            number: "JOB-00004".into(),
            opened: "2026-09-02".into(),
            kind: "METER_FAULT".into(),
            status: "CANCELLED".into(),
            automatic: false,
        });
        assert_eq!(one(m).score, 0);
    }

    #[test]
    fn an_unreadable_dial_counts_and_a_locked_gate_does_not() {
        let mut m = meter(1, &[10, 11]);
        m.bills.push(Bill {
            period: "2026-09-01".into(),
            previous: "1021".into(),
            reading: "1031".into(),
            months: 1,
            estimated: true,
        });
        m.bills.push(Bill {
            period: "2026-10-01".into(),
            previous: "1031".into(),
            reading: "1041".into(),
            months: 1,
            estimated: true,
        });
        for (period, reason) in [
            ("2026-09-01", "DIAL_UNREADABLE"),
            ("2026-10-01", "DIAL_UNREADABLE"),
            ("2026-11-01", "METER_COVERED"),
            ("2026-08-01", "GATE_LOCKED"),
        ] {
            m.missed.push(Missed {
                period: period.into(),
                reason: reason.into(),
            });
        }
        let a = one(m);
        // 15 + 8 for the dial, 5 for the cover; the locked gate is not the meter.
        assert_eq!(a.score, 28);
        assert_eq!(
            a.reasons[0].detail,
            "Could not be read in 3 months: dial dirty, fogged or unreadable (September and October 2026); meter buried or covered (November 2026). 2 of those months were billed on an estimate."
        );
    }

    #[test]
    fn a_stuck_dial_on_a_paid_up_account() {
        let a = one(meter(1, &[9, 10, 0, 0, 0]));
        assert_eq!(kinds(&a), ["stuck"]);
        // Three readings that did not move: 20 + 5.
        assert_eq!(a.score, 25);
        assert_eq!(
            a.reasons[0].detail,
            "The reading has stayed at 1019 since August 2026 (3 readings in a row with no water recorded), after about 9.5 m³ a month before; the account has been paid since. A stuck meter, or nobody living there: worth checking."
        );
        // Unpaid since it stopped: maybe an empty house, half.
        let mut unpaid = meter(1, &[9, 10, 0, 0, 0]);
        unpaid.last_paid = Some("2026-08-15".into());
        let a = one(unpaid);
        assert_eq!(a.score, 13);
        assert!(a.reasons[0].detail.contains("no payment since, so the house may be empty"));
        // One reading at zero is a month away, not a stuck meter; a meter that hardly ever ran says nothing.
        assert_eq!(one(meter(1, &[9, 10, 0])).score, 0);
        assert_eq!(one(meter(1, &[0, 1, 0, 0])).score, 0);
    }

    #[test]
    fn a_meter_that_never_recorded_water() {
        let a = one(meter(1, &[0, 0, 0, 0]));
        assert_eq!((a.score, kinds(&a)), (10, vec!["stuck"]));
        assert!(
            a.reasons[0]
                .detail
                .starts_with("No water recorded in any of its 4 readings since July 2026"),
            "{}",
            a.reasons[0].detail
        );
        assert_eq!(one(meter(1, &[0, 0])).score, 0);
    }

    #[test]
    fn a_slow_fall_against_its_zone_counts_more_as_history_grows() {
        // Ten ordinary meters at about 10 m³; this one went 12, 12, 7, 6.
        let a = assessed(&zone_with(vec![meter(1, &[12, 12, 7, 6])], 10, 4), 1);
        assert_eq!(kinds(&a), ["fell_against_zone"]);
        let r = &a.reasons[0];
        assert!(
            r.detail.starts_with("Compared with Zone A, its use fell from about 120% of the zone's typical meter (12 m³ a month, July–August 2026) to about 65% (6.5 m³, September–October 2026), each later month below each earlier one: meters often run slow as they wear."),
            "{}",
            r.detail
        );
        assert!(
            r.detail
                .ends_with("(From 4 months of readings, so it counts for less until there are 6.)")
        );
        let four_months = r.points;
        // The same fall over six months counts fully.
        let a = assessed(&zone_with(vec![meter(1, &[12, 12, 11, 8, 7, 6])], 10, 6), 1);
        assert!(a.reasons[0].points > four_months, "{} vs {four_months}", a.reasons[0].points);
        assert!(!a.reasons[0].detail.contains("counts for less"));
    }

    #[test]
    fn a_fall_the_whole_zone_had_or_one_low_month_is_not_the_meter() {
        // The zone used less too (a wet season): this meter kept its share.
        let mut export = zone_with(vec![meter(1, &[12, 12, 6, 6])], 0, 0);
        for id in 0..10 {
            export.installations.push(meter(1000 + id, &[10, 10 + (id % 2) as i64, 5, 5]));
        }
        assert_eq!(assessed(&export, 1).score, 0);
        // One low month, then back: a holiday.
        assert_eq!(assessed(&zone_with(vec![meter(1, &[12, 12, 4, 12])], 10, 4), 1).score, 0);
        // Fewer than ten meters in the zone, or fewer than three months: not compared.
        assert_eq!(assessed(&zone_with(vec![meter(1, &[12, 12, 7, 6])], 8, 4), 1).score, 0);
        assert_eq!(assessed(&zone_with(vec![meter(1, &[12, 5])], 10, 2), 1).score, 0);
        // A short history whose fall is one high month (14, then 6, 6, 5): not every later month is below every earlier one.
        assert_eq!(assessed(&zone_with(vec![meter(1, &[14, 6, 6, 5])], 10, 4), 1).score, 0);
        // Tiny use: a fall from 1.5 m³ a month says little.
        assert_eq!(assessed(&zone_with(vec![meter(1, &[2, 1, 1, 0])], 10, 4), 1).score, 0);
    }

    #[test]
    fn estimates_are_never_taken_for_use() {
        // A high estimate then real readings: no fall, no stuck meter.
        let mut m = meter(1, &[12, 12, 12, 12]);
        m.bills[1].estimated = true;
        m.bills[2].estimated = true;
        assert_eq!(assessed(&zone_with(vec![m], 10, 4), 1).score, 0);
    }

    #[test]
    fn repeated_swapped_digit_questions() {
        let prompt = |on: &str, outcome: &str| SwapPrompt {
            on: on.into(),
            outcome: outcome.into(),
        };
        let mut m = meter(1, &[10, 11]);
        m.swap_prompts.push(prompt("2026-12-02", "kept"));
        assert_eq!(one(m).score, 0, "one question is a slip of the thumb");
        let mut m = meter(1, &[10, 11]);
        m.swap_prompts = vec![
            prompt("2026-12-02", "corrected"),
            prompt("2026-10-28", "kept"),
            prompt("2026-11-27", "corrected"),
        ];
        let a = one(m);
        assert_eq!(a.score, 15);
        assert_eq!(
            a.reasons[0].detail,
            "3 readings typed for this meter looked like two digits swapped (the reading screen asked \"did you mean …?\"), from 28 October 2026 to 2 December 2026; 2 corrected after the question. A dial that is hard to read? Worth checking."
        );
    }

    #[test]
    fn meter_checks_and_billing_queries() {
        let job = |number: &str, kind: &str, status: &str| Job {
            number: number.into(),
            opened: "2026-10-01".into(),
            kind: kind.into(),
            status: status.into(),
            automatic: false,
        };
        let mut m = meter(1, &[10, 11]);
        m.jobs = vec![
            job("JOB-00001", "METER_CHECK", "DONE"),
            job("JOB-00002", "BILLING_QUERY", "OPEN"),
            job("JOB-00003", "LEAK", "OPEN"),
            job("JOB-00004", "METER_CHECK", "CANCELLED"),
            // The app's own re-read after a held bill text: not counted.
            Job {
                automatic: true,
                ..job("JOB-00005", "METER_CHECK", "DONE")
            },
        ];
        let a = one(m);
        assert_eq!(a.score, 10);
        assert_eq!(
            a.reasons[0].detail,
            "1 meter check job (JOB-00001) and 1 billing query (JOB-00002) on this connection while this meter has been on it."
        );
    }

    #[test]
    fn ranks_by_score_then_age_and_says_how_much_history_there_is() {
        let mut broken = meter(1, &[10]);
        broken.missed.push(Missed {
            period: "2026-07-01".into(),
            reason: "METER_MISSING".into(),
        });
        let stuck = meter(2, &[9, 10, 0, 0, 0]);
        // The same score from age (17 points), but meter 4 is a month older: it comes first.
        let mut old = meter(3, &[10, 11, 9]);
        old.first_seen = "2018-02-01".into();
        let mut older_same_score = meter(4, &[10, 11, 9]);
        older_same_score.first_seen = "2018-01-01".into();
        let fine = meter(5, &[10, 11, 9, 10, 11, 9]);
        let report = assess(&zone_with(vec![fine, old, stuck, broken, older_same_score], 0, 0)).unwrap();
        let order: Vec<(u64, u32, &str)> = report.meters.iter().map(|m| (m.installation_id, m.score, m.band)).collect();
        assert_eq!(
            order,
            [
                (1, 50, "replace_first"),
                (2, 25, "plan"),
                (4, 17, "watch"),
                (3, 17, "watch"),
                (5, 0, "none")
            ]
        );
        assert_eq!(report.meters.iter().map(|m| m.rank).collect::<Vec<_>>(), [1, 2, 3, 4, 5]);
        assert_eq!(
            report.history,
            History {
                first_month: Some("2026-07-01".into()),
                latest_month: Some("2026-12-01".into()),
                median_months: 3.0,
                under_three_months: 1,
                six_months_or_more: 1,
            }
        );
        assert_eq!(report.meters[0].months_of_bills, 1);
    }

    #[test]
    fn the_score_never_passes_one_hundred() {
        let mut m = meter(1, &[9, 10, 0, 0, 0, 0, 0]);
        m.first_seen = "2000-01-01".into();
        for (period, reason) in [
            ("2026-08-01", "METER_BROKEN"),
            ("2026-09-01", "METER_BROKEN"),
            ("2026-10-01", "DIAL_UNREADABLE"),
        ] {
            m.missed.push(Missed {
                period: period.into(),
                reason: reason.into(),
            });
        }
        assert_eq!(one(m).score, 100);
    }

    #[test]
    fn refuses_another_format_or_a_bad_date() {
        let mut export = zone_with(vec![meter(1, &[10])], 0, 0);
        export.format = 2;
        assert_eq!(assess(&export).unwrap_err(), Invalid("this reads export format 1, not 2".into()));
        let mut export = zone_with(vec![meter(1, &[10])], 0, 0);
        export.installations[0].first_seen = "2026-02-30".into();
        assert!(assess(&export).is_err());
    }

    #[test]
    fn writes_months_and_dates_as_people_say_them() {
        assert_eq!(
            months_list(&["2026-11-01", "2026-09-01", "2026-10-01"]),
            "September, October and November 2026"
        );
        assert_eq!(months_list(&["2027-01-01", "2026-12-01"]), "December 2026 and January 2027");
        assert_eq!(day("2026-11-03"), "3 November 2026");
        assert_eq!(days("1970-01-01"), Some(0));
        assert_eq!(days("2024-02-29").unwrap() - days("2023-02-28").unwrap(), 366);
    }
}
