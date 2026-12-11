//! `ledger-seal verify`: the app's sealed nights against copies kept where the app's server cannot delete them.
//!
//! The chain alone cannot show that nights were removed, or that it was all rewritten to match: what is left still
//! follows. So after each night the backup copies that night's root to storage the server may add to but not delete
//! from, one object a night named by its date and root. Every copy must still be in the app's chain. A root that is
//! changed later only adds a second copy for that date, and the first one still gives it away.

use crate::{Day, Invalid, broken_on, is_date};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// The app's sealed nights, as `ledger_seal_days` holds them.
#[derive(Debug, Deserialize)]
pub struct Nights {
    pub format: u32,
    pub days: Vec<Day>,
}

/// A night's root as it was copied away: (date, root).
pub type Witness = (String, String);

#[derive(Debug, PartialEq, Serialize)]
pub struct Problem {
    pub sealed_on: String,
    /// "missing" (the app no longer has that night) or "different" (it has another root for it).
    pub kind: &'static str,
}

#[derive(Debug, Serialize)]
pub struct Verdict {
    /// Nights the app has.
    pub nights: usize,
    /// Of those, how many a copy confirms.
    pub confirmed: usize,
    /// Nights the app has with no copy at all: not yet copied, or a copy that failed. Not a problem on its own.
    pub uncopied: Vec<String>,
    /// The first night whose root does not follow from the night before and its changes.
    pub broken_on: Option<String>,
    pub problems: Vec<Problem>,
}

impl Verdict {
    pub fn ok(&self) -> bool {
        self.broken_on.is_none() && self.problems.is_empty()
    }
}

/// "2026-12-03 <64 hex digits>" a line; blank lines and lines starting with # are skipped.
pub fn read_witnesses(text: &str) -> Result<BTreeSet<Witness>, Invalid> {
    let mut witnesses = BTreeSet::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        match line.split_once(' ') {
            Some((on, root)) if is_date(on) && is_root(root) => {
                witnesses.insert((on.to_owned(), root.to_owned()));
            }
            _ => return Err(Invalid(format!("{line:?} is not a date and a root"))),
        }
    }
    Ok(witnesses)
}

/// `accepted`: copies known to be out of date for a good reason (the database was restored from a backup), which an
/// administrator of the server has listed. Each is for one date and root, so it excuses nothing else.
pub fn verify(nights: &Nights, witnesses: &BTreeSet<Witness>, accepted: &BTreeSet<Witness>) -> Result<Verdict, Invalid> {
    if nights.format != crate::FORMAT {
        return Err(Invalid(format!("this reads format {}, not {}", crate::FORMAT, nights.format)));
    }
    let broken = broken_on(&nights.days)?;
    let roots: BTreeMap<&str, &str> = nights.days.iter().map(|d| (d.sealed_on.as_str(), d.root.as_str())).collect();
    let mut confirmed = BTreeSet::new();
    let mut copied = BTreeSet::new();
    let mut problems = Vec::new();
    for witness in witnesses {
        let (on, root) = (witness.0.as_str(), witness.1.as_str());
        copied.insert(on);
        let kind = match roots.get(on) {
            Some(ours) if *ours == root => {
                confirmed.insert(on);
                continue;
            }
            _ if accepted.contains(witness) => continue,
            Some(_) => "different",
            None => "missing",
        };
        problems.push(Problem {
            sealed_on: on.to_owned(),
            kind,
        });
    }
    Ok(Verdict {
        nights: nights.days.len(),
        confirmed: confirmed.len(),
        uncopied: roots.keys().filter(|on| !copied.contains(*on)).map(|on| (*on).to_owned()).collect(),
        broken_on: broken,
        problems,
    })
}

fn is_root(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::day_root;

    /// Three honest nights, payment:1 sealed at `amount_hash` on the first.
    fn chain(first_hash: &str) -> Vec<Day> {
        let mut previous = String::new();
        ["2026-12-01", "2026-12-02", "2026-12-03"]
            .iter()
            .enumerate()
            .map(|(i, on)| {
                let hash = if i == 0 { first_hash.to_owned() } else { "a".repeat(64) };
                let changes = BTreeMap::from([(format!("payment:{}", i + 1), hash)]);
                previous = day_root(&previous, on, &changes);
                Day {
                    sealed_on: (*on).to_owned(),
                    root: previous.clone(),
                    changes,
                }
            })
            .collect()
    }

    fn copies(days: &[Day]) -> BTreeSet<Witness> {
        days.iter().map(|d| (d.sealed_on.clone(), d.root.clone())).collect()
    }

    fn nights(days: &[Day]) -> Nights {
        Nights {
            format: 1,
            days: days.to_vec(),
        }
    }

    fn check(days: &[Day], witnesses: &BTreeSet<Witness>) -> Verdict {
        verify(&nights(days), witnesses, &BTreeSet::new()).unwrap()
    }

    fn found(verdict: &Verdict) -> Vec<(&str, &str)> {
        verdict.problems.iter().map(|p| (p.sealed_on.as_str(), p.kind)).collect()
    }

    #[test]
    fn passes_nights_that_match_their_copies_and_one_not_copied_yet() {
        let days = chain(&"1".repeat(64));
        let verdict = check(&days, &copies(&days[..2]));
        assert!(verdict.ok());
        assert_eq!((verdict.nights, verdict.confirmed), (3, 2));
        assert_eq!(verdict.uncopied, ["2026-12-03"]);
        assert!(check(&[], &BTreeSet::new()).ok());
    }

    /// What the chain cannot see: each of these is a chain that holds.
    #[test]
    fn finds_removed_nights() {
        let days = chain(&"1".repeat(64));
        let witnesses = copies(&days);
        let newest = check(&days[..2], &witnesses);
        assert_eq!(
            (newest.broken_on.as_deref(), found(&newest)),
            (None, vec![("2026-12-03", "missing")])
        );
        let all = check(&[], &witnesses);
        assert_eq!(all.problems.len(), 3);
        assert!(!all.ok());
    }

    #[test]
    fn finds_a_history_rewritten_from_the_start_even_once_it_is_copied_too() {
        let honest = chain(&"1".repeat(64));
        let forged = chain(&"2".repeat(64));
        let every_night: Vec<_> = ["2026-12-01", "2026-12-02", "2026-12-03"]
            .iter()
            .map(|on| (*on, "different"))
            .collect();
        let verdict = check(&forged, &copies(&honest));
        assert_eq!((verdict.broken_on.as_deref(), found(&verdict)), (None, every_night.clone()));
        let both: BTreeSet<_> = copies(&honest).union(&copies(&forged)).cloned().collect();
        assert_eq!(found(&check(&forged, &both)), every_night);
    }

    #[test]
    fn finds_a_chain_that_does_not_follow_without_any_copy() {
        let mut days = chain(&"1".repeat(64));
        days[1].changes.insert("payment:9".into(), "b".repeat(64));
        assert_eq!(check(&days, &BTreeSet::new()).broken_on.as_deref(), Some("2026-12-02"));
    }

    #[test]
    fn an_accepted_copy_excuses_only_that_night_and_root() {
        let days = chain(&"1".repeat(64));
        let witnesses = copies(&days);
        let last = BTreeSet::from([(days[2].sealed_on.clone(), days[2].root.clone())]);
        assert!(verify(&nights(&days[..2]), &witnesses, &last).unwrap().ok());
        assert_eq!(
            found(&verify(&nights(&days[..1]), &witnesses, &last).unwrap()),
            [("2026-12-02", "missing")]
        );
    }

    #[test]
    fn reads_copies_and_refuses_anything_else() {
        let root = "0f".repeat(32);
        assert_eq!(read_witnesses(&format!("# copies\n\n2026-12-01 {root}\n")).unwrap().len(), 1);
        for bad in [
            format!("2026-12-01{root}"),
            "2026-12-01 abc".into(),
            format!("yesterday {root}"),
            format!("2026-12-01 {}", root.to_uppercase()),
        ] {
            assert!(read_witnesses(&bad).is_err(), "{bad:?}");
        }
    }
}
