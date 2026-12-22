//! Works every estimated reading out again from the meter's history, the way `EstimationService::preview()` and
//! `ZoneAdjustment` did when it was made, and lists any whose value differs, or that the rules would have refused.
//!
//! Each estimate is checked against the history as it stood when it was made: readings and bills recorded
//! before it (by id, so a frozen clock cannot confuse the order), and installations and connection status
//! events recorded by then. An estimate whose history was changed since (a correction, a reversal, a voided
//! bill, a zone change) is not checked, and the report counts it with the reason: the app no longer holds what
//! it was worked out from.

use std::collections::{BTreeMap, HashMap, HashSet};

use belbur_rules::{estimate, fixed};
use serde::{Deserialize, Serialize};

pub const FORMAT: u32 = 1;

/// The export's format is not this checker's, or a value in it is not what the app writes.
#[derive(Debug)]
pub struct Invalid(pub String);

/// `php artisan billing:export-estimates`, format 1 (see `App\Queries\EstimateCheckExport`).
#[derive(Deserialize)]
pub struct Export {
    pub format: u32,
    /// Estimates made before this instant are not checked: they were made under earlier rules.
    #[serde(default)]
    pub check_since: Option<String>,
    pub settings: Settings,
    pub installations: Vec<Installation>,
    pub connections: Vec<Connection>,
    pub readings: Vec<Reading>,
    pub bills: Vec<Bill>,
    pub status_events: Vec<StatusEvent>,
    #[serde(default)]
    pub reversals: Vec<Reversal>,
    #[serde(default)]
    pub zone_changes: Vec<ZoneChange>,
}

/// `config('billing.estimation')`.
#[derive(Deserialize)]
pub struct Settings {
    pub history_bills: usize,
    pub max_consecutive: i64,
    pub zone_adjustment: bool,
    pub zone_min_meters: usize,
    pub zone_max_change: i64,
}

#[derive(Deserialize)]
pub struct Installation {
    pub id: i64,
    pub connection_id: i64,
    pub meter_id: i64,
    pub installed_at: String,
    pub removed_at: Option<String>,
    /// Removed with a reason starting "Change of owner to ": the meter stayed and went to the new owner.
    pub owner_change: bool,
    pub initial_reading: String,
    pub final_reading: Option<String>,
    pub created_at: String,
}

#[derive(Deserialize)]
pub struct Connection {
    pub id: i64,
    pub zone: Option<String>,
}

/// A billing reading (the only kind an estimate looks at).
#[derive(Deserialize)]
pub struct Reading {
    pub id: i64,
    pub installation_id: i64,
    pub billing_period: String,
    pub reading_date: String,
    pub reading_value: String,
    pub estimated: bool,
    pub created_at: String,
    /// When it was last corrected (lowered to an actual reading, replaced by one, or edited), if ever.
    pub corrected_at: Option<String>,
}

#[derive(Deserialize)]
pub struct Bill {
    pub id: i64,
    pub reading_id: i64,
    pub connection_id: i64,
    pub billing_period: String,
    pub consumption: String,
    pub months_covered: Option<i64>,
    pub void: bool,
    pub updated_at: String,
    /// When a correction last revised it, if ever.
    pub revised_at: Option<String>,
}

#[derive(Deserialize)]
pub struct StatusEvent {
    pub id: i64,
    pub connection_id: i64,
    /// "DISCONNECTION" or "RECONNECTION".
    pub kind: String,
    pub date: String,
    pub created_at: String,
}

/// A reading taken back with its bill (`ReadingReversalService`): both are gone from the export.
#[derive(Deserialize)]
pub struct Reversal {
    pub installation_id: i64,
    pub reversed_at: String,
}

/// A connection moved between zones, or zones merged: either name's comparison changed at that time.
#[derive(Deserialize)]
pub struct ZoneChange {
    pub zone: String,
    pub at: String,
}

#[derive(Serialize, Debug)]
pub struct Report {
    pub format: u32,
    pub checked: usize,
    pub skipped: Vec<Skipped>,
    pub findings: Vec<Finding>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Skipped {
    pub reason: &'static str,
    pub count: usize,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Finding {
    pub reading_id: i64,
    pub bill_id: i64,
    pub connection_id: i64,
    pub period: String,
    /// "different": the rules give another value. "refused": the rules would not have estimated it.
    pub kind: &'static str,
    /// The estimated reading the app stored.
    pub app: String,
    /// What the rules give; none when they would have refused.
    pub checker: Option<String>,
    /// How the checker worked it out, or why it would have refused, for office staff.
    pub detail: String,
}

const CHANGED_ESTIMATE: &str = "The estimate was lowered or corrected since it was made.";
const CHANGED_HISTORY: &str = "The meter's earlier readings or bills were corrected, reversed or voided since the estimate.";
const CHANGED_ZONE: &str = "The zone, or the readings it was compared with, changed since the estimate.";
const VOID_BILL: &str = "Its bill was voided.";

/// Searches the handover chain and the premises at most this many steps, as the app does.
const MAX_LINKS: usize = 12;

/// Looks at most this many readings back, as the app does (a run of estimates, and the bills before one).
const MAX_BACK: usize = 24;

pub fn check(export: &Export) -> Result<Report, Invalid> {
    if export.format != FORMAT {
        return Err(Invalid(format!("this checker reads export format {FORMAT}, not {}", export.format)));
    }
    let history = History::new(export)?;
    let mut checked = 0;
    let mut skipped: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut findings = Vec::new();
    let mut estimates: Vec<&Reading> = export
        .readings
        .iter()
        .filter(|r| r.estimated && export.check_since.as_deref().is_none_or(|since| r.created_at.as_str() >= since))
        .collect();
    estimates.sort_by_key(|r| r.id);
    for reading in estimates {
        let Some(bill) = history.bill_of.get(&reading.id).copied() else {
            continue; // Not billed (yet): nothing was charged from it.
        };
        match history.check(reading, bill)? {
            Outcome::Agrees => checked += 1,
            Outcome::Skipped(reason) => *skipped.entry(reason).or_default() += 1,
            Outcome::Found(finding) => {
                checked += 1;
                findings.push(finding);
            }
        }
    }
    Ok(Report {
        format: FORMAT,
        checked,
        skipped: skipped.into_iter().map(|(reason, count)| Skipped { reason, count }).collect(),
        findings,
    })
}

enum Outcome {
    Agrees,
    Skipped(&'static str),
    Found(Finding),
}

/// The export, indexed.
struct History<'a> {
    settings: &'a Settings,
    installations: Vec<&'a Installation>,
    installation: HashMap<i64, &'a Installation>,
    zone_of: HashMap<i64, Option<&'a str>>,
    readings_of: HashMap<i64, Vec<&'a Reading>>,
    reading: HashMap<i64, &'a Reading>,
    bill_of: HashMap<i64, &'a Bill>,
    bills: Vec<&'a Bill>,
    events_of: HashMap<i64, Vec<&'a StatusEvent>>,
    reversals_of: HashMap<i64, Vec<&'a str>>,
    zone_changes: &'a [ZoneChange],
    values: HashMap<i64, i128>,
    consumption: HashMap<i64, i128>,
}

impl<'a> History<'a> {
    fn new(export: &'a Export) -> Result<Self, Invalid> {
        let mut values = HashMap::new();
        for r in &export.readings {
            values.insert(r.id, reading_units(&r.reading_value, "reading_value")?);
            date(&r.billing_period)?;
            date(&r.reading_date)?;
        }
        let mut consumption = HashMap::new();
        for b in &export.bills {
            consumption.insert(b.id, reading_units(&b.consumption, "consumption")?);
        }
        for i in &export.installations {
            reading_units(&i.initial_reading, "initial_reading")?;
            if let Some(f) = &i.final_reading {
                reading_units(f, "final_reading")?;
            }
            date(&i.installed_at)?;
        }
        for e in &export.status_events {
            date(&e.date)?;
        }
        let mut readings_of: HashMap<i64, Vec<&Reading>> = HashMap::new();
        for r in &export.readings {
            readings_of.entry(r.installation_id).or_default().push(r);
        }
        let mut bill_of = HashMap::new();
        // A reading has one bill; if ever two, the newest (as a fresh query would most likely find it) wins.
        for b in &export.bills {
            bill_of.insert(b.reading_id, b);
        }
        let mut events_of: HashMap<i64, Vec<&StatusEvent>> = HashMap::new();
        for e in &export.status_events {
            if e.kind == "DISCONNECTION" || e.kind == "RECONNECTION" {
                events_of.entry(e.connection_id).or_default().push(e);
            }
        }
        for events in events_of.values_mut() {
            events.sort_by(|a, b| (&a.date, a.id).cmp(&(&b.date, b.id)));
        }
        let mut reversals_of: HashMap<i64, Vec<&str>> = HashMap::new();
        for r in &export.reversals {
            reversals_of.entry(r.installation_id).or_default().push(&r.reversed_at);
        }
        Ok(History {
            settings: &export.settings,
            installations: export.installations.iter().collect(),
            installation: export.installations.iter().map(|i| (i.id, i)).collect(),
            zone_of: export.connections.iter().map(|c| (c.id, c.zone.as_deref())).collect(),
            reading: export.readings.iter().map(|r| (r.id, r)).collect(),
            readings_of,
            bill_of,
            bills: export.bills.iter().collect(),
            events_of,
            reversals_of,
            zone_changes: &export.zone_changes,
            values,
            consumption,
        })
    }

    fn check(&self, estimate: &'a Reading, bill: &'a Bill) -> Result<Outcome, Invalid> {
        if bill.void {
            return Ok(Outcome::Skipped(VOID_BILL));
        }
        if estimate.corrected_at.is_some() || bill.revised_at.is_some() {
            return Ok(Outcome::Skipped(CHANGED_ESTIMATE));
        }
        let at = View {
            time: &estimate.created_at,
            reading: estimate.id,
            bill: bill.id,
        };
        let Some(installation) = self.installation.get(&estimate.installation_id).copied() else {
            return Err(Invalid(format!(
                "reading {} is on installation {}, which is not in the export",
                estimate.id, estimate.installation_id
            )));
        };
        let month = &estimate.billing_period;
        let covered = bill.months_covered.unwrap_or(1).max(1);
        let refused = |detail: String| {
            Ok(Outcome::Found(Finding {
                reading_id: estimate.id,
                bill_id: bill.id,
                connection_id: bill.connection_id,
                period: month.clone(),
                kind: "refused",
                app: fixed::format(self.values[&estimate.id], fixed::READING),
                checker: None,
                detail,
            }))
        };

        // (A month before the meter on now was fitted is billed with its first reading.)
        if month[..7] < installation.installed_at[..7] {
            return refused(format!(
                "The meter went on in {}: this month is billed with its first reading.",
                month_name(&installation.installed_at)
            ));
        }
        let premises = self.premises(bill.connection_id, &at);
        if self.changed_since(&premises, &at) {
            return Ok(Outcome::Skipped(CHANGED_HISTORY));
        }
        // Every billing reading at the premises before this month, newest first.
        let mut earlier: Vec<&Reading> = premises
            .iter()
            .flat_map(|id| self.readings_of.get(id).into_iter().flatten().copied())
            .filter(|r| at.sees_reading(r) && r.billing_period < *month)
            .collect();
        earlier.sort_by(|a, b| (&b.billing_period, b.id).cmp(&(&a.billing_period, a.id)));

        // Counted in months of water, not estimate bills (owner's decision, 13 Nov 2026).
        let mut streak = 0;
        for r in earlier.iter().take(MAX_BACK) {
            if !r.estimated {
                break;
            }
            streak += self.bill_of.get(&r.id).and_then(|b| b.months_covered).unwrap_or(1).max(1);
        }
        let limit = self.settings.max_consecutive;
        if streak + covered > limit {
            return refused(if streak > 0 {
                format!(
                    "Already estimated {streak} {} in a row; this made {}: the meter had to be read.",
                    plural(streak, "month", "months"),
                    streak + covered
                )
            } else {
                format!("This estimate covers {covered} months without an actual reading (the limit is {limit}): the meter had to be read.")
            });
        }

        let premises_set: HashSet<i64> = premises.iter().copied().collect();
        let at_premises = |b: &Bill| {
            at.sees_bill(b)
                && self
                    .reading
                    .get(&b.reading_id)
                    .is_some_and(|r| premises_set.contains(&r.installation_id))
        };
        // Bills up to the last actual reading, estimates before it included.
        let last_actual = self
            .bills
            .iter()
            .filter(|b| at_premises(b))
            .filter(|b| !self.reading[&b.reading_id].estimated && b.billing_period < *month)
            .map(|b| b.billing_period.as_str())
            .max();
        let mut usage: Vec<&Bill> = match last_actual {
            None => Vec::new(),
            Some(last) => {
                let mut bills: Vec<&Bill> = self
                    .bills
                    .iter()
                    .copied()
                    .filter(|b| at_premises(b) && !b.void && b.billing_period.as_str() <= last)
                    .collect();
                bills.sort_by(|a, b| (&b.billing_period, b.id).cmp(&(&a.billing_period, a.id)));
                bills.truncate(self.settings.history_bills.max(1));
                bills
            }
        };
        // ... never cutting through a run of estimates: the run and the bill that settled it go together.
        for _ in 0..MAX_BACK {
            let Some(oldest) = usage.last() else { break };
            let before = earlier.iter().find(|r| r.billing_period < oldest.billing_period);
            let Some(before) = before.filter(|r| r.estimated) else { break };
            match self.bill_of.get(&before.id).filter(|b| !b.void && at.sees_bill(b)) {
                Some(b) => usage.push(b),
                None => break,
            }
        }
        if usage.is_empty() {
            return refused("There was no bill from an actual reading yet to base an estimate on.".to_owned());
        }

        let mut total = 0i128;
        let mut span = 0.0;
        for b in &usage {
            total += self.consumption[&b.id];
            let read_on = &self.reading[&b.reading_id].reading_date;
            // Every bill here is before this month, so the reading before it is among `earlier`.
            let previous = earlier.iter().find(|r| r.billing_period < b.billing_period);
            let days = previous.map(|p| days_between(&p.reading_date, read_on));
            let off = days.map_or(0, |d| self.days_off(b.connection_id, add_days(read_on, -d), read_on, &at));
            span += estimate::months_counted(days.map(|d| d as f64), off, b.months_covered.unwrap_or(1));
        }
        if estimate::too_few_days(span) {
            return refused(format!(
                "Only {} days of readings since the meter was fitted: too few to estimate from.",
                (span * estimate::DAYS_PER_MONTH).round() as i64
            ));
        }
        let Some(mut average) = estimate::monthly_average(total, span) else {
            return refused("No days of readings to estimate from.".to_owned());
        };
        let mut detail = format!(
            "Average of the last {} {} ({} months): {} m³ a month",
            usage.len(),
            plural(usage.len() as i64, "bill", "bills"),
            belbur_rules::php::float_to_string(belbur_rules::php::round(span, 1)),
            fixed::format(average, 2)
        );
        let zone = self.zone_of.get(&bill.connection_id).copied().flatten().filter(|z| !z.is_empty());
        if let Some(zone) = zone.filter(|_| self.settings.zone_adjustment) {
            match self.zone_factor(zone, month, &at)? {
                Zone::Changed => return Ok(Outcome::Skipped(CHANGED_ZONE)),
                Zone::None => {}
                Zone::Factor(factor, meters) => {
                    average = estimate::adjusted(average, factor);
                    detail += &format!(
                        ", {:+}% as the {meters} meters read in {zone} used, so {} m³ a month",
                        factor - 100,
                        fixed::format(average, 2)
                    );
                }
            }
        }
        let previous = self.previous_value(installation, month, &at);
        let value = estimate::reading(previous, average, covered);
        if value == self.values[&estimate.id] {
            return Ok(Outcome::Agrees);
        }
        detail += &format!(
            ", for {covered} {} from {}.",
            plural(covered, "month", "months"),
            fixed::format(previous, fixed::READING)
        );
        Ok(Outcome::Found(Finding {
            reading_id: estimate.id,
            bill_id: bill.id,
            connection_id: bill.connection_id,
            period: month.clone(),
            kind: "different",
            app: fixed::format(self.values[&estimate.id], fixed::READING),
            checker: Some(fixed::format(value, fixed::READING)),
            detail,
        }))
    }

    /// Every installation at the premises: this connection's, and those of the connections it took over by a
    /// change of owner, until nothing new is found (`EstimationService::premises()`).
    fn premises(&self, connection: i64, at: &View) -> Vec<i64> {
        let visible: Vec<&Installation> = self.installations.iter().copied().filter(|i| self.existed(i, at)).collect();
        let mut connections = vec![connection];
        let mut installations: Vec<&Installation> = Vec::new();
        for _ in 0..MAX_LINKS {
            installations = visible.iter().copied().filter(|i| connections.contains(&i.connection_id)).collect();
            let mut before: Vec<i64> = Vec::new();
            for x in &installations {
                let found = visible
                    .iter()
                    .filter(|y| hands_over_to(y, x) && !connections.contains(&y.connection_id))
                    .min_by_key(|y| y.id)
                    .map(|y| y.connection_id);
                if let Some(c) = found.filter(|c| !before.contains(c)) {
                    before.push(c);
                }
            }
            if before.is_empty() {
                break;
            }
            connections.extend(before);
        }
        installations.iter().map(|i| i.id).collect()
    }

    /// The installation was there when the estimate was made: recorded by then, or already holding a reading
    /// recorded before it (a clock set back, as in the app's tests, can stamp the installation later).
    fn existed(&self, installation: &Installation, at: &View) -> bool {
        installation.created_at.as_str() <= at.time
            || self
                .readings_of
                .get(&installation.id)
                .into_iter()
                .flatten()
                .any(|r| at.sees_reading(r))
    }

    /// The meter's own last billing reading before this month, through changes of owner, or where it started.
    fn previous_value(&self, installation: &Installation, month: &str, at: &View) -> i128 {
        let mut chain = vec![installation.id];
        let mut current = installation;
        while chain.len() < MAX_LINKS {
            let previous = self
                .installations
                .iter()
                .copied()
                .filter(|y| self.existed(y, at) && !chain.contains(&y.id) && hands_over_to(y, current))
                .max_by_key(|y| y.id);
            let Some(previous) = previous else { break };
            chain.push(previous.id);
            current = previous;
        }
        chain
            .iter()
            .flat_map(|id| self.readings_of.get(id).into_iter().flatten().copied())
            .filter(|r| at.sees_reading(r) && r.billing_period.as_str() < month)
            .max_by(|a, b| (&a.billing_period, a.id).cmp(&(&b.billing_period, b.id)))
            .map_or_else(
                || reading_units(&installation.initial_reading, "").unwrap_or(0),
                |r| self.values[&r.id],
            )
    }

    /// Anything at the premises the estimate counted from, changed after it was made.
    fn changed_since(&self, premises: &[i64], at: &View) -> bool {
        premises.iter().any(|id| {
            self.reversals_of.get(id).into_iter().flatten().any(|when| *when > at.time)
                || self
                    .readings_of
                    .get(id)
                    .into_iter()
                    .flatten()
                    .any(|r| at.sees_reading(r) && self.changed_after(r, at))
        })
    }

    fn changed_after(&self, reading: &Reading, at: &View) -> bool {
        reading.corrected_at.as_deref().is_some_and(|t| t > at.time)
            || self
                .bill_of
                .get(&reading.id)
                .is_some_and(|b| b.revised_at.as_deref().is_some_and(|t| t > at.time) || (b.void && b.updated_at.as_str() > at.time))
    }

    /// Days in [from, to) the connection was disconnected (`EstimationService::daysOff()`).
    fn days_off(&self, connection: i64, from: String, to: &str, at: &View) -> i64 {
        let mut off = 0;
        let mut off_since: Option<&str> = None;
        for event in self.events_of.get(&connection).into_iter().flatten() {
            if event.date.as_str() >= to || event.created_at.as_str() > at.time {
                continue;
            }
            if event.kind == "DISCONNECTION" {
                off_since.get_or_insert(&event.date);
            } else if let Some(since) = off_since.take() {
                let start = since.max(from.as_str());
                off += days_between(start, &event.date).max(0);
            }
        }
        if let Some(since) = off_since {
            let start = since.max(from.as_str());
            off += days_between(start, to).max(0);
        }
        off
    }

    /// `ZoneAdjustment::for()`: how the meters read in the zone this month used water against their usual.
    fn zone_factor(&self, zone: &str, month: &str, at: &View) -> Result<Zone, Invalid> {
        if self.zone_changes.iter().any(|c| c.zone == zone && c.at.as_str() > at.time) {
            return Ok(Zone::Changed);
        }
        let used = |b: &Bill| self.consumption[&b.id] as f64 / 1e4 / b.months_covered.unwrap_or(1).max(1) as f64;
        let actual = |b: &&&Bill| at.sees_bill(b) && !b.void && self.reading.get(&b.reading_id).is_some_and(|r| !r.estimated);
        let mut ratios = Vec::new();
        for now in self.bills.iter().filter(actual).filter(|b| b.billing_period == month) {
            if self.zone_of.get(&now.connection_id).copied().flatten() != Some(zone) {
                continue;
            }
            let installation = self.reading[&now.reading_id].installation_id;
            let mut before: Vec<&Bill> = self
                .bills
                .iter()
                .filter(actual)
                .copied()
                .filter(|b| b.billing_period.as_str() < month && self.reading[&b.reading_id].installation_id == installation)
                .collect();
            if [*now]
                .iter()
                .chain(before.iter())
                .any(|b| self.changed_after(self.reading[&b.reading_id], at))
            {
                return Ok(Zone::Changed);
            }
            before.sort_by(|a, b| (&b.billing_period, b.id).cmp(&(&a.billing_period, a.id)));
            before.truncate(self.settings.history_bills.max(1));
            if before.is_empty() {
                continue;
            }
            let usual = before.iter().map(|b| used(b)).sum::<f64>() / before.len() as f64;
            if usual > 0.0 {
                ratios.push(used(now) / usual);
            }
        }
        let meters = ratios.len();
        Ok(
            match estimate::zone_factor(&ratios, self.settings.zone_min_meters, self.settings.zone_max_change) {
                Some(factor) => Zone::Factor(factor, meters),
                None => Zone::None,
            },
        )
    }
}

enum Zone {
    None,
    Factor(i64, usize),
    Changed,
}

/// What the app could see when it made an estimate: readings and bills recorded before it (ids only grow), and
/// other records by then.
struct View<'a> {
    time: &'a str,
    reading: i64,
    bill: i64,
}

impl View<'_> {
    fn sees_reading(&self, r: &Reading) -> bool {
        r.id < self.reading
    }

    fn sees_bill(&self, b: &Bill) -> bool {
        b.id < self.bill
    }
}

/// `y` was taken off on the day `x` went on, by a change of owner, at the reading `x` started from.
fn hands_over_to(y: &Installation, x: &Installation) -> bool {
    y.meter_id == x.meter_id
        && y.owner_change
        && y.removed_at.as_deref() == Some(x.installed_at.as_str())
        && y.final_reading.as_deref().and_then(|f| fixed::parse(f, fixed::READING)) == fixed::parse(&x.initial_reading, fixed::READING)
}

fn reading_units(text: &str, field: &str) -> Result<i128, Invalid> {
    fixed::parse(text, fixed::READING).ok_or_else(|| Invalid(format!("{field} {text:?} is not a reading")))
}

fn plural(n: i64, one: &'static str, many: &'static str) -> &'static str {
    if n == 1 { one } else { many }
}

/// A calendar date "YYYY-MM-DD" as days since 1970-01-01.
fn date(text: &str) -> Result<i64, Invalid> {
    let bad = || Invalid(format!("{text:?} is not a date"));
    let b = text.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return Err(bad());
    }
    let (y, m, d) = (
        text[0..4].parse::<i64>().map_err(|_| bad())?,
        text[5..7].parse::<i64>().map_err(|_| bad())?,
        text[8..10].parse::<i64>().map_err(|_| bad())?,
    );
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return Err(bad());
    }
    Ok(days_from_civil(y, m, d))
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> String {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Days from `a` to `b` (dates already checked when the export was read).
fn days_between(a: &str, b: &str) -> i64 {
    date(b).unwrap_or(0) - date(a).unwrap_or(0)
}

fn add_days(day: &str, days: i64) -> String {
    civil_from_days(date(day).unwrap_or(0) + days)
}

fn month_name(day: &str) -> String {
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
    let month: usize = day[5..7].parse().unwrap_or(1);
    format!("{} {}", MONTHS[month.clamp(1, 12) - 1], &day[0..4])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_calendar_days() {
        assert_eq!(days_between("2026-10-31", "2026-11-30"), 30);
        assert_eq!(days_between("2024-02-28", "2024-03-01"), 2);
        assert_eq!(add_days("2026-03-01", -1), "2026-02-28");
        assert_eq!(civil_from_days(date("2026-12-22").unwrap()), "2026-12-22");
        assert!(date("2026-13-01").is_err());
    }
}
