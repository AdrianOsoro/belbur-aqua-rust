# report-xlsx

Lays a report out as a proper Excel workbook. belbur-aqua offers *Download Excel* beside a report's CSV button
when this is installed (billing and collections, aged debt, a month's bills, a month's accounts journal); without
it the CSV works as before.

**What it is for:** a workbook the office and the accountant can open and use at once, which CSV cannot be: amounts
that are numbers shown `KES 1,234.50` (CSV amounts open as text or lose their cents in some locales), real dates,
totals that are formulas, a filter, a header that stays put. `rust_xlsxwriter` writes the file; nothing in PHP
does this without a large dependency.

## The workbook

Each report sheet has:

- the report's title and period, a blank line, then the header row: **bold**, frozen, with an autofilter over
  the header and the rows;
- columns as wide as what is shown in them (8 to 60 characters);
- money as numbers formatted `"KES "#,##0.00` (the letters are quoted: unquoted, Excel reads `E` as an exponent),
  dates as Excel dates (`d mmm yyyy`), percentages as fractions shown `0.0%`, quantities `#,##0.00`;
- a totals row of `SUM` formulas for the columns the app asks to total, with the exact sum cached under each
  formula (so a viewer that never recalculates still shows the right total); not when there are no rows, which
  say *Nothing to show for this period.*;
- landscape, one page wide, the header repeated on every printed page.

Then a sheet **About this report**: the report, the period it covers, when it was made (Nairobi time, a real date
and time) and by whom, the sheets and their row counts, the app's paragraphs on what the report covers, and two
standing lines (amounts are shillings to the cent; each total counts every row, a filter does not change it).

Text is always written as text: a customer name such as `=HYPERLINK(...)` is never run as a formula.

## Money is exact

Amounts arrive as decimal strings and are read as whole cents. An xlsx cell holds an IEEE double, so each amount
is stored as `cents / 100` worked out in doubles: the cents are exact below 2^53, the one division is correctly
rounded, so the cell holds the double nearest the amount, and every decimal of 15 significant digits or fewer
comes back exactly from that double. KES 10^12 with two decimals is 15 significant digits, so **every amount up to
KES 1,000,000,000,000.00 is exact**, in the file (`<v>1234.5</v>`) and in Excel; a larger amount, or a total
beyond it, is refused rather than stored inexactly. The tests check every cent to KES 2,000, 200,000 amounts spread
up to the limit, and the limit itself. Quantities (up to 4 decimals) and whole numbers are held to 10^15 in their
last place for the same reason.

## Format 1

```json
{
  "format": 1,
  "title": "Aged debt",
  "period": "As at 3 December 2026",
  "generated_at": "2026-12-03T14:05",
  "generated_by": "Office staff member's name",
  "about": ["Unpaid charges by how long they have been overdue ..."],
  "sheets": [{
    "name": "Aged debt",
    "title": "(optional; the report's title)",
    "period": "(optional; the report's period)",
    "totals_label": "(optional; \"Total\")",
    "columns": [
      {"header": "Customer", "type": "text"},
      {"header": "Total owed", "type": "money", "total": true},
      {"header": "Oldest due", "type": "date"},
      {"header": "Bills paid", "type": "percent", "decimals": 1},
      {"header": "Consumption (m³)", "type": "quantity", "decimals": 2, "total": true},
      {"header": "Bills", "type": "integer", "total": true}
    ],
    "rows": [["A customer", "1234.50", "2026-11-01", "87.5", "12.5000", 3]]
  }]
}
```

| Type | Value (`null` is an empty cell) |
|---|---|
| `text` | a string |
| `money` | a decimal string, up to 2 decimals (more only if zeros): `"1234.50"`, `"-500"` |
| `quantity` | a decimal string, up to 4 decimals; `decimals` shown (0 to 4, default 2) |
| `date` | `"YYYY-MM-DD"` |
| `percent` | percentage points as a decimal string: `"87.5"` is 87.5 %; `decimals` shown (default 1) |
| `integer` | a JSON integer or a string of digits |

`total` is for money, quantity and integer columns. `generated_at` is local time, `YYYY-MM-DDTHH:MM[:SS]`. New
optional fields may be added to format 1; anything else is format 2, which this version refuses.

## Use

```
report-xlsx [--json] <spec.json | -> <workbook.xlsx>
```

Exit 0: written (`--json` prints `{"format":1,"bytes":…,"sheets":[{"name":…,"rows":…,"columns":…}]}`). Exit 2:
the spec could not be read, a value is wrong (the message names the sheet, row and column) or the file could not be
written, with the usage line on stderr; the workbook is built in memory first, so nothing is written then. It never
exits 1: there is nothing to "find".

## Privacy: like fuzzy-match, a departure from the other tools

The other tools are sent references only. A report the office downloads has the customers' names in it (and the
month's bills, their phone numbers, as the CSV beside it does), so the spec carries them. The app sends the spec on
stdin, never to a file, writes the workbook to a private temporary file it deletes once sent, and this tool keeps
nothing, logs nothing and has no network.

## Tests

`cargo test -p report-xlsx`: unit tests for reading amounts, dates and the exact range, and CLI tests that write a
workbook and read it back with calamine (values, real dates, the formulas and their cached totals, the About
sheet) and from its XML (number formats, frozen header, filter range, widths), plus every refusal (exit 2, usage
line, no file).
