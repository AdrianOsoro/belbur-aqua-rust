# meter-patterns

Looks through every active meter's billing history for patterns the app's one-month checks can't see. The
app already flags a meter stuck at zero (`ZeroConsumption`) and one month far above usual
(`UnusualConsumption`); this finds three more:

| Kind | What it means | Typical cause |
|---|---|---|
| `swapped_digits` | Exactly one swap of neighbouring digits makes the reading fit the meter's usual use (and the next reading, if any), and the month before was ordinary | 1245 typed as 1425. It's nearly always the latest reading: the next true reading would be *lower* than the typo, which the app refuses |
| `sustained_drop` | The last 3 actual bills are all far below the 6 before (median under 30%, none above half), from at least 3 m³ a month, and not simply zero | A slowing or stuck meter, a bypass, an empty house |
| `steady_climb` | The latest 4 or more actual bills each rose, ending at least twice where they started and 5 m³ a month higher | A leak on the customer's side |
| `fell_behind_zone` *(0.2)* | Over the last two months (the latest month at least half the meters have), use is at most half of the meter's earlier months relative to its zone: the zone's median change over the same months, from at least 10 meters. Needs 3 bills, at least 3 m³ a month before, not zero since; the higher of the two recent months counts, so one low month is not a fall. Not when `sustained_drop` already says so | A slowing or stuck meter, a bypass, an empty house, not explained by a dry or wet month |
| `guessed_readings` *(0.2)* | The last 4 actual bills, a month each, used exactly the same, at least 2 m³ | Readings guessed instead of read |

Every finding has `water_at_stake`: the m³ a month its bills may be off by (for `swapped_digits`, in that one bill; `null` for `guessed_readings`). Findings come most water first. The export may give each installation a `zone` (0.1 ignores it).

Estimated bills are never taken as real use. It reads only.

## Use

```bash
php artisan meters:export-history --output=history.json   # in belbur-aqua
meter-patterns history.json             # one line per finding (exit 0: none, 1: findings, 2: bad export)
meter-patterns --json history.json      # what the app imports
```

In the app, `php artisan meters:find-patterns` (nightly at 01:45, before the data health scan) does both and
keeps the findings for the data health page (*Meter histories worth a look*). It does nothing while the binary
isn't installed (`METER_PATTERNS_BINARY`, default `bin/meter-patterns`).

## Tests

`cargo test -p meter-patterns` runs the detectors on hand-made histories: a swapped digit found, a spike no
swap explains left alone, a lasting drop found but a one-month dip and zero use left alone, a climb found,
ordinary meters silent, and estimates ignored. belbur-aqua's `MeterPatternsTest` runs the real binary on bills
the PHP billing code made.
