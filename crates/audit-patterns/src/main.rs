//! `audit-patterns [--json] <export.json | ->`
//!
//! Reads `php artisan audit:export-actions` output and lists staff actions worth a look. Exit 0: nothing found.
//! Exit 1: findings (listed). Exit 2: the export could not be read, or bad usage.

use std::io::Read;
use std::process::ExitCode;

const USAGE: &str = "usage: audit-patterns [--json] <export.json | ->";

fn main() -> ExitCode {
    let mut json = false;
    let mut path = None;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--json" => json = true,
            _ if path.is_none() && (arg == "-" || !arg.starts_with("--")) => path = Some(arg),
            _ => return trouble(&format!("unexpected argument {arg:?}\n{USAGE}")),
        }
    }
    let Some(path) = path else {
        return trouble(USAGE);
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
    let export: audit_patterns::Export = match serde_json::from_str(&text) {
        Ok(export) => export,
        Err(error) => return trouble(&format!("{path} is not a staff actions export: {error}")),
    };
    let report = match audit_patterns::check(&export) {
        Ok(report) => report,
        Err(audit_patterns::Invalid(message)) => return trouble(&message),
    };
    if json {
        println!("{}", serde_json::to_string_pretty(&report).expect("a report always serialises"));
    } else if report.findings.is_empty() {
        println!("{} staff checked: nothing worth a look.", report.staff_checked);
    } else {
        println!("{} staff checked: {} worth a look.\n", report.staff_checked, report.findings.len());
        for f in &report.findings {
            println!(
                "staff {}  [{}]  {}\n  {}",
                f.user_id,
                f.kind,
                audit_patterns::kes(f.money_cents),
                f.detail
            );
            for reason in &f.reasons {
                println!("  - {reason}");
            }
            println!();
        }
    }
    if report.findings.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn trouble(message: &str) -> ExitCode {
    eprintln!("audit-patterns: {message}");
    ExitCode::from(2)
}
