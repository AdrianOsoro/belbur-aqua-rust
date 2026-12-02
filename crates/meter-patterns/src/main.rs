//! `meter-patterns [--json] <export.json | ->`
//!
//! Reads `php artisan meters:export-history` output and lists swapped digits, sustained drops and steady
//! climbs. Exit 0: nothing found. Exit 1: findings (listed). Exit 2: the export could not be read.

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
        return trouble("usage: meter-patterns [--json] <export.json | ->");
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
    let export: meter_patterns::Export = match serde_json::from_str(&text) {
        Ok(export) => export,
        Err(error) => return trouble(&format!("{path} is not a meter history export: {error}")),
    };
    let report = match meter_patterns::check(&export) {
        Ok(report) => report,
        Err(meter_patterns::Invalid(message)) => return trouble(&message),
    };
    if json {
        println!("{}", serde_json::to_string_pretty(&report).expect("a report always serialises"));
    } else if report.findings.is_empty() {
        println!("{} meters checked: nothing found.", report.installations_checked);
    } else {
        println!(
            "{} meters checked: {} findings.\n",
            report.installations_checked,
            report.findings.len()
        );
        for f in &report.findings {
            println!("{}  [{}]\n  {}\n", f.reference, f.kind, f.detail);
        }
    }
    if report.findings.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn trouble(message: &str) -> ExitCode {
    eprintln!("meter-patterns: {message}");
    ExitCode::from(2)
}
