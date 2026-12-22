//! `estimate-checker [--json] <export.json>`  (or `-` to read standard input)
//!
//! Reads `php artisan billing:export-estimates` output and lists every estimated reading that the estimation
//! rules would have worked out differently, or not made at all. Exit 0: every estimate checks out. Exit 1:
//! findings (listed). Exit 2: the export could not be read or checked.

use std::io::Read;
use std::process::ExitCode;

const USAGE: &str = "usage: estimate-checker [--json] <export.json | ->";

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
    let export: estimate_checker::Export = match serde_json::from_str(&text) {
        Ok(export) => export,
        Err(error) => return trouble(&format!("{path} is not an estimate export: {error}")),
    };
    let report = match estimate_checker::check(&export) {
        Ok(report) => report,
        Err(estimate_checker::Invalid(message)) => return trouble(&message),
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

fn print_text(report: &estimate_checker::Report) {
    if report.findings.is_empty() {
        println!("{} estimates checked: each is what the estimation rules give.", report.checked);
    } else {
        println!("{} estimates checked: {} to look at.\n", report.checked, report.findings.len());
    }
    for f in &report.findings {
        let checker = f.checker.as_deref().unwrap_or("no estimate");
        println!(
            "reading {:<8} {}  {:<9}  app {:>14}   rules {:>14}\n    {}",
            f.reading_id, f.period, f.kind, f.app, checker, f.detail
        );
    }
    for s in &report.skipped {
        println!("Not checked ({}): {}", s.count, s.reason);
    }
}

fn trouble(message: &str) -> ExitCode {
    eprintln!("estimate-checker: {message}");
    ExitCode::from(2)
}
