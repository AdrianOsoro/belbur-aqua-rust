//! Tamper-evident money records. Every night belbur-aqua exports its bills, payments and adjustments (their money
//! facts only), the fingerprints of every earlier night, and which records its own trail explains (a bill corrected
//! through a bill revision since the last seal). This tool, independently of the app:
//!
//! 1. **checks the chain**: each night's fingerprint covers the night before and that night's changes, so rewriting
//!    any past night changes every fingerprint after it, and they no longer match the ones texted to staff phones;
//! 2. **compares every record with its sealed version**: a record changed without the app's own trail, or deleted, is
//!    a finding ("changed outside the app");
//! 3. **seals tonight**: the new and changed records (deleted ones as `-`), and tonight's fingerprint.
//!
//! A record's hash is SHA-256 of its key and its fields sorted by name, one `name=value` line each (values escaped),
//! so it never depends on the order fields arrive in. A night's root is SHA-256 of the night before's root, the
//! date and its changes sorted by key. The fingerprint staff see is the root's first eight hex digits, "7F3A-91C2".
//! No database, no network.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub mod verify;

pub const FORMAT: u32 = 1;
/// What a deleted record's hash becomes in a night's changes.
pub const DELETED: &str = "-";

#[derive(Debug, Deserialize)]
pub struct Export {
    pub format: u32,
    /// Tonight, "2026-12-03".
    pub sealed_on: String,
    /// Every earlier night, oldest first.
    #[serde(default)]
    pub days: Vec<Day>,
    pub records: Vec<Record>,
    /// Records the app's own trail explains changing since the last seal (e.g. "bill:12" after a bill revision).
    #[serde(default)]
    pub explained: Vec<String>,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct Day {
    pub sealed_on: String,
    pub root: String,
    /// Record key → its hash that night (DELETED once gone).
    pub changes: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
pub struct Record {
    /// "bill:12", "payment:7", "adjustment:3".
    pub key: String,
    /// Its money facts as the app stores them (strings, or null).
    pub fields: BTreeMap<String, Option<String>>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Finding {
    pub key: String,
    /// "changed" (outside the app's own trail) or "deleted".
    pub kind: &'static str,
    /// The night it was last sealed.
    pub sealed_on: String,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub format: u32,
    pub sealed_on: String,
    /// Every earlier night's fingerprint still follows from its changes.
    pub chain_ok: bool,
    /// The first night whose stored fingerprint no longer follows (the chain was rewritten from there).
    pub broken_on: Option<String>,
    pub root: String,
    pub fingerprint: String,
    pub records: usize,
    pub new: usize,
    pub explained: usize,
    pub findings: Vec<Finding>,
    /// Tonight's changes, to store as tonight's day.
    pub changes: BTreeMap<String, String>,
}

#[derive(Debug, PartialEq)]
pub struct Invalid(pub String);

/// SHA-256 of a record: its key, then its fields sorted by name, one escaped `name=value` line each (null: `name`
/// alone, so null and "" differ).
pub fn record_hash(key: &str, fields: &BTreeMap<String, Option<String>>) -> String {
    let mut hasher = Sha256::new();
    hasher.update(escape(key));
    hasher.update(b"\n");
    for (name, value) in fields {
        hasher.update(escape(name));
        if let Some(value) = value {
            hasher.update(b"=");
            hasher.update(escape(value));
        }
        hasher.update(b"\n");
    }
    hex(&hasher.finalize())
}

/// A night's root: the night before's root, the date, then its changes sorted by key ("key=hash" lines).
pub fn day_root(previous: &str, sealed_on: &str, changes: &BTreeMap<String, String>) -> String {
    let mut hasher = Sha256::new();
    hasher.update(previous.as_bytes());
    hasher.update(b"\n");
    hasher.update(sealed_on.as_bytes());
    hasher.update(b"\n");
    for (key, hash) in changes {
        hasher.update(escape(key));
        hasher.update(b"=");
        hasher.update(hash.as_bytes());
        hasher.update(b"\n");
    }
    hex(&hasher.finalize())
}

/// "7f3a91c2…" → "7F3A-91C2": short enough to text and read out, long enough that a forged chain matching it by
/// chance is about one in four billion.
pub fn fingerprint(root: &str) -> String {
    let head = root.get(..8).unwrap_or(root).to_uppercase();
    format!("{}-{}", &head[..4.min(head.len())], &head[4.min(head.len())..])
}

/// The first night whose root does not follow from the night before and its changes; refuses nights out of order.
pub fn broken_on(days: &[Day]) -> Result<Option<String>, Invalid> {
    let (mut previous, mut last_date) = ("", "");
    let mut broken = None;
    for day in days {
        if !is_date(&day.sealed_on) || day.sealed_on.as_str() <= last_date {
            return Err(Invalid(format!("days must be dates in order, not {:?}", day.sealed_on)));
        }
        last_date = &day.sealed_on;
        if broken.is_none() && day_root(previous, &day.sealed_on, &day.changes) != day.root {
            broken = Some(day.sealed_on.clone());
        }
        previous = &day.root;
    }
    Ok(broken)
}

pub fn seal(export: &Export) -> Result<Report, Invalid> {
    if export.format != FORMAT {
        return Err(Invalid(format!("this reads export format {FORMAT}, not {}", export.format)));
    }
    if !is_date(&export.sealed_on) {
        return Err(Invalid(format!("sealed_on {:?} is not a date", export.sealed_on)));
    }
    // 1. The chain: each stored root must follow from the one before and that night's changes.
    let broken_on = broken_on(&export.days)?;
    if let Some(day) = export.days.last()
        && day.sealed_on >= export.sealed_on
    {
        return Err(Invalid(format!("{} is not before tonight ({})", day.sealed_on, export.sealed_on)));
    }
    let previous = export.days.last().map_or("", |day| day.root.as_str());
    // 2. Each record against its latest sealed hash (from the chain, not a separate list that could be edited).
    let mut sealed: BTreeMap<&str, (&str, &str)> = BTreeMap::new();
    for day in &export.days {
        for (key, hash) in &day.changes {
            sealed.insert(key, (hash, &day.sealed_on));
        }
    }
    let explained: BTreeSet<&str> = export.explained.iter().map(String::as_str).collect();
    let mut seen = BTreeSet::new();
    let (mut changes, mut findings) = (BTreeMap::new(), Vec::new());
    let (mut new, mut explained_count) = (0, 0);
    for record in &export.records {
        if !seen.insert(record.key.as_str()) {
            return Err(Invalid(format!("record {:?} is exported twice", record.key)));
        }
        let hash = record_hash(&record.key, &record.fields);
        match sealed.get(record.key.as_str()) {
            None => new += 1,
            Some((old, _)) if *old == hash => continue,
            Some(_) if explained.contains(record.key.as_str()) => explained_count += 1,
            Some((_, on)) => findings.push(Finding {
                key: record.key.clone(),
                kind: "changed",
                sealed_on: (*on).to_owned(),
            }),
        }
        changes.insert(record.key.clone(), hash);
    }
    for (key, (hash, on)) in &sealed {
        if *hash != DELETED && !seen.contains(key) {
            findings.push(Finding {
                key: (*key).to_owned(),
                kind: "deleted",
                sealed_on: (*on).to_owned(),
            });
            changes.insert((*key).to_owned(), DELETED.to_owned());
        }
    }
    // 3. Tonight.
    let root = day_root(previous, &export.sealed_on, &changes);
    Ok(Report {
        format: FORMAT,
        sealed_on: export.sealed_on.clone(),
        chain_ok: broken_on.is_none(),
        broken_on,
        fingerprint: fingerprint(&root),
        root,
        records: export.records.len(),
        new,
        explained: explained_count,
        findings,
        changes,
    })
}

/// Newlines and backslashes escaped, so no value can pass for a line boundary.
fn escape(text: &str) -> Vec<u8> {
    text.replace('\\', "\\\\").replace('\n', "\\n").replace('\r', "\\r").into_bytes()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn is_date(text: &str) -> bool {
    let b = text.as_bytes();
    b.len() == 10 && b[4] == b'-' && b[7] == b'-' && b.iter().enumerate().all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(pairs: &[(&str, Option<&str>)]) -> BTreeMap<String, Option<String>> {
        pairs.iter().map(|(k, v)| ((*k).to_owned(), v.map(str::to_owned))).collect()
    }

    fn record(key: &str, amount: &str) -> Record {
        Record {
            key: key.into(),
            fields: fields(&[("amount", Some(amount)), ("customer_id", Some("7"))]),
        }
    }

    fn export(on: &str, days: Vec<Day>, records: Vec<Record>, explained: &[&str]) -> Export {
        Export {
            format: 1,
            sealed_on: on.into(),
            days,
            records,
            explained: explained.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    /// Seal a night and return it as a stored day.
    fn night(on: &str, days: &[Day], records: Vec<Record>, explained: &[&str]) -> (Report, Day) {
        let report = seal(&export(on, days.to_vec(), records, explained)).unwrap();
        let day = Day {
            sealed_on: on.into(),
            root: report.root.clone(),
            changes: report.changes.clone(),
        };
        (report, day)
    }

    #[test]
    fn hashes_records_whatever_order_their_fields_arrive_in_and_tells_null_from_empty() {
        let a = fields(&[("amount", Some("12.00")), ("paid_at", Some("2026-12-03"))]);
        let b: BTreeMap<_, _> = a.clone().into_iter().rev().collect();
        assert_eq!(record_hash("payment:1", &a), record_hash("payment:1", &b));
        assert_ne!(
            record_hash("x", &fields(&[("note", None)])),
            record_hash("x", &fields(&[("note", Some(""))]))
        );
        // A value cannot pass for the next line.
        assert_ne!(
            record_hash("x", &fields(&[("a", Some("1\nb=2"))])),
            record_hash("x", &fields(&[("a", Some("1")), ("b", Some("2"))]))
        );
    }

    #[test]
    fn seals_the_first_night_then_only_what_changed() {
        let (first, day1) = night(
            "2026-12-01",
            &[],
            vec![record("bill:1", "100.00"), record("payment:1", "50.00")],
            &[],
        );
        assert_eq!((first.new, first.changes.len(), first.findings.len()), (2, 2, 0));
        assert!(first.chain_ok);
        assert_eq!(first.fingerprint.len(), 9);
        // Next night: one new payment, nothing else changed.
        let (second, _) = night(
            "2026-12-02",
            &[day1],
            vec![
                record("bill:1", "100.00"),
                record("payment:1", "50.00"),
                record("payment:2", "20.00"),
            ],
            &[],
        );
        assert_eq!((second.new, second.changes.len(), second.findings.len()), (1, 1, 0));
        assert_ne!(second.root, first.root);
    }

    #[test]
    fn finds_a_record_changed_outside_the_app_but_not_one_its_trail_explains() {
        let (_, day1) = night("2026-12-01", &[], vec![record("bill:1", "100.00"), record("bill:2", "80.00")], &[]);
        // bill:1 corrected through a bill revision (explained); bill:2 changed in the database by hand.
        let (report, _) = night(
            "2026-12-02",
            &[day1],
            vec![record("bill:1", "90.00"), record("bill:2", "8.00")],
            &["bill:1"],
        );
        assert_eq!(report.explained, 1);
        assert_eq!(
            report.findings,
            vec![Finding {
                key: "bill:2".into(),
                kind: "changed",
                sealed_on: "2026-12-01".into()
            }]
        );
        // Both are sealed as they are now, so tomorrow does not report bill:2 again.
        assert_eq!(report.changes.len(), 2);
    }

    #[test]
    fn finds_a_deleted_record_once() {
        let (_, day1) = night(
            "2026-12-01",
            &[],
            vec![record("payment:1", "50.00"), record("payment:2", "20.00")],
            &[],
        );
        let (report, day2) = night("2026-12-02", std::slice::from_ref(&day1), vec![record("payment:1", "50.00")], &[]);
        assert_eq!(
            report.findings,
            vec![Finding {
                key: "payment:2".into(),
                kind: "deleted",
                sealed_on: "2026-12-01".into()
            }]
        );
        assert_eq!(report.changes.get("payment:2").map(String::as_str), Some(DELETED));
        let (third, _) = night("2026-12-03", &[day1, day2], vec![record("payment:1", "50.00")], &[]);
        assert!(third.findings.is_empty());
    }

    #[test]
    fn finds_a_rewritten_night_from_the_first_one_that_no_longer_follows() {
        let (_, day1) = night("2026-12-01", &[], vec![record("bill:1", "100.00")], &[]);
        let (_, day2) = night(
            "2026-12-02",
            std::slice::from_ref(&day1),
            vec![record("bill:1", "100.00"), record("bill:2", "5.00")],
            &[],
        );
        let (_, day3) = night(
            "2026-12-03",
            &[day1.clone(), day2.clone()],
            vec![record("bill:1", "100.00"), record("bill:2", "5.00"), record("bill:3", "1.00")],
            &[],
        );
        // Someone hid a change: bill:1 edited to 10.00 and night 1's sealed hash rewritten to match it.
        let mut forged = day1.clone();
        forged
            .changes
            .insert("bill:1".into(), record_hash("bill:1", &record("bill:1", "10.00").fields));
        let report = seal(&export(
            "2026-12-04",
            vec![forged, day2, day3],
            vec![record("bill:1", "10.00")],
            &[],
        ))
        .unwrap();
        assert!(!report.chain_ok);
        assert_eq!(report.broken_on.as_deref(), Some("2026-12-01"));
    }

    #[test]
    fn makes_a_short_fingerprint() {
        assert_eq!(fingerprint("7f3a91c2deadbeef"), "7F3A-91C2");
    }

    #[test]
    fn refuses_what_it_cannot_trust() {
        assert!(
            seal(&Export {
                format: 2,
                ..export("2026-12-01", vec![], vec![], &[])
            })
            .is_err()
        );
        assert!(seal(&export("3 Dec", vec![], vec![], &[])).is_err());
        assert!(
            seal(&export(
                "2026-12-01",
                vec![],
                vec![record("bill:1", "1"), record("bill:1", "2")],
                &[]
            ))
            .is_err()
        );
        let day = Day {
            sealed_on: "2026-12-05".into(),
            root: String::new(),
            changes: BTreeMap::new(),
        };
        assert!(
            seal(&export("2026-12-01", vec![day], vec![], &[])).is_err(),
            "a night after tonight"
        );
    }
}
