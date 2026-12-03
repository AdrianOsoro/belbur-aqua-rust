//! The contract the app relies on (exit 0 written, 2 refused with the usage line and nothing written), and the
//! workbook read back: with calamine, as a spreadsheet program would read it, and from its XML for the formats.

use std::io::{Cursor, Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use calamine::{Data, Reader, Xlsx, open_workbook_from_rs};

fn run(args: &[&str], input: &str) -> std::process::Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_report-xlsx"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    child.wait_with_output().unwrap()
}

/// A fresh path for a workbook, in the target folder (removed first, so a stale file never passes a test).
fn out(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let path = dir.join(format!("report-xlsx-{name}.xlsx"));
    let _ = std::fs::remove_file(&path);
    path
}

fn spec() -> serde_json::Value {
    serde_json::json!({
        "format": 1,
        "title": "Aged debt",
        "period": "As at 3 December 2026",
        "generated_at": "2026-12-03T14:05",
        "generated_by": "Office Admin",
        "about": ["Unpaid charges by how long they have been overdue."],
        "sheets": [{
            "name": "Aged debt",
            "columns": [
                {"header": "Customer", "type": "text"},
                {"header": "Total owed", "type": "money", "total": true},
                {"header": "Oldest due", "type": "date"},
                {"header": "Bills paid", "type": "percent"},
                {"header": "Consumption (m³)", "type": "quantity", "total": true},
                {"header": "Bills", "type": "integer", "total": true}
            ],
            "rows": [
                ["=HYPERLINK(\"http://example.test\")", "1234.50", "2026-11-01", "87.5", "12.5000", 3],
                ["Second customer", "0.10", null, null, "0.25", "4"],
                ["Third customer", "0.20", "2024-02-29", "100", "0", 0],
                ["Credit", "-500", "2026-12-03", "0", "1", 1]
            ]
        }]
    })
}

fn workbook(path: &PathBuf) -> Xlsx<Cursor<Vec<u8>>> {
    open_workbook_from_rs(Cursor::new(std::fs::read(path).unwrap())).unwrap()
}

/// A file inside the xlsx (it is a zip of XML files).
fn part(path: &PathBuf, name: &str) -> String {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let mut text = String::new();
    zip.by_name(name).unwrap().read_to_string(&mut text).unwrap();
    text
}

/// The number format of a cell ("B5"), from the sheet's style index and styles.xml.
fn number_format(path: &PathBuf, sheet: usize, cell: &str) -> String {
    let xml = part(path, &format!("xl/worksheets/sheet{sheet}.xml"));
    let start = xml.find(&format!("<c r=\"{cell}\"")).unwrap_or_else(|| panic!("no cell {cell}"));
    let tag = &xml[start..start + xml[start..].find('>').unwrap()];
    let style: usize = tag.split("s=\"").nth(1).map_or(0, |s| s[..s.find('"').unwrap()].parse().unwrap());
    let styles = part(path, "xl/styles.xml");
    let xfs = &styles[styles.find("<cellXfs").unwrap()..];
    let xf = xfs.split("<xf ").nth(style + 1).unwrap();
    let id = &xf[xf.find("numFmtId=\"").unwrap() + 10..];
    let id = &id[..id.find('"').unwrap()];
    let fmt = styles
        .split("<numFmt ")
        .find(|f| f.contains(&format!("numFmtId=\"{id}\"")))
        .unwrap_or_else(|| panic!("no format {id}"));
    let code = &fmt[fmt.find("formatCode=\"").unwrap() + 12..];
    code[..code.find('"').unwrap()].replace("&quot;", "\"")
}

#[test]
fn writes_the_workbook_and_reads_back_values_formats_and_formulas() {
    let path = out("full");
    let result = run(&["--json", "-", path.to_str().unwrap()], &spec().to_string());
    assert_eq!(result.status.code(), Some(0), "{}", String::from_utf8_lossy(&result.stderr));
    let report: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(report["sheets"][0]["rows"], 4);
    assert_eq!(report["bytes"].as_u64().unwrap(), std::fs::metadata(&path).unwrap().len());

    let mut book = workbook(&path);
    assert_eq!(book.sheet_names(), vec!["Aged debt", "About this report"]);
    let sheet = book.worksheet_range("Aged debt").unwrap();
    let at = |r: u32, c: u32| sheet.get_value((r, c)).cloned().unwrap_or(Data::Empty);
    // The title and the period above the header (row 4 in Excel, 3 here).
    assert_eq!(at(0, 0), Data::String("Aged debt".into()));
    assert_eq!(at(1, 0), Data::String("As at 3 December 2026".into()));
    assert_eq!(at(3, 1), Data::String("Total owed".into()));
    // Text that looks like a formula stays text.
    assert_eq!(at(4, 0), Data::String("=HYPERLINK(\"http://example.test\")".into()));
    assert_eq!(at(4, 1), Data::Float(1234.5));
    assert_eq!(at(7, 1), Data::Float(-500.0));
    assert_eq!(at(4, 3), Data::Float(0.875));
    assert_eq!(at(4, 4), Data::Float(12.5));
    assert_eq!(at(5, 5), Data::Float(4.0));
    // A real date: a serial number with a date format (calamine says so), 1 November 2026 = 46327.
    match at(4, 2) {
        Data::DateTime(date) => assert_eq!(date.as_f64(), 46327.0),
        other => panic!("not a date: {other:?}"),
    }
    match at(6, 2) {
        Data::DateTime(date) => assert_eq!(date.as_f64(), 45351.0), // 29 February 2024
        other => panic!("not a date: {other:?}"),
    }
    assert_eq!(at(5, 2), Data::Empty);
    // The totals row: label, and the exact sums cached under the formulas.
    assert_eq!(at(8, 0), Data::String("Total".into()));
    assert_eq!(at(8, 1), Data::Float(734.8));
    assert_eq!(at(8, 4), Data::Float(13.75));
    assert_eq!(at(8, 5), Data::Float(8.0));
    let formulas = book.worksheet_formula("Aged debt").unwrap();
    assert_eq!(formulas.get_value((8, 1)).unwrap(), "SUM(B5:B8)");
    assert_eq!(formulas.get_value((8, 4)).unwrap(), "SUM(E5:E8)");
    assert_eq!(formulas.get_value((8, 5)).unwrap(), "SUM(F5:F8)");
    assert_eq!(formulas.get_value((8, 3)).map(String::as_str).unwrap_or(""), "");

    // The formats, from the file itself.
    assert_eq!(number_format(&path, 1, "B5"), "\"KES \"#,##0.00");
    assert_eq!(number_format(&path, 1, "B9"), "\"KES \"#,##0.00");
    assert_eq!(number_format(&path, 1, "C5"), "d mmm yyyy");
    assert_eq!(number_format(&path, 1, "D5"), "0.0%");
    assert_eq!(number_format(&path, 1, "E5"), "#,##0.00");
    assert_eq!(number_format(&path, 1, "F5"), "#,##0");
    let xml = part(&path, "xl/worksheets/sheet1.xml");
    // Frozen below the header, the filter on the header and the rows (not the totals), widths set.
    assert!(
        xml.contains(r#"<pane ySplit="4" topLeftCell="A5" activePane="bottomLeft" state="frozen"/>"#),
        "{xml}"
    );
    assert!(xml.contains(r#"<autoFilter ref="A4:F8"/>"#), "{xml}");
    assert!(
        xml.contains(r#"<col min="1" max="1" width="35.7109375" customWidth="1"/>"#),
        "{xml}"
    );
    // The amounts as the file stores them: the decimals given, nothing more.
    assert!(
        xml.contains("<v>1234.5</v>") && xml.contains("<v>0.1</v>") && xml.contains("<v>734.8</v>"),
        "{xml}"
    );
    // The header is bold.
    let styles = part(&path, "xl/styles.xml");
    assert!(styles.contains("<b/>"));

    let about = book.worksheet_range("About this report").unwrap();
    let about_at = |r: u32, c: u32| about.get_value((r, c)).cloned().unwrap_or(Data::Empty);
    assert_eq!(about_at(2, 1), Data::String("Aged debt".into()));
    assert_eq!(about_at(3, 1), Data::String("As at 3 December 2026".into()));
    match about_at(4, 1) {
        // 3 December 2026 14:05.
        Data::DateTime(at) => assert!((at.as_f64() - (46359.0 + (14.0 * 60.0 + 5.0) / 1440.0)).abs() < 1e-9),
        other => panic!("not a date and time: {other:?}"),
    }
    assert_eq!(about_at(5, 1), Data::String("Office Admin".into()));
    assert_eq!(about_at(6, 1), Data::String("Aged debt (4 rows)".into()));
    assert_eq!(
        about_at(8, 0),
        Data::String("Unpaid charges by how long they have been overdue.".into())
    );
}

#[test]
fn reads_the_spec_from_a_file_too() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let input = dir.join("report-xlsx-spec.json");
    std::fs::write(&input, spec().to_string()).unwrap();
    let path = out("from-file");
    let result = run(&[input.to_str().unwrap(), path.to_str().unwrap()], "");
    assert_eq!(result.status.code(), Some(0));
    assert!(String::from_utf8(result.stdout).unwrap().starts_with("Wrote "));
    assert!(path.is_file());
}

#[test]
fn a_sheet_with_no_rows_says_so_and_has_no_totals() {
    let mut spec = spec();
    spec["sheets"][0]["rows"] = serde_json::json!([]);
    let path = out("empty");
    assert_eq!(run(&["-", path.to_str().unwrap()], &spec.to_string()).status.code(), Some(0));
    let mut book = workbook(&path);
    let sheet = book.worksheet_range("Aged debt").unwrap();
    assert_eq!(
        sheet.get_value((4, 0)),
        Some(&Data::String("Nothing to show for this period.".into()))
    );
    assert_eq!(sheet.get_value((5, 1)), None);
}

#[test]
fn exits_two_with_the_usage_line_and_writes_nothing_on_bad_input() {
    let with = |change: &dyn Fn(&mut serde_json::Value)| {
        let mut spec = spec();
        change(&mut spec);
        spec.to_string()
    };
    let cases: Vec<(&str, String)> = vec![
        ("not json", "not json".into()),
        ("a later format", with(&|s| s["format"] = 2.into())),
        ("a float for money", with(&|s| s["sheets"][0]["rows"][0][1] = 1234.5.into())),
        ("three decimals of money", with(&|s| s["sheets"][0]["rows"][0][1] = "1.234".into())),
        (
            "money beyond the exact range",
            with(&|s| s["sheets"][0]["rows"][0][1] = "1000000000000.01".into()),
        ),
        (
            "a total beyond the exact range",
            with(&|s| {
                s["sheets"][0]["rows"][0][1] = "1000000000000.00".into();
                s["sheets"][0]["rows"][1][1] = "0.01".into();
                s["sheets"][0]["rows"][3][1] = "0".into();
            }),
        ),
        ("not a date", with(&|s| s["sheets"][0]["rows"][0][2] = "2026-02-30".into())),
        ("a short row", with(&|s| s["sheets"][0]["rows"][0] = serde_json::json!(["x"]))),
        ("a total of text", with(&|s| s["sheets"][0]["columns"][0]["total"] = true.into())),
        ("a bad sheet name", with(&|s| s["sheets"][0]["name"] = "Debt [all]".into())),
        (
            "the About sheet's name",
            with(&|s| s["sheets"][0]["name"] = "About this report".into()),
        ),
        ("a bad time", with(&|s| s["generated_at"] = "3 Dec 2026".into())),
    ];
    for (case, input) in cases {
        let path = out("refused");
        let result = run(&["-", path.to_str().unwrap()], &input);
        assert_eq!(result.status.code(), Some(2), "{case}");
        let stderr = String::from_utf8(result.stderr).unwrap();
        assert!(stderr.contains("usage: report-xlsx"), "{case}: {stderr}");
        assert!(!path.exists(), "{case}: a workbook was written");
    }
    // No arguments (the installer's smoke test), and one path only.
    for args in [vec![], vec!["-"]] {
        let result = run(&args, "");
        assert_eq!(result.status.code(), Some(2));
        assert!(String::from_utf8(result.stderr).unwrap().contains("usage: report-xlsx"));
    }
}

#[test]
fn says_which_value_is_wrong() {
    let mut spec = spec();
    spec["sheets"][0]["rows"][2][1] = "12,50".into();
    let result = run(&["-", out("which").to_str().unwrap()], &spec.to_string());
    let stderr = String::from_utf8(result.stderr).unwrap();
    assert!(
        stderr.contains(r#"sheet "Aged debt", row 3, column "Total owed": "12,50" is not an amount in shillings"#),
        "{stderr}"
    );
}
