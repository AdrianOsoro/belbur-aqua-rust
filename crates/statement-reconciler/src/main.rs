use statement_reconciler::{Ledger, has_findings, reconcile, reconcile_pair};
use std::io::Read;
use std::process::ExitCode;

const USAGE: &str = "usage: statement-reconciler [--json] [--pair] <statement.csv> [second.csv] <max-rows> <timezone> <ledger.json | ->";

fn run() -> Result<bool, String> {
    let mut args = std::env::args().skip(1).peekable();
    let (mut json, mut pair) = (false, false);
    while let Some(flag) = args.next_if(|arg| arg.starts_with("--")) {
        match flag.as_str() {
            "--json" if !json => json = true,
            "--pair" if !pair => pair = true,
            _ => return Err(format!("Unknown or repeated option: {flag}.")),
        }
    }
    let args: Vec<_> = args.collect();
    let (path, second, limit, zone, ledger) = match (pair, args.as_slice()) {
        (false, [path, limit, zone, ledger]) => (path, None, limit, zone, ledger),
        (true, [path, other, limit, zone, ledger]) => (path, Some(other), limit, zone, ledger),
        _ => return Err("Expected statement and ledger arguments.".into()),
    };
    let limit = limit.parse().map_err(|_| "Invalid row limit.")?;
    let zone = zone.parse().map_err(|_| "Invalid timezone.")?;
    let bytes = std::fs::read(path).map_err(|_| "The file could not be opened. Upload it again.")?;
    let input: Box<dyn Read> = if ledger == "-" {
        Box::new(std::io::stdin().lock())
    } else {
        Box::new(std::fs::File::open(ledger).map_err(|_| "Could not read ledger.")?)
    };
    let envelope: serde_json::Value = serde_json::from_reader(input).map_err(|_| "Invalid ledger JSON.")?;
    if envelope.get("format").and_then(|n| n.as_u64()) != Some(if second.is_some() { 2 } else { 1 }) {
        return Err("Unsupported ledger format.".into());
    }
    let ledger: Ledger = serde_json::from_value(envelope).map_err(|_| "Invalid ledger fields.")?;
    let report = if let Some(second) = second {
        let other = std::fs::read(second).map_err(|_| "The second file could not be opened.")?;
        reconcile_pair([&bytes, &other], limit, zone, ledger)?
    } else {
        reconcile(&bytes, limit, zone, ledger)?
    };
    if json {
        println!("{report}");
    } else {
        println!("{}", serde_json::to_string_pretty(&report).expect("JSON report"));
    }
    Ok(has_findings(&report))
}

fn main() -> ExitCode {
    match run() {
        Ok(found) => ExitCode::from(u8::from(found)),
        Err(reason) => {
            eprintln!("{reason}\n{USAGE}");
            ExitCode::from(2)
        }
    }
}
