//! `fuzzy-match [--json] <export.json | ->`
//!
//! Reads the app's export of unmatched M-Pesa payments and active customers, and lists the likely customers for
//! each payment and the customer records that are probably one person. Exit 0: nothing found. Exit 1: something
//! found (listed). Exit 2: the export could not be read, or the arguments were wrong.

use std::io::Read;
use std::process::ExitCode;

const USAGE: &str = "usage: fuzzy-match [--json] <export.json | ->";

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
    let export: fuzzy_match::Export = match serde_json::from_str(&text) {
        Ok(export) => export,
        Err(error) => return trouble(&format!("{path} is not a fuzzy-match export: {error}")),
    };
    let report = match fuzzy_match::check(&export) {
        Ok(report) => report,
        Err(fuzzy_match::Invalid(message)) => return trouble(&message),
    };
    if json {
        println!("{}", serde_json::to_string_pretty(&report).expect("a report always serialises"));
    } else {
        println!(
            "{} and {} compared: {} with likely customers, {}.",
            count(report.payments_checked, "payment", "payments"),
            count(report.customers_compared, "customer", "customers"),
            count(report.suggestions.len(), "payment", "payments"),
            count(report.duplicates.len(), "likely duplicate pair", "likely duplicate pairs"),
        );
        for s in &report.suggestions {
            println!("\nPayment {}:", s.transaction_id);
            if let Some(many) = s.many_fit {
                println!("  {many} customers fit about as well: none suggested.");
            }
            for c in &s.candidates {
                println!("  customer {} ({}): {}", c.customer_id, c.confidence, c.reasons.join(" "));
            }
        }
        for d in &report.duplicates {
            println!(
                "\nCustomers {} and {} ({}): {}",
                d.customer_ids[0],
                d.customer_ids[1],
                d.confidence,
                d.reasons.join(" ")
            );
        }
    }
    if report.suggestions.is_empty() && report.duplicates.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

/// "1 payment", "2 payments".
fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn trouble(message: &str) -> ExitCode {
    eprintln!("fuzzy-match: {message}");
    ExitCode::from(2)
}
