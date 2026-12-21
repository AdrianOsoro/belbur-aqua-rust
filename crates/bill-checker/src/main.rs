//! `bill-checker [--json] <export.json>`  (or `-` to read standard input)
//!
//! Reads `php artisan billing:export-for-check` output and lists every bill whose charges differ from what the
//! billing rules give. Exit 0: every bill checks out. Exit 1: findings (listed). Exit 2: the export could not
//! be read or checked.

use std::io::Read;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut json = false;
    let mut path = None;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--json" => json = true,
            _ if path.is_none() && (arg == "-" || !arg.starts_with("--")) => path = Some(arg),
            _ => {
                return trouble(&format!(
                    "unexpected argument {arg:?}\nusage: bill-checker [--json] <export.json | ->"
                ));
            }
        }
    }
    let Some(path) = path else {
        return trouble("usage: bill-checker [--json] <export.json | ->");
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
    let export: bill_checker::Export = match serde_json::from_str(&text) {
        Ok(export) => export,
        Err(error) => return trouble(&format!("{path} is not a bill export: {error}")),
    };
    let report = match bill_checker::check(&export) {
        Ok(report) => report,
        Err(bill_checker::Invalid(message)) => return trouble(&message),
    };

    if json {
        println!("{}", serde_json::to_string_pretty(&report).expect("a report always serialises"));
    } else {
        print_text(&report);
    }
    if report.findings.is_empty() && report.reversal_findings.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn print_text(report: &bill_checker::Report) {
    print_bills(report);
    if report.reversals_checked > 0 {
        println!(
            "{} reversed bills checked: {}",
            report.reversals_checked,
            if report.reversal_findings.is_empty() {
                "each was right when it was kept, and gave back exactly what was paid on it."
            } else {
                "with findings.\n"
            }
        );
    }
    for f in &report.reversal_findings {
        println!(
            "{:<24} {:<22} expected {}   kept copy has {}",
            f.bill_number, f.check, f.expected, f.actual
        );
    }
}

fn print_bills(report: &bill_checker::Report) {
    let scope = report
        .period
        .as_deref()
        .map_or("all billing months".to_owned(), |p| format!("billing month {p}"));
    if report.findings.is_empty() {
        println!(
            "{} bills checked ({scope}): every bill matches the billing rules.",
            report.bills_checked
        );
        return;
    }
    println!(
        "{} bills checked ({scope}): {} with findings.\n",
        report.bills_checked, report.bills_with_findings
    );
    for f in &report.findings {
        let expected = f.expected.as_deref().unwrap_or("-");
        let actual = f.actual.as_deref().unwrap_or("-");
        println!(
            "{:<24} {:<22} expected {:>14}   bill has {:>14}",
            f.bill_number, f.check, expected, actual
        );
    }
}

fn trouble(message: &str) -> ExitCode {
    eprintln!("bill-checker: {message}");
    ExitCode::from(2)
}
