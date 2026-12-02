# statement-reader

A Rust port of `App\Mpesa\StatementReader`. It reads an M-Pesa portal export or a KCB bank statement (CSV)
into the payments the statement shows. It reads only: the PHP app still decides what gets recorded.

## Use

```bash
statement-reader --max-rows 10000 --timezone Africa/Nairobi statement.csv
```

| Exit | stdout | Meaning |
|---|---|---|
| 0 | `{"columns", "rows", "skipped", "reversals"}` | The same shape as `StatementReader::read()`, with `paid_at` in RFC 3339 |
| 2 | `{"error": "…"}` | A problem with the upload, worded for the person (PHP raises a `ValidationException`) |
| 1 | (message on stderr) | A server problem, such as bad arguments |

For example, to list the receipts it would pick up:

```bash
statement-reader --max-rows 10000 --timezone Africa/Nairobi statement.csv \
  | jq -r '.rows[] | "\(.receipt)  \(.amount)  \(.account)"'
```

## In the app

The app runs this binary through `App\Mpesa\RustStatementReader`. `MPESA_STATEMENT_READER` chooses the mode:

- `php` is the default: this binary isn't used.
- `compare` runs both readers and uses PHP's answer, logging agreement or the rows and fields that differ.
- `rust` uses only this binary.

Installing a release on the server is covered in belbur-aqua's `DEPLOYMENT.md`.

## Keeping it in step with PHP

- Every rule in `src/lib.rs` carries the same comment as the matching line in `StatementReader.php`.
- `tests/php_parity.rs` reads every file in `tests/fixtures/` and compares the result with PHP's answer in
  `<name>.expected.json`, key order included. Those files come from the Laravel repo's
  `tools/statement-reader/export-expected.php`.
- The Laravel repo's `StatementReaderParityTest` also runs both readers side by side whenever the binary is
  installed.

## Known gaps

- **Free-form dates.** For dates outside its fixed formats (and without a `/`), PHP falls back to Carbon's
  parser, which accepts almost anything. This port accepts a fixed list instead: ISO 8601 and forms like
  `05 Nov 2026 08:05`. A date only PHP can read shows up as a disagreement in `compare` mode.
- **Invalid UTF-8.** It's read with replacement characters, where PHP keeps the raw bytes. Such a file
  already fails later in PHP when it's stored, so this is unlikely to matter.
