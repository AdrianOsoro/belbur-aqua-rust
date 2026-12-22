# belbur-aqua-rust

Rust components for [Belbur Aqua](https://github.com/AdrianOsoro/belbur-aqua). They're kept out of the
Laravel repo so Rust work can move freely without any risk to the live system.

| Crate | What it does | Replaces |
|---|---|---|
| [`statement-reader`](crates/statement-reader) | Reads M-Pesa portal and KCB statements (CSV) into payment rows | `App\Mpesa\StatementReader` |
| [`statement-reconciler`](crates/statement-reconciler) | Checks one statement or a pair against live payments, counting shared receipts once and showing both source rows | The comparison in `App\Mpesa\StatementReconciliation` |
| [`customer-import-normalizer`](crates/customer-import-normalizer) | Checks and cleans customer import rows | `App\Imports\Customers\CustomerImportNormalizer` |
| [`belbur-rules`](crates/belbur-rules) | The billing and reading rules, shared by these tools and (as WebAssembly) the agent's phone, including the swapped-digit suggestion and the billing engine's band modes, minimum charge and levies | Mirrors `ConsumptionCheck` and `BillingService::calculateForTariff()` (replaces nothing) |
| [`load-test`](crates/load-test) | Many agents saving readings while payments arrive, before go-live (throwaway copies only) | Adds a tool (replaces nothing) |
| [`collection-priority`](crates/collection-priority) | Who to call first among customers due for disconnection, with the reasons | Adds an ordering (replaces nothing) |
| [`meter-patterns`](crates/meter-patterns) | Swapped digits, drops (a meter's own, or against its zone), steady climbs and guessed readings in meters' billing histories, most water first | Adds to the data health page (replaces nothing) |
| [`meter-health`](crates/meter-health) | A health score for every installed meter and the ones to replace first, with the reasons (age, faults reported, months it could not be read, a stuck dial, use falling against its zone, repeated swapped-digit questions, meter jobs) | Adds a page for the meter budget (replaces nothing) |
| [`ledger-seal`](crates/ledger-seal) | Tamper-evident money records: a nightly fingerprint chain of every bill, payment and adjustment, and the changes no one explained (the fingerprint is texted to staff) | Adds a data health check and a nightly text (replaces nothing) |
| [`bill-checker`](crates/bill-checker) | Works every bill out again from readings and tariffs and lists any that differ, and any still counting from a reversed reading | Checks `BillingService::calculateForTariff()` (replaces nothing) |
| [`estimate-checker`](crates/estimate-checker) | Works every estimated reading out again from the meter's history (the premises through changes of owner, runs of estimates, days the water was off, the zone's month) and lists any the rules give differently or would have refused | Checks `EstimationService::preview()` (replaces nothing) |
| [`allocation-checker`](crates/allocation-checker) | Replays every customer's payments and lists any allocation whose history does not add up, anything that held more than it should, and any oldest-first step the order would not have made (an older bill still open, an older payment with money left) | Checks `PaymentService::applyCustomerCredit()` (replaces nothing) |
| [`fuzzy-match`](crates/fuzzy-match) | Likely customers for M-Pesa payments nobody could match, and customer records that are probably one person, with the reasons. Compares names and phones (see its README) | Adds to the M-Pesa page and the data health page (replaces nothing) |
| [`audit-patterns`](crates/audit-patterns) | Staff actions worth a look: many readings lowered or credits given against colleagues, amounts just under or split around the approval limit, month-end credits, quick reversals of one's own payments, changes made at night. Staff by id and role only | Adds a data health check for administrators (replaces nothing) |
| [`bill-review`](crates/bill-review) | Ranks a month's bills by the money at stake if they are wrong, with the reasons (far from the customer's own usual or its zone, estimates in a row, a jump in the total, a large first bill), so the riskiest are checked before their texts go out | Adds to the billing run and Bill texts to approve (replaces nothing) |
| [`receipt-verify`](crates/receipt-verify) | Checks the signed QR code on a payment receipt: in the browser on the app's public verify page (WebAssembly, offline) and on the command line, so an edited receipt shows as not genuine | Adds a check (replaces nothing; the app signs) |
| [`report-xlsx`](crates/report-xlsx) | Lays a report out as an Excel workbook: KES amounts exact to the cent, real dates, a frozen bold header, a filter, SUM totals and an *About this report* sheet | Adds *Download Excel* beside report CSVs (replaces nothing) |

## How this repo and the app fit together

1. **Work happens here.** Branch, experiment, open PRs. CI runs formatting, Clippy and the tests,
   including each crate's PHP parity fixtures.
2. **A tag publishes a release.** Bump the crate's `version` in its `Cargo.toml`, merge, then tag
   `<crate>-v<version>`, for example:
   ```bash
   git tag statement-reader-v0.2.0 && git push origin statement-reader-v0.2.0
   ```
   The release workflow checks the tag matches `Cargo.toml`, tests the crate, then publishes a static x86_64
   Linux binary (`<crate>-x86_64-linux`) and its `SHA256SUMS`.
3. **The app adopts a release in its own PR.** It pins a version (`deploy/statement-reader.version` in
   belbur-aqua), and every Rust component there is off unless switched on in `.env`, so PHP is always the
   fallback.

Nothing here is deployed until the Laravel repo pins it, and nothing there waits on this repo.

## Keeping a port in step with the PHP original

Each crate's `tests/fixtures/` holds input files with `<name>.expected.json`: what the PHP code answered for
that file. The canonical fixtures live in the Laravel repo, and its export script writes both:

```bash
cd ../belbur-aqua
php tools/statement-reader/export-expected.php ../belbur-aqua-rust/crates/statement-reader/tests/fixtures
```

Re-run it whenever a fixture is added or the PHP code changes, then commit the result here. If the Rust tests
then fail, the port has fallen behind PHP.

## Development

```bash
cargo test                       # everything
cargo build --release -p statement-reader
cargo fmt --all && cargo clippy --all-targets -- -D warnings
```
