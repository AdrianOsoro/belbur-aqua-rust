//! `bill-review [--json] <export.json | ->`
//!
//! Reads the app's bill review export (one billing month's bills, each with the connection's earlier bills) and
//! lists the bills worth checking before their texts go out, most money at stake first. Exit 0: nothing to
//! check. Exit 1: bills listed. Exit 2: the export could not be read.

use std::io::Read;
use std::process::ExitCode;

const USAGE: &str = "usage: bill-review [--json] <export.json | ->";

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
        return trouble("no export given");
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
    // The format first, so another format is refused by name rather than as a field this one lacks.
    if let Some(format) = serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .and_then(|v| v.get("format").and_then(serde_json::Value::as_u64))
        && format != u64::from(bill_review::FORMAT)
    {
        return trouble(&format!("this reads export format {}, not {format}", bill_review::FORMAT));
    }
    let export: bill_review::Export = match serde_json::from_str(&text) {
        Ok(export) => export,
        Err(error) => return trouble(&format!("{path} is not a bill review export: {error}")),
    };
    let report = match bill_review::review(&export) {
        Ok(report) => report,
        Err(bill_review::Invalid(message)) => return trouble(&message),
    };
    if json {
        println!("{}", serde_json::to_string_pretty(&report).expect("a report always serialises"));
    } else if report.bills.is_empty() {
        println!(
            "{} {} reviewed: nothing to check first.",
            report.bills_reviewed,
            plural(report.bills_reviewed, "bill")
        );
    } else {
        println!(
            "{} {} reviewed: {} worth checking first{}.\n",
            report.bills_reviewed,
            plural(report.bills_reviewed, "bill"),
            report.flagged,
            if report.flagged > report.bills.len() {
                format!(" (the {} with most at stake listed)", report.bills.len())
            } else {
                String::new()
            }
        );
        for bill in &report.bills {
            println!(
                "bill {} (connection {}): KES {} at stake",
                bill.bill_id,
                bill.connection_id,
                bill_review::kes(bill.at_stake_cents)
            );
            for reason in &bill.reasons {
                println!("  [{}] {}", reason.kind, reason.detail);
            }
            println!();
        }
    }
    if report.bills.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn plural(n: usize, word: &str) -> String {
    if n == 1 { word.to_owned() } else { format!("{word}s") }
}

fn trouble(message: &str) -> ExitCode {
    eprintln!("bill-review: {message}\n{USAGE}");
    ExitCode::from(2)
}
