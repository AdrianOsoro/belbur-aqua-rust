//! `ledger-seal [--json] <export.json | ->`: checks the chain and the records, and seals tonight.
//! `ledger-seal verify [--json] <nights.json> <copies.txt> [accepted.txt]`: checks the sealed nights against the copies
//! of their roots kept off the server.
//! Exit 0: the chain holds and nothing changed outside the app; 1: something to look at; 2: bad input or usage.

use ledger_seal::verify::{Nights, Verdict, read_witnesses, verify};
use ledger_seal::{Export, seal};
use std::io::Read;
use std::process::ExitCode;

const USAGE: &str =
    "usage: ledger-seal [--json] <export.json | ->\n       ledger-seal verify [--json] <nights.json> <copies.txt> [accepted.txt]";

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "verify") {
        return match run_verify(&args[1..]) {
            Ok(ok) => ExitCode::from(if ok { 0 } else { 1 }),
            Err(e) => {
                eprintln!("{e}\n{USAGE}");
                ExitCode::from(2)
            }
        };
    }
    let json = args.first().is_some_and(|a| a == "--json");
    if json {
        args.remove(0);
    }
    let [path] = args.as_slice() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let mut text = String::new();
    let read = if path == "-" {
        std::io::stdin().read_to_string(&mut text).map(|_| ())
    } else {
        std::fs::read_to_string(path).map(|t| text = t)
    };
    if read.is_err() {
        eprintln!("Could not read {path}.\n{USAGE}");
        return ExitCode::from(2);
    }
    let export: Export = match serde_json::from_str(&text) {
        Ok(export) => export,
        Err(e) => {
            eprintln!("Not a ledger export: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let report = match seal(&export) {
        Ok(report) => report,
        Err(e) => {
            eprintln!("{}\n{USAGE}", e.0);
            return ExitCode::from(2);
        }
    };
    if json {
        println!("{}", serde_json::to_string(&report).expect("a report serialises"));
    } else {
        println!("Ledger {}: {}", report.sealed_on, report.fingerprint);
        match &report.broken_on {
            Some(on) => println!("The chain was rewritten from {on}: earlier fingerprints no longer follow."),
            None => println!("The chain holds."),
        }
        println!(
            "{} records: {} new, {} corrected through the app.",
            report.records, report.new, report.explained
        );
        for finding in &report.findings {
            println!("{} {} since {} (outside the app)", finding.key, finding.kind, finding.sealed_on);
        }
    }
    ExitCode::from(if report.chain_ok && report.findings.is_empty() { 0 } else { 1 })
}

fn run_verify(args: &[String]) -> Result<bool, String> {
    let json = args.first().is_some_and(|a| a == "--json");
    let (nights, copies, accepted) = match &args[usize::from(json)..] {
        [nights, copies] => (nights, copies, None),
        [nights, copies, accepted] => (nights, copies, Some(accepted)),
        _ => return Err("verify needs the nights and the copies.".into()),
    };
    let read = |path: &String| std::fs::read_to_string(path).map_err(|_| format!("Could not read {path}."));
    let nights: Nights = serde_json::from_str(&read(nights)?).map_err(|e| format!("Not a list of nights: {e}"))?;
    let copies = read_witnesses(&read(copies)?).map_err(|e| e.0)?;
    let accepted = match accepted {
        Some(path) => read_witnesses(&read(path)?).map_err(|e| e.0)?,
        None => Default::default(),
    };
    let verdict = verify(&nights, &copies, &accepted).map_err(|e| e.0)?;
    if json {
        println!("{}", serde_json::to_string(&verdict).expect("a verdict serialises"));
    } else {
        print!("{}", describe(&verdict));
    }
    Ok(verdict.ok())
}

/// Plain sentences: they go into the report staff read on the Backups page.
fn describe(verdict: &Verdict) -> String {
    let mut text = String::new();
    if let Some(on) = &verdict.broken_on {
        text += &format!("The sealed nights no longer follow on from each other, from {on}.\n");
    }
    for problem in &verdict.problems {
        text += &match problem.kind {
            "missing" => format!("The night of {} was sealed, but the app no longer has it.\n", problem.sealed_on),
            _ => format!("The night of {} is not as it was sealed.\n", problem.sealed_on),
        };
    }
    text + &format!("{} of {} sealed nights match their copies.\n", verdict.confirmed, verdict.nights)
}
