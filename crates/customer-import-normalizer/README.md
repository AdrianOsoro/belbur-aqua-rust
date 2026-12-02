# customer-import-normalizer

A Rust port of `App\Imports\Customers\CustomerImportNormalizer`. It checks and cleans one row of a customer
import (identifiers, phone, dates, opening reading and arrears, free text, status) and lists every issue as
an error or a warning. The PHP `CustomerImporter` still decides what to create.

## Use

Rows go in as JSON lines, all of an import's rows in one run:

```bash
customer-import-normalizer --today 2026-12-03 < rows.jsonl > results.jsonl
```

Input, one per line: `{"values": {"CustomerID": "…", "Name": "…", …}, "types": {"OpeningArrears": "number", …}}`.
A missing type means `text`. The other types are `number`, `date`, `formula` and `error`.

Output, one per line, in the same shape as `CustomerImportNormalizer::normalize()`:
`{"normalized": {field: value|null, …16 fields}, "issues": [{"code", "field", "message", "severity"}]}`.

It exits 2, naming the line on stderr, if a line isn't a JSON object.

## Keeping it in step with PHP

- **`tests/php_parity.rs`** runs all 7,829 rows of `tests/fixtures/php-answers.jsonl.gz` and requires the same
  values and the same issues, in the same order and with the same messages. The corpus tries every awkward
  cell value in every field as text, number and date cells, plus 2,000 random rows. It covers every issue
  code PHP can produce except `INVALID_TEXT_ENCODING`, which JSON input can't trigger.
- **The corpus is written by PHP:** `php tools/customer-import-normalizer/export-expected.php <path>` in
  belbur-aqua. Re-run it whenever `CustomerImportNormalizer` or `PhoneNumber::kenyan` changes, and commit the
  result here. If the parity test then fails, the port is behind.
- **PCRE details are reproduced on purpose.** Patterns without `u` are ASCII-only. With `u`, PHP also turns
  on UCP, so `\s` covers Unicode separators (and "K" matches the Kelvin sign case-insensitively). And
  `trim($value, " \t\u{00A0}")` strips bytes, not characters.

## Not in the app yet

The app calls the PHP normaliser one row at a time, from `CustomerImportPreview` and `CustomerImporter`. Using
this port means passing each import's rows to one run of the binary, with a `compare` mode like the
statement reader's. That's the next step, and worth taking before the next big import.
