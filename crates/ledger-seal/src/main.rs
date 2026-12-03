//! `ledger-seal [--json] <export.json | ->`: checks the chain and the records, and seals tonight.
//! Exit 0: the chain holds and nothing changed outside the app; 1: something to look at; 2: bad input or usage.

use ledger_seal::{Export, seal};
use std::io::Read;
use std::process::ExitCode;

const USAGE: &str = "usage: ledger-seal [--json] <export.json | ->";

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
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
