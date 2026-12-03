//! Lays a report out as an Excel workbook: a title and the period above a bold, frozen header row, columns wide
//! enough for what is in them, money as numbers shown `KES 1,234.50`, dates as real dates, a totals row of `SUM`
//! formulas, an autofilter, and a second sheet, *About this report*, saying when, by whom and what it covers.
//!
//! The app (belbur-aqua) works the report out and sends it as a small JSON spec ([`Spec`], `"format": 1`); this
//! only lays it out. It does no sums of its own beyond the totals row, whose cached result is the exact decimal
//! sum (so a viewer that does not recalculate, or a reader such as calamine, shows the right total).
//!
//! # Money is exact
//!
//! Amounts arrive as decimal strings ("1234.50") and are read as whole cents ([`Decimal`]). An xlsx cell can only
//! hold an IEEE double, so each amount becomes `cents as f64 / 100.0`: the cents are exact in a double below
//! 2^53 (about 9 × 10^15), and one division is correctly rounded, so the cell holds the double nearest to the
//! amount. Any decimal of 15 significant digits or fewer is recovered exactly from its nearest double, which is
//! what the file stores (`<v>1234.5</v>`) and what Excel shows. KES 10^12 with two decimals is 15 significant
//! digits, so every amount up to [`MONEY_LIMIT`] (KES 1,000,000,000,000.00, about a thousand times Kenya's
//! budget) is exact; a larger one is refused rather than stored inexactly. The totals' cached results are the
//! exact sums (whole cents, `i128`) and must stay within the same limit.

use std::collections::HashSet;

use rust_xlsxwriter::{
    ColNum, DocProperties, ExcelDateTime, Format, FormatAlign, FormatBorder, Formula, RowNum, Workbook, Worksheet, XlsxError,
};
use serde::Deserialize;
use serde_json::Value;

pub const FORMAT: u32 = 1;

/// The largest amount (and total) accepted, in cents: KES 10^12. See "Money is exact" above.
pub const MONEY_LIMIT: i128 = 100_000_000_000_000;
/// Quantities (m³, readings) with up to four decimals, and whole numbers: kept under 10^15 in their smallest
/// unit, so they too are exact in a double (15 significant digits).
pub const QUANTITY_LIMIT: i128 = 1_000_000_000_000_000;
/// Excel's limits: rows in a sheet, characters in a cell, characters in a sheet name.
const EXCEL_ROWS: usize = 1_048_576;
const EXCEL_TEXT: usize = 32_767;
/// Rows above the header: the title, the period, a blank line.
const HEADER_ROW: RowNum = 3;
/// Widths in characters: never narrower than a short date, never wider than a readable line (long text wraps
/// in the cell when opened, rather than making the sheet a mile wide).
const MIN_WIDTH: usize = 8;
const MAX_WIDTH: usize = 60;
pub const ABOUT_SHEET: &str = "About this report";

/// `KES 1,234.50`. The letters are quoted: unquoted, Excel reads the `E` as an exponent.
pub const MONEY_FORMAT: &str = "\"KES \"#,##0.00";
pub const DATE_FORMAT: &str = "d mmm yyyy";
pub const DATETIME_FORMAT: &str = "d mmmm yyyy hh:mm";
pub const INTEGER_FORMAT: &str = "#,##0";

#[derive(Debug, PartialEq)]
pub struct Invalid(pub String);

fn invalid<T>(message: impl Into<String>) -> Result<T, Invalid> {
    Err(Invalid(message.into()))
}

/// What the app sends. Fields added later are optional (`#[serde(default)]`); anything else is a new format.
#[derive(Debug, Deserialize)]
pub struct Spec {
    pub format: u32,
    /// "Aged debt"
    pub title: String,
    /// "As at 3 December 2026", "December 2025 to November 2026"
    pub period: String,
    /// When the report was made, local (Nairobi) time: "2026-12-03T14:05" or "2026-12-03T14:05:09".
    pub generated_at: String,
    /// Who asked for it (the signed-in staff member's name).
    pub generated_by: String,
    /// What the report covers and how its figures are worked out: one paragraph each.
    #[serde(default)]
    pub about: Vec<String>,
    pub sheets: Vec<Sheet>,
}

#[derive(Debug, Deserialize)]
pub struct Sheet {
    /// The tab's name (Excel: 31 characters at most, none of `[ ] : * ? / \`).
    pub name: String,
    /// Above the table; the report's title and period when not given.
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub period: Option<String>,
    pub columns: Vec<Column>,
    /// One array per row, one value per column (see [`Kind`] for what each type takes; `null` is an empty cell).
    pub rows: Vec<Vec<Value>>,
    /// The first cell of the totals row, when the first column is text ("Total" when not given).
    #[serde(default)]
    pub totals_label: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct Column {
    pub header: String,
    #[serde(rename = "type")]
    pub kind: Kind,
    /// A `SUM` of the column in the totals row (money, quantity and integer columns only).
    #[serde(default)]
    pub total: bool,
    /// Decimals shown: quantity (default 2) and percent (default 1); 0 to 4.
    #[serde(default)]
    pub decimals: Option<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A string, always stored as text (never run as a formula, whatever it starts with).
    Text,
    /// Shillings as a decimal string with up to 2 decimals: "1234.50", "-500".
    Money,
    /// A decimal string with up to 4 decimals: m³, readings.
    Quantity,
    /// "2026-12-03"
    Date,
    /// Percentage points as a decimal string with up to 4 decimals: "87.5" is 87.5 %.
    Percent,
    /// A whole number, as a JSON number or a string of digits.
    Integer,
}

/// A decimal read exactly: `units` of 10^-`scale`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Decimal {
    pub units: i128,
    pub scale: u32,
}

impl Decimal {
    /// Reads "-1234.50" with at most `scale` decimals (more are accepted only when they are zeros, as
    /// PostgreSQL's numeric(12,4) gives "12.5000").
    pub fn parse(text: &str, scale: u32) -> Option<Decimal> {
        let (negative, digits) = match text.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
        if whole.is_empty() || whole.len() > 20 || !whole.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        if digits.contains('.') && fraction.is_empty() || !fraction.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let (kept, extra) = fraction.split_at(fraction.len().min(scale as usize));
        if extra.bytes().any(|b| b != b'0') {
            return None;
        }
        let mut units: i128 = whole.parse().ok()?;
        for i in 0..scale as usize {
            units = units * 10 + kept.as_bytes().get(i).map_or(0, |b| i128::from(b - b'0'));
        }
        Some(Decimal {
            units: if negative { -units } else { units },
            scale,
        })
    }

    /// The double nearest to this decimal: exact integer, one correctly rounded division (see the crate docs).
    pub fn to_f64(self) -> f64 {
        debug_assert!(self.units.abs() < 1 << 53, "outside the exact range");
        self.units as f64 / 10f64.powi(self.scale as i32)
    }

    /// "1234.5" style, as Excel stores it (trailing zeros dropped); the exact cached total of a column.
    pub fn to_plain(self) -> String {
        let sign = if self.units < 0 { "-" } else { "" };
        let units = self.units.unsigned_abs();
        let unit = 10u128.pow(self.scale);
        let (whole, fraction) = (units / unit, units % unit);
        if fraction == 0 {
            return format!("{sign}{whole}");
        }
        let fraction = format!("{fraction:0width$}", width = self.scale as usize);
        format!("{sign}{whole}.{}", fraction.trim_end_matches('0'))
    }

    /// "1,234.50": what Excel shows with the column's format, for working out the column's width.
    fn grouped(self, decimals: u32) -> String {
        let shown = Decimal {
            units: round_to(self.units, self.scale, decimals),
            scale: decimals,
        };
        let units = shown.units.unsigned_abs();
        let unit = 10u128.pow(decimals);
        let whole = (units / unit).to_string();
        let mut grouped = String::new();
        for (i, c) in whole.chars().enumerate() {
            if i > 0 && (whole.len() - i).is_multiple_of(3) {
                grouped.push(',');
            }
            grouped.push(c);
        }
        let sign = if shown.units < 0 { "-" } else { "" };
        if decimals == 0 {
            format!("{sign}{grouped}")
        } else {
            format!("{sign}{grouped}.{:0width$}", units % unit, width = decimals as usize)
        }
    }
}

fn round_to(units: i128, from: u32, to: u32) -> i128 {
    if to >= from {
        return units * 10i128.pow(to - from);
    }
    let step = 10i128.pow(from - to);
    let half = if units < 0 { -step / 2 } else { step / 2 };
    (units + half) / step
}

/// One cell, checked and ready to write.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Blank,
    Text(String),
    Number(Decimal),
    /// Days since 1899-12-30, the way Excel counts, and the date as given (for the width).
    Date(ExcelDate),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExcelDate {
    pub year: u16,
    pub month: u8,
    pub day: u8,
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

fn parse_date(text: &str) -> Option<ExcelDate> {
    let b = text.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let year: u16 = text[0..4].parse().ok()?;
    let month: u8 = text[5..7].parse().ok()?;
    let day: u8 = text[8..10].parse().ok()?;
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    // Excel's dates start in 1900.
    if !(1900..=9999).contains(&year) || !(1..=12).contains(&month) || day == 0 || day > days[month as usize - 1] {
        return None;
    }
    Some(ExcelDate { year, month, day })
}

impl Column {
    fn decimals(&self) -> u32 {
        u32::from(self.decimals.unwrap_or(match self.kind {
            Kind::Percent => 1,
            Kind::Quantity => 2,
            _ => 0,
        }))
    }

    /// The scale a value of this column is read at, and the largest it may be in those units.
    fn scale_and_limit(&self) -> (u32, i128) {
        match self.kind {
            Kind::Money => (2, MONEY_LIMIT),
            Kind::Quantity | Kind::Percent => (4, QUANTITY_LIMIT),
            Kind::Integer => (0, QUANTITY_LIMIT),
            Kind::Text | Kind::Date => (0, 0),
        }
    }

    pub fn number_format(&self) -> Option<String> {
        let places = |n: u32| {
            if n == 0 {
                String::new()
            } else {
                format!(".{}", "0".repeat(n as usize))
            }
        };
        match self.kind {
            Kind::Text => None,
            Kind::Money => Some(MONEY_FORMAT.to_string()),
            Kind::Quantity => Some(format!("#,##0{}", places(self.decimals()))),
            Kind::Percent => Some(format!("0{}%", places(self.decimals()))),
            Kind::Integer => Some(INTEGER_FORMAT.to_string()),
            Kind::Date => Some(DATE_FORMAT.to_string()),
        }
    }

    /// Reads one value of this column.
    pub fn cell(&self, value: &Value) -> Result<Cell, String> {
        if value.is_null() {
            return Ok(Cell::Blank);
        }
        let (scale, limit) = self.scale_and_limit();
        match (self.kind, value) {
            (Kind::Text, Value::String(text)) if text.chars().count() > EXCEL_TEXT => {
                Err(format!("text longer than Excel's {EXCEL_TEXT} characters"))
            }
            (Kind::Text, Value::String(text)) => Ok(Cell::Text(text.clone())),
            (Kind::Date, Value::String(text)) => parse_date(text)
                .map(Cell::Date)
                .ok_or_else(|| format!("{text:?} is not a date (YYYY-MM-DD)")),
            (Kind::Integer, Value::Number(n)) => match n.as_i64() {
                Some(n) if i128::from(n).abs() < limit => Ok(Cell::Number(Decimal { units: n.into(), scale: 0 })),
                _ => Err(format!("{n} is not a whole number below 10^15")),
            },
            (Kind::Money | Kind::Quantity | Kind::Percent | Kind::Integer, Value::String(text)) => {
                let what = match self.kind {
                    Kind::Money => "an amount in shillings with up to 2 decimals",
                    Kind::Integer => "a whole number",
                    _ => "a number with up to 4 decimals",
                };
                let decimal = Decimal::parse(text, scale).ok_or_else(|| format!("{text:?} is not {what}"))?;
                if decimal.units.abs() > limit {
                    return Err(match self.kind {
                        Kind::Money => format!("{text} is more than KES 1,000,000,000,000.00, the most kept exactly"),
                        _ => format!("{text} is more than 10^15 in its last decimal place, the most kept exactly"),
                    });
                }
                // A percent is stored as a fraction (87.5 % is 0.875), as Excel's percent format expects.
                Ok(Cell::Number(match self.kind {
                    Kind::Percent => Decimal {
                        units: decimal.units,
                        scale: scale + 2,
                    },
                    _ => decimal,
                }))
            }
            (kind, other) => Err(format!("{other} is not a {kind:?} value").to_lowercase()),
        }
    }

    /// The characters this cell takes up as Excel shows it.
    fn shown_width(&self, cell: &Cell) -> usize {
        match cell {
            Cell::Blank => 0,
            // The longest line, for text with line breaks.
            Cell::Text(text) => text.lines().map(|line| line.chars().count()).max().unwrap_or(0),
            Cell::Date(date) => format!("{} {} {}", date.day, MONTHS[date.month as usize - 1], date.year).len(),
            Cell::Number(d) => match self.kind {
                Kind::Money => "KES ".len() + d.grouped(2).len(),
                Kind::Percent => {
                    let percent = Decimal {
                        units: d.units,
                        scale: d.scale - 2,
                    };
                    percent.grouped(self.decimals()).replace(',', "").len() + 1
                }
                Kind::Integer => d.grouped(0).len(),
                _ => d.grouped(self.decimals()).len(),
            },
        }
    }
}

/// A sheet checked: its cells, and each total column's exact sum.
struct Checked {
    cells: Vec<Vec<Cell>>,
    totals: Vec<Option<Decimal>>,
}

fn check_sheet(sheet: &Sheet) -> Result<Checked, Invalid> {
    let name = &sheet.name;
    if sheet.columns.is_empty() {
        return invalid(format!("sheet {name:?} has no columns"));
    }
    if sheet.columns.len() > 16_384 {
        return invalid(format!("sheet {name:?} has more columns than Excel allows"));
    }
    if sheet.rows.len() + HEADER_ROW as usize + 2 > EXCEL_ROWS {
        return invalid(format!(
            "sheet {name:?} has more rows than Excel allows ({} rows)",
            sheet.rows.len()
        ));
    }
    for column in &sheet.columns {
        if column.total && !matches!(column.kind, Kind::Money | Kind::Quantity | Kind::Integer) {
            return invalid(format!(
                "sheet {name:?}, column {:?}: only money, quantity and integer columns have totals",
                column.header
            ));
        }
        if column.decimals.is_some_and(|d| d > 4) {
            return invalid(format!("sheet {name:?}, column {:?}: at most 4 decimals", column.header));
        }
    }
    let mut cells = Vec::with_capacity(sheet.rows.len());
    let mut sums = vec![0i128; sheet.columns.len()];
    for (r, row) in sheet.rows.iter().enumerate() {
        if row.len() != sheet.columns.len() {
            return invalid(format!(
                "sheet {name:?}, row {}: {} values for {} columns",
                r + 1,
                row.len(),
                sheet.columns.len()
            ));
        }
        let mut out = Vec::with_capacity(row.len());
        for (c, (column, value)) in sheet.columns.iter().zip(row).enumerate() {
            let cell = column
                .cell(value)
                .map_err(|why| Invalid(format!("sheet {name:?}, row {}, column {:?}: {why}", r + 1, column.header)))?;
            if let (true, Cell::Number(d)) = (column.total, &cell) {
                sums[c] += d.units;
            }
            out.push(cell);
        }
        cells.push(out);
    }
    let mut totals = Vec::with_capacity(sheet.columns.len());
    for (column, sum) in sheet.columns.iter().zip(sums) {
        if !column.total {
            totals.push(None);
            continue;
        }
        let (scale, limit) = column.scale_and_limit();
        if sum.abs() > limit {
            return invalid(format!(
                "sheet {name:?}, column {:?}: the total is too large to keep exactly",
                column.header
            ));
        }
        totals.push(Some(Decimal { units: sum, scale }));
    }
    Ok(Checked { cells, totals })
}

/// Checks the spec and returns the workbook's bytes.
pub fn build(spec: &Spec) -> Result<Vec<u8>, Invalid> {
    if spec.format != FORMAT {
        return invalid(format!("format {} is not one this reads (it reads format {FORMAT})", spec.format));
    }
    if spec.sheets.is_empty() {
        return invalid("the spec has no sheets");
    }
    let generated = parse_local_datetime(&spec.generated_at).ok_or_else(|| {
        Invalid(format!(
            "generated_at {:?} is not a local date and time (YYYY-MM-DDTHH:MM)",
            spec.generated_at
        ))
    })?;
    let mut names = HashSet::new();
    let mut checked = Vec::with_capacity(spec.sheets.len());
    for sheet in &spec.sheets {
        // Excel compares sheet names without regard to case.
        if !names.insert(sheet.name.to_lowercase()) || sheet.name.eq_ignore_ascii_case(ABOUT_SHEET) {
            return invalid(format!(
                "two sheets are called {:?} (or it is the name of the About sheet)",
                sheet.name
            ));
        }
        checked.push(check_sheet(sheet)?);
    }

    let xlsx = |e: XlsxError| Invalid(e.to_string());
    let mut workbook = Workbook::new();
    workbook.set_properties(
        &DocProperties::new()
            .set_title(&spec.title)
            .set_author(&spec.generated_by)
            .set_comment(&spec.period),
    );
    for (sheet, checked) in spec.sheets.iter().zip(&checked) {
        let worksheet = workbook.add_worksheet();
        worksheet
            .set_name(&sheet.name)
            .map_err(|e| Invalid(format!("sheet name {:?}: {e}", sheet.name)))?;
        write_sheet(worksheet, spec, sheet, checked).map_err(xlsx)?;
    }
    let about = workbook.add_worksheet();
    about.set_name(ABOUT_SHEET).map_err(xlsx)?;
    write_about(about, spec, generated).map_err(xlsx)?;
    workbook.save_to_buffer().map_err(xlsx)
}

/// "A", "B", ..., "AA" for a zero-based column.
pub fn column_name(mut col: ColNum) -> String {
    let mut name = Vec::new();
    loop {
        name.push(b'A' + (col % 26) as u8);
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    name.reverse();
    String::from_utf8(name).expect("ASCII letters")
}

fn write_sheet(ws: &mut Worksheet, spec: &Spec, sheet: &Sheet, checked: &Checked) -> Result<(), XlsxError> {
    let title = Format::new().set_bold().set_font_size(14);
    let bold = Format::new().set_bold();
    let header = Format::new().set_bold().set_border_bottom(FormatBorder::Thin).set_text_wrap();
    let formats: Vec<Format> = sheet
        .columns
        .iter()
        .map(|c| c.number_format().map_or_else(Format::new, |f| Format::new().set_num_format(f)))
        .collect();
    let total_formats: Vec<Format> = formats
        .iter()
        .map(|f| f.clone().set_bold().set_border_top(FormatBorder::Thin))
        .collect();

    ws.write_string_with_format(0, 0, sheet.title.as_deref().unwrap_or(&spec.title), &title)?;
    ws.write_string(1, 0, sheet.period.as_deref().unwrap_or(&spec.period))?;

    let mut widths: Vec<usize> = sheet.columns.iter().map(|c| c.header.chars().count() + 1).collect();
    for (c, column) in sheet.columns.iter().enumerate() {
        let format = if matches!(column.kind, Kind::Text) {
            header.clone()
        } else {
            // Numbers are right-aligned: so is their header.
            header.clone().set_align(FormatAlign::Right)
        };
        ws.write_string_with_format(HEADER_ROW, c as ColNum, &column.header, &format)?;
    }
    for (r, row) in checked.cells.iter().enumerate() {
        let excel_row = HEADER_ROW + 1 + r as RowNum;
        for (c, cell) in row.iter().enumerate() {
            write_cell(ws, excel_row, c as ColNum, cell, &formats[c])?;
            widths[c] = widths[c].max(sheet.columns[c].shown_width(cell));
        }
    }
    let first_data = HEADER_ROW + 1;
    let last_data = HEADER_ROW + checked.cells.len() as RowNum;
    let last_col = (sheet.columns.len() - 1) as ColNum;
    if checked.cells.is_empty() {
        ws.write_string(first_data, 0, "Nothing to show for this period.")?;
    } else {
        ws.autofilter(HEADER_ROW, 0, last_data, last_col)?;
        if checked.totals.iter().any(Option::is_some) {
            let row = last_data + 1;
            if sheet.columns[0].kind == Kind::Text && checked.totals[0].is_none() {
                let label = sheet.totals_label.as_deref().unwrap_or("Total");
                ws.write_string_with_format(row, 0, label, &bold)?;
                widths[0] = widths[0].max(label.chars().count());
            }
            for (c, total) in checked.totals.iter().enumerate() {
                if let Some(total) = total {
                    let letter = column_name(c as ColNum);
                    // Sheet rows count from 1.
                    let formula =
                        Formula::new(format!("=SUM({letter}{}:{letter}{})", first_data + 1, last_data + 1)).set_result(total.to_plain());
                    ws.write_formula_with_format(row, c as ColNum, formula, &total_formats[c])?;
                    widths[c] = widths[c].max(sheet.columns[c].shown_width(&Cell::Number(*total)));
                } else if c > 0 || sheet.columns[0].kind != Kind::Text {
                    // The rule across the whole totals row.
                    ws.write_blank(row, c as ColNum, &total_formats[c])?;
                }
            }
        }
    }
    for (c, width) in widths.iter().enumerate() {
        ws.set_column_width(c as ColNum, (width + 2).clamp(MIN_WIDTH, MAX_WIDTH) as f64)?;
    }
    ws.set_freeze_panes(HEADER_ROW + 1, 0)?;
    // Printed: landscape, one page wide, the header on every page.
    ws.set_landscape();
    ws.set_print_fit_to_pages(1, 0);
    ws.set_repeat_rows(HEADER_ROW, HEADER_ROW)?;
    Ok(())
}

fn write_cell(ws: &mut Worksheet, row: RowNum, col: ColNum, cell: &Cell, format: &Format) -> Result<(), XlsxError> {
    match cell {
        Cell::Blank => {}
        // A string cell: "=HYPERLINK(...)" in a customer's name stays text, never a formula.
        Cell::Text(text) => {
            ws.write_string(row, col, text)?;
        }
        Cell::Number(d) => {
            ws.write_number_with_format(row, col, d.to_f64(), format)?;
        }
        Cell::Date(date) => {
            let date = ExcelDateTime::from_ymd(date.year, date.month, date.day)?;
            ws.write_datetime_with_format(row, col, &date, format)?;
        }
    }
    Ok(())
}

/// "2026-12-03T14:05" or "2026-12-03T14:05:09" (also with a space for the T).
fn parse_local_datetime(text: &str) -> Option<(ExcelDate, u16, u8, u8)> {
    if text.len() != 16 && text.len() != 19 || !text.is_char_boundary(10) {
        return None;
    }
    let date = parse_date(&text[..10])?;
    let time = text[10..].strip_prefix(['T', ' '])?;
    let mut parts = time.split(':').map(|p| (p.len() == 2).then(|| p.parse::<u8>().ok()).flatten());
    let (hour, minute) = (parts.next()??, parts.next()??);
    let second = parts.next().unwrap_or(Some(0))?;
    (hour < 24 && minute < 60 && second < 60).then_some((date, u16::from(hour), minute, second))
}

fn write_about(ws: &mut Worksheet, spec: &Spec, generated: (ExcelDate, u16, u8, u8)) -> Result<(), XlsxError> {
    let title = Format::new().set_bold().set_font_size(14);
    let label = Format::new().set_bold();
    let wrap = Format::new().set_text_wrap();
    let when = Format::new().set_num_format(DATETIME_FORMAT).set_align(FormatAlign::Left);

    ws.write_string_with_format(0, 0, ABOUT_SHEET, &title)?;
    ws.write_string_with_format(2, 0, "Report", &label)?;
    ws.write_string(2, 1, &spec.title)?;
    ws.write_string_with_format(3, 0, "Covers", &label)?;
    ws.write_string(3, 1, &spec.period)?;
    ws.write_string_with_format(4, 0, "Generated", &label)?;
    let (date, hour, minute, second) = generated;
    let at = ExcelDateTime::from_ymd(date.year, date.month, date.day)?.and_hms(hour, minute, second)?;
    ws.write_datetime_with_format(4, 1, &at, &when)?;
    ws.write_string(4, 2, "Nairobi time")?;
    ws.write_string_with_format(5, 0, "Generated by", &label)?;
    ws.write_string(5, 1, &spec.generated_by)?;
    ws.write_string_with_format(6, 0, "Sheets", &label)?;
    let listed: Vec<String> = spec
        .sheets
        .iter()
        .map(|s| format!("{} ({} {})", s.name, s.rows.len(), if s.rows.len() == 1 { "row" } else { "rows" }))
        .collect();
    ws.write_string(6, 1, listed.join("; "))?;

    let standing = [
        "Amounts are in Kenya shillings, kept to the cent. Dates are real dates, so they sort and filter as dates.",
        "Each total is a SUM formula over the rows above it, so it adds up the same if a row is changed. It counts \
         every row, including any a filter hides.",
    ];
    // From row 9 in Excel, after a blank line.
    for (row, paragraph) in (8 as RowNum..).zip(spec.about.iter().map(String::as_str).chain(standing)) {
        ws.merge_range(row, 0, row, 2, paragraph, &wrap)?;
        // About 100 characters a line across the merged columns.
        let lines = paragraph.chars().count().div_ceil(100).max(1);
        ws.set_row_height(row, 15.0 * lines as f64)?;
    }
    ws.set_column_width(0, 16)?;
    ws.set_column_width(1, 70)?;
    ws.set_column_width(2, 14)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn money() -> Column {
        Column {
            header: "Amount".into(),
            kind: Kind::Money,
            total: true,
            decimals: None,
        }
    }

    /// What the file stores for a number: Rust's shortest round-trip form of the double, as rust_xlsxwriter
    /// writes it (`<v>1234.5</v>`). Equal to the decimal given means the cell is exactly that amount.
    fn stored(d: Decimal) -> String {
        format!("{}", d.to_f64())
    }

    #[test]
    fn every_amount_up_to_the_limit_is_stored_exactly() {
        // Every cent to KES 2,000, then a spread of large amounts (a simple generator, no dependency), then
        // the edges: the limit itself and amounts just under it.
        let mut amounts: Vec<i128> = (-200_000..=200_000).collect();
        let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
        for _ in 0..200_000 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            amounts.push((x % (MONEY_LIMIT as u64 + 1)) as i128);
        }
        amounts.extend([
            MONEY_LIMIT,
            MONEY_LIMIT - 1,
            MONEY_LIMIT - 99,
            -MONEY_LIMIT,
            99_999_999_999_999,
            12_345_678_901_234,
        ]);
        for units in amounts {
            let d = Decimal { units, scale: 2 };
            assert_eq!(stored(d), d.to_plain(), "{units} cents");
            // And back again, as the app's decimal string.
            assert_eq!(Decimal::parse(&stored(d), 2), Some(d));
        }
    }

    #[test]
    fn quantities_and_whole_numbers_up_to_their_limit_are_stored_exactly() {
        for units in [QUANTITY_LIMIT, QUANTITY_LIMIT - 1, 123_456_789_012_345, 1, 5000, 99_999] {
            let d = Decimal { units, scale: 4 };
            assert_eq!(stored(d), d.to_plain(), "{units}");
            let d = Decimal { units, scale: 0 };
            assert_eq!(stored(d), d.to_plain(), "{units}");
        }
    }

    #[test]
    fn beyond_the_limit_a_double_is_not_exact_which_is_why_it_is_refused() {
        // 2^53 + 1 cents: no double holds it.
        let d = Decimal {
            units: (1 << 53) + 1,
            scale: 0,
        };
        assert_ne!(format!("{}", d.units as f64), d.to_plain());
        assert!(money().cell(&json!("1000000000000.01")).is_err());
        assert!(money().cell(&json!("-1000000000000.01")).is_err());
        assert_eq!(
            money().cell(&json!("1000000000000.00")),
            Ok(Cell::Number(Decimal {
                units: MONEY_LIMIT,
                scale: 2
            }))
        );
    }

    #[test]
    fn reads_amounts_as_the_app_writes_them() {
        let cell = |v: Value| money().cell(&v);
        assert_eq!(cell(json!("1234.50")), Ok(Cell::Number(Decimal { units: 123_450, scale: 2 })));
        assert_eq!(cell(json!("-500")), Ok(Cell::Number(Decimal { units: -50_000, scale: 2 })));
        assert_eq!(cell(json!("0.5")), Ok(Cell::Number(Decimal { units: 50, scale: 2 })));
        // numeric(12,4) from PostgreSQL: zeros past the cents are fine, anything else is not money.
        assert_eq!(cell(json!("12.5000")), Ok(Cell::Number(Decimal { units: 1250, scale: 2 })));
        assert_eq!(cell(json!(null)), Ok(Cell::Blank));
        for bad in [
            json!("12.505"),
            json!("1,234.50"),
            json!("12."),
            json!(".5"),
            json!("--1"),
            json!(""),
            json!("1e3"),
            json!(12.5),
            json!(12),
        ] {
            assert!(cell(bad.clone()).is_err(), "{bad}");
        }
    }

    #[test]
    fn percent_is_stored_as_a_fraction_and_integers_take_numbers_or_digits() {
        let percent = Column {
            header: "Paid".into(),
            kind: Kind::Percent,
            total: false,
            decimals: None,
        };
        assert_eq!(
            percent.cell(&json!("87.5")).map(|c| match c {
                Cell::Number(d) => d.to_f64(),
                _ => f64::NAN,
            }),
            Ok(0.875)
        );
        let whole = Column {
            header: "Bills".into(),
            kind: Kind::Integer,
            total: true,
            decimals: None,
        };
        assert_eq!(whole.cell(&json!(42)), Ok(Cell::Number(Decimal { units: 42, scale: 0 })));
        assert_eq!(whole.cell(&json!("42")), Ok(Cell::Number(Decimal { units: 42, scale: 0 })));
        assert!(whole.cell(&json!("4.2")).is_err());
        assert!(whole.cell(&json!(4.2)).is_err());
    }

    #[test]
    fn reads_only_real_dates() {
        assert_eq!(
            parse_date("2024-02-29"),
            Some(ExcelDate {
                year: 2024,
                month: 2,
                day: 29
            })
        );
        for bad in [
            "2026-02-29",
            "2100-02-29",
            "2026-13-01",
            "2026-1-01",
            "01/12/2026",
            "1899-12-31",
            "2026-12-00",
        ] {
            assert_eq!(parse_date(bad), None, "{bad}");
        }
        assert_eq!(
            parse_local_datetime("2026-12-03T14:05"),
            Some((
                ExcelDate {
                    year: 2026,
                    month: 12,
                    day: 3
                },
                14,
                5,
                0
            ))
        );
        assert_eq!(
            parse_local_datetime("2026-12-03 14:05:09"),
            Some((
                ExcelDate {
                    year: 2026,
                    month: 12,
                    day: 3
                },
                14,
                5,
                9
            ))
        );
        assert_eq!(parse_local_datetime("2026-12-03T24:00"), None);
        assert_eq!(parse_local_datetime("2026-12-03T14:5"), None);
    }

    #[test]
    fn widths_follow_what_excel_shows() {
        let d = |units, scale| Decimal { units, scale };
        assert_eq!(money().shown_width(&Cell::Number(d(123_456_789, 2))), "KES 1,234,567.89".len());
        assert_eq!(money().shown_width(&Cell::Number(d(-50_000, 2))), "KES -500.00".len());
        let quantity = Column {
            header: "m³".into(),
            kind: Kind::Quantity,
            total: false,
            decimals: Some(1),
        };
        assert_eq!(quantity.shown_width(&Cell::Number(d(12_345_678, 4))), "1,234.6".len());
        assert_eq!(
            money().shown_width(&Cell::Date(ExcelDate {
                year: 2026,
                month: 12,
                day: 3
            })),
            "3 Dec 2026".len()
        );
        // A name in Kiswahili or with accents counts characters, not bytes.
        assert_eq!(money().shown_width(&Cell::Text("Wanjirũ".into())), 7);
    }

    #[test]
    fn column_letters() {
        assert_eq!(column_name(0), "A");
        assert_eq!(column_name(25), "Z");
        assert_eq!(column_name(26), "AA");
        assert_eq!(column_name(16_383), "XFD");
    }

    #[test]
    fn rounds_half_away_from_zero_for_the_width_only() {
        assert_eq!(round_to(125, 2, 1), 13);
        assert_eq!(round_to(-125, 2, 1), -13);
        assert_eq!(round_to(5, 0, 2), 500);
    }
}
