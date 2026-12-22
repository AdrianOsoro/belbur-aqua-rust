# estimate-checker

Works every estimated reading out again from the meter's history, the way the app's `EstimationService::preview()`
and `ZoneAdjustment` did when it was made, and lists any the rules give differently or would have refused. It is a
second, independent working of the part that has gone wrong before: choosing what an estimate averages.

```bash
php artisan billing:export-estimates > estimates.json   # or let billing:check-estimates run it nightly
estimate-checker estimates.json           # readable
estimate-checker --json estimates.json    # what the app keeps
```

Exit 0: every estimate checks out. 1: findings. 2: the export could not be read (format other than 1, a value the
app does not write).

## What it works out, for each estimate

- **The premises:** the connection's meters and those of the connections it took over by a change of owner.
- **Whether to estimate at all:** not for a month before the meter was fitted; not past the limit of months in a
  row without an actual reading (`max_consecutive`, counted in months of water); not without a bill from an actual
  reading; not from fewer than 20 days of readings.
- **The average:** the last `history_bills` bills up to the last actual reading, never cutting through a run of
  estimates and the bill that settled it, each counted by the months it charged, or by its days when read over an
  odd span or after the water was off.
- **The zone:** the median of how the meters read in the zone this month used water against their usual, capped,
  to whole percent (`ZoneAdjustment`).
- **The reading:** the meter's last billing reading (through changes of owner) plus the average for each month
  the bill covers.

The arithmetic is in `belbur-rules` (`estimate`), the choosing here.

## As it stood then

Each estimate is checked against the history the app could see when it made it: readings and bills recorded
before it (by id), and installations and status events recorded by then. An estimate whose history changed since
is **not checked**, and the report counts it with the reason: lowered or corrected since; earlier readings or bills
corrected, reversed or voided since; the zone or its compared readings changed since; or its bill voided. Estimates
made before `check_since` (the app's `billing.estimation.check_since`) were made under earlier rules and are left
out. The app's settings come in the export; a setting changed since an estimate was made will show it as different.

## Findings

`different` (the rules give another reading, with how they worked it out) or `refused` (the rules would not have
estimated it, and why). Readings and ids only: no names or phone numbers.

## Parity with PHP

`tests/fixtures/app-estimates.json` holds the data of every test in belbur-aqua that makes an estimate through the
real code (26 tests, 42 estimates), exported by `App\Queries\EstimateCheckExport`. The checker must agree with all
of them (8 are skipped because the tests then lower or replace them). To refresh it, run those tests with a
teardown that writes each test's export, then bundle the files as `[{"test", "export"}]`.

Floats are as PHP's: the span in months and the zone ratios. The zone ratio is worked from the decimals in floating
point, where PostgreSQL divides in `numeric` first; the two can differ in the last bit, which matters only if the
median lands exactly on a half percent.
