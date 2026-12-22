//! `allocation-checker [--json] <export.json>`  (or `-` to read standard input)
//!
//! Reads `php artisan billing:export-allocations` output and replays every customer's payments: lists any
//! allocation whose history does not add up, anything that held more than it should, and any oldest-first step the
//! order would not have made. Exit 0: nothing found. Exit 1: findings (listed). Exit 2: the export could not be read.

use std::io::Read;
use std::process::ExitCode;

const USAGE: &str = "usage: allocation-checker [--json] <export.json | ->";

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
    let export: allocation_checker::Export = match serde_json::from_str(&text) {
        Ok(export) => export,
        Err(error) => return trouble(&format!("{path} is not an allocation export: {error}")),
    };
    let report = match allocation_checker::check(&export) {
        Ok(report) => report,
        Err(allocation_checker::Invalid(message)) => return trouble(&message),
    };

    if json {
        println!("{}", serde_json::to_string_pretty(&report).expect("a report always serialises"));
    } else {
        print_text(&report);
    }
    if report.findings.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn print_text(report: &allocation_checker::Report) {
    println!(
        "{} customers, {} oldest-first steps checked: {}",
        report.customers_checked,
        report.steps_checked,
        if report.findings.is_empty() {
            "every allocation adds up and follows the order.".to_owned()
        } else {
            format!(
                "{} to look at.
",
                report.findings.len()
            )
        }
    );
    for f in &report.findings {
        println!(
            "customer {:<8} {:<16} {}
    {}",
            f.customer_id, f.kind, f.at, f.detail
        );
    }
    for s in &report.skipped {
        println!("Not checked ({}): {}", s.count, s.reason);
    }
}

fn trouble(message: &str) -> ExitCode {
    eprintln!("allocation-checker: {message}");
    ExitCode::from(2)
}
