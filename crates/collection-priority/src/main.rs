//! `collection-priority [--json] <export.json | ->`: who to call first, with the reasons. Exit 2 on a bad export.

use std::io::Read;
use std::process::ExitCode;

fn main() -> ExitCode {
    let (mut json, mut path) = (false, None);
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--json" => json = true,
            _ if path.is_none() && (arg == "-" || !arg.starts_with("--")) => path = Some(arg),
            _ => return trouble(&format!("unexpected argument {arg:?}")),
        }
    }
    let Some(path) = path else {
        return trouble("usage: collection-priority [--json] <export.json | ->");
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
    let export: collection_priority::Export = match serde_json::from_str(&text) {
        Ok(export) => export,
        Err(error) => return trouble(&format!("{path} is not a collections export: {error}")),
    };
    match collection_priority::prioritise(&export) {
        Ok(report) if json => println!("{}", serde_json::to_string_pretty(&report).expect("a report always serialises")),
        Ok(report) => {
            for p in &report.priorities {
                println!("customer {:>6}  score {:>3}  {}", p.customer_id, p.score, p.reasons.join(" "));
            }
        }
        Err(collection_priority::Invalid(message)) => return trouble(&message),
    }
    ExitCode::SUCCESS
}

fn trouble(message: &str) -> ExitCode {
    eprintln!("collection-priority: {message}");
    ExitCode::from(2)
}
