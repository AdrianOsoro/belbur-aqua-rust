//! `report-xlsx [--json] <spec.json | -> <workbook.xlsx>`
//!
//! Reads a report spec (format 1, see the crate docs) and writes it as an Excel workbook. Exit 0: written (with
//! `--json`, what was written). Exit 2: the spec could not be read or the workbook not written, with the reason
//! and the usage line on stderr; nothing is written then. There is nothing to "find", so it never exits 1.

use std::io::Read;
use std::process::ExitCode;

const USAGE: &str = "usage: report-xlsx [--json] <spec.json | -> <workbook.xlsx>";

fn main() -> ExitCode {
    let mut json = false;
    let mut paths = Vec::new();
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--json" => json = true,
            _ if paths.len() < 2 && (arg == "-" || !arg.starts_with("--")) => paths.push(arg),
            _ => return trouble(&format!("unexpected argument {arg:?}")),
        }
    }
    let [input, output] = paths.as_slice() else {
        return trouble("give the spec and where to write the workbook");
    };
    let mut text = String::new();
    let read = if input == "-" {
        std::io::stdin().read_to_string(&mut text).map(|_| ())
    } else {
        std::fs::read_to_string(input).map(|t| text = t)
    };
    if let Err(error) = read {
        return trouble(&format!("cannot read {input}: {error}"));
    }
    let spec: report_xlsx::Spec = match serde_json::from_str(&text) {
        Ok(spec) => spec,
        Err(error) => return trouble(&format!("{input} is not a report spec: {error}")),
    };
    // Built in memory first, so a spec refused half way leaves no half-written file.
    let bytes = match report_xlsx::build(&spec) {
        Ok(bytes) => bytes,
        Err(report_xlsx::Invalid(message)) => return trouble(&message),
    };
    if let Err(error) = std::fs::write(output, &bytes) {
        return trouble(&format!("cannot write {output}: {error}"));
    }
    if json {
        let sheets: Vec<_> = spec
            .sheets
            .iter()
            .map(|s| serde_json::json!({"name": s.name, "rows": s.rows.len(), "columns": s.columns.len()}))
            .collect();
        let report = serde_json::json!({"format": report_xlsx::FORMAT, "bytes": bytes.len(), "sheets": sheets});
        println!("{report}");
    } else {
        let sheets: Vec<String> = spec.sheets.iter().map(|s| format!("{} ({} rows)", s.name, s.rows.len())).collect();
        println!("Wrote {output} ({} bytes): {}.", bytes.len(), sheets.join(", "));
    }
    ExitCode::SUCCESS
}

fn trouble(message: &str) -> ExitCode {
    eprintln!("report-xlsx: {message}\n{USAGE}");
    ExitCode::from(2)
}
