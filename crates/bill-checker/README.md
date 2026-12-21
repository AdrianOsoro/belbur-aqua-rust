# bill-checker

Works every Belbur Aqua bill out again from its readings and its tariff, independently of the PHP app, and lists
any bill whose stored charges differ from what the billing rules give. It reads only and can't change a bill.

The app's data health checks test that the books are *consistent* (nothing over-allocated, every reading
billed). This checks that each *charge* is right.

## Use

On the server (or anywhere with a copy of the export):

```bash
php artisan billing:export-for-check 2026-11 --output=bills-2026-11.json   # one billing month
php artisan billing:export-for-check --output=all-bills.json               # every bill

bill-checker bills-2026-11.json          # a summary and one line per finding
bill-checker --json bills-2026-11.json   # the same as JSON
php artisan billing:export-for-check 2026-11 | bill-checker -    # or straight from the export
```

| Exit | Meaning |
|---|---|
| 0 | Every bill matches the rules |
| 1 | Findings, listed |
| 2 | The export couldn't be read or checked (wrong format, a missing tariff) |

The export contains bill numbers, readings, charges and tariffs only: no customer names, phone numbers or
payments, except the amounts that were on a reversed bill.

## What it checks

For each bill, against the bill's own tariff (as a correction recalculates it):

| Check | Rule |
|---|---|
| `consumption` | current reading − previous reading |
| `rate_per_m3` | the band for the use per month. For a bill covering more than one month, that's the average **truncated** to 4 decimals: 27.9999 m³ over two months is 13.9999 a month. |
| `consumption_charge` | all the water used × the rate, to the cent, **halves rounded up** (2100.045 → 2100.05) |
| `standing_fee` | the tariff's standing fee × months covered |
| `total_charges` | consumption charge + standing fee |
| `current_below_previous`, `no_bracket` | bills the app would have refused to make |

Separately, it checks the bill is on the tariff in force for the connection's category in that month:

| Check | Meaning |
|---|---|
| `tariff` | another tariff was in force. It uses the connection's category *now*, so a connection moved to another category since being billed shows up here: worth a look, but not necessarily wrong. |
| `no_tariff_in_force` | no tariff covers that month and category |

Since 0.2.0 (export format 2), also:

| Check | Rule |
|---|---|
| `months_covered` | From the month after the connection's previous billing reading (or, for a first bill, its first billable month: the latest of the first meter's fitting, its starting reading's round and the connection's start) to the bill's month, leaving out months disconnected throughout; at least one (`BillingService::monthsCovered`) |
| `due_date` | The tariff's due days after the bill was issued; a corrected bill may be due later, never sooner |

Not checked: payments, except what a reversal gave back (0.5.0).

## How it's kept honest

- **Exact arithmetic.** Amounts are whole numbers of ten-thousandths (readings) and cents (money) in `i128`,
  with no floats, so the results are bcmath's to the last digit.
- **`tests/fixtures/app-bills.json`** holds bills made by the real PHP billing code, written by
  `tests/Feature/BillCheckExportTest.php` in belbur-aqua with `BILL_CHECK_FIXTURE_OUT` set. It covers both bands,
  a two-month bill and a half-cent charge. That Laravel test also runs this binary (with
  `BILL_CHECKER_BINARY` set) and requires it to agree with every bill and catch one changed by a cent.
- **`tests/properties.rs`** checks each rule on 5,000 random bills, and that a one-cent error in any charge is
  caught.

When `BillingService::calculateForTariff()` changes, change `calculate()` in `src/lib.rs` to match, add a bill
to the Laravel test's scenario if the change needs one, and regenerate the fixture.

## Format 3 (0.3.0): the billing engine

A tariff may charge its bands **step by step** (`band_mode: "STEPPED"`: each band its own part, from its minimum
to the next band's, both times the months covered; each band's charge rounded to the cent) and set a **minimum
charge** a month (the bill is topped up to the minimum times its months, as its own line). Each bill carries its
`water_bands` and `minimum_top_up`, and both are checked: band for band, and the top-up to the cent. The rules
come from `belbur_rules::bill::calculate_tariff`, which matches PHP on over 7,000 bills (belbur-rules'
`bill_parity` test). Formats 1 and 2 are still read (whole-band, no minimum).

## Format 4 (0.4.0): levies

A tariff may carry levies (`levies: [{name, percent}]`), each a percentage of the bill's consumption charge only
(not the standing fee or a minimum top-up), to the cent, halves away from zero. Each bill carries its `levies`
(`[{name, percent, amount}]`) and `levies_total`; both are checked line for line, and the total includes them.

## Reversed readings (0.5.0)

The app can take back a reading recorded by mistake, with its bill. The export then lists it under `reversals`
(`[{id, bill_id, connection_id, meter_installation_id, billing_period, previous_reading, reading_value, bill, paid,
released_amount}]`; `bill` is the copy the app kept, `paid` what each payment had on it) and gives each bill its `meter_installation_id`. Both are optional, so the format stays 4: an older app's export reads as before, and
an older checker ignores them.

| Check | Meaning |
|---|---|
| `reversed_bill_back` | a reversed bill is among the bills again. Ids are never used twice, so something put it back |
| `starts_from_reversed` | a bill starts at a reversed reading of its meter, and no other bill of that meter ends there, so the water before it would never be billed. Only checked when the export has every month |

Each reversal is also worked out again from the copy the app kept. These are listed apart (`reversal_findings`, naming
the `reversal_id`), because the bill they are about is gone:

| Check | Meaning |
|---|---|
| `kept_bill` | the kept bill's charges are not what its readings and tariff give |
| `kept_reading` | the kept bill does not end at the reading that was reversed |
| `released` | the money given back is not the sum of what was paid on the bill, to the cent |
| `released_above_bill` | more was given back than the bill charged |
