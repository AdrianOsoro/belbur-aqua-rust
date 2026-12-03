//! `meter-health [--json] <export.json | ->`
//!
//! Reads `php artisan meters:export-health` output and scores every meter, replace first at the top.
//! Exit 0: every meter scored 0. Exit 1: some meter has a reason to look at it (listed). Exit 2: the export
//! could not be read.

use std::io::Read;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut json = false;
    let mut path = None;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--json" => json = true,
            _ if path.is_none() && (arg == "-" || !arg.starts_with("--")) => path = Some(arg),
            _ => return trouble(&format!("unexpected argument {arg:?}")),
        }
    }
    let Some(path) = path else {
        return trouble("usage: meter-health [--json] <export.json | ->");
    };
    let mut text = String::new();
    let read = if path == "-" {
        std::io::stdin().read_to_string(&mut text).map(|_| ())
    } else {
        std::fs::read_to_string(&path).map(|t| text = t)
    };
    if let Err(error) = read {
        return trouble(&format!("cannot read {path}: {error}"));
    }
    let export: meter_health::Export = match serde_json::from_str(&text) {
        Ok(export) => export,
        Err(error) => return trouble(&format!("{path} is not a meter health export: {error}")),
    };
    let report = match meter_health::assess(&export) {
        Ok(report) => report,
        Err(meter_health::Invalid(message)) => return trouble(&message),
    };
    let scored = report.meters.iter().filter(|m| m.score > 0).count();
    if json {
        println!("{}", serde_json::to_string_pretty(&report).expect("a report always serialises"));
    } else {
        println!(
            "{} meters assessed as of {}: {} with a reason to look at them (median {} months of bills).\n",
            report.meters_assessed, report.as_of, scored, report.history.median_months
        );
        for m in report.meters.iter().filter(|m| m.score > 0) {
            println!("{:>4}. {}  score {} ({})", m.rank, m.reference, m.score, m.band);
            for r in &m.reasons {
                println!("      +{:<3} {}", r.points, r.detail);
            }
        }
    }
    if scored == 0 { ExitCode::SUCCESS } else { ExitCode::from(1) }
}

fn trouble(message: &str) -> ExitCode {
    eprintln!("meter-health: {message}");
    ExitCode::from(2)
}
