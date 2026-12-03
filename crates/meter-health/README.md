# meter-health

A health score for every installed meter, 0–100 (higher: replace sooner), and the list of meters to replace
first with the reasons, for the yearly meter budget. It adds points from what the app actually records about
each meter:

| Reason (`kind`) | What counts | Points | Why |
|---|---|---|---|
| `age` | Years since the earliest date the app has for the meter (its first installation anywhere) | 0 before 2 years, rising to 20 at 10 | Meters wear and run slow with age; age alone never puts a meter in "replace first" |
| `reported_faulty` | Walk-list reports *broken or stopped* / *missing or tampered with*, and meter fault jobs (not cancelled); one per month, and a job raised in the month of a walk-list report or the month after is that same report | 50, +10 each further month, up to 70. If read since with no fault job open (repaired?): 25, +5, up to 35 | A meter that does not work needs replacing whatever else is true |
| `could_not_be_read` | Walk-list reports *dial dirty, fogged or unreadable* (15, +8 each further month) and *buried or covered* (5 each); says how many of those months were estimated | up to 30 | A fogged dial is the meter's own condition; a buried meter is mostly its chamber. Locked gates, dogs and refusals are not the meter and count nothing |
| `stuck` | The last 2 or more actual readings did not move, after at least 1 m³ a month before | 20, +5 each further reading, up to 35; half when nothing was paid since (the house may be empty) | A stuck dial bills nothing. A meter that never recorded water in 3 or more readings: 10 (5 unpaid) |
| `fell_against_zone` | Its use as a share of its zone's typical meter (median of at least 10 meters' actual one-month bills that month), earlier half of its months against the later half: a fall of at least a quarter, from at least 2 m³ a month, and both of the last two months below where it started | up to 25 for a fall of 60% or more, scaled by months of readings (full from 6, needs 3) | Meters often run slow as they wear. A dry or wet month moves the whole zone, so it is not taken for the meter. The idea of meter-patterns' `fell_behind_zone`, over the whole history |
| `swapped_digit_questions` | Times the reading screen asked "did you mean …?" for this meter (from 2) | 5 each, up to 15 | One is a slip of the thumb; again and again, a dial that is hard to read |
| `jobs` | Meter check jobs staff raised (6 each) and billing queries (4 each) on the connection while this meter has been on it (not cancelled). Not the app's automatic re-reads for a held bill text: they follow one reading (a missing photo is among the reasons), and what they found is in the readings | up to 15 | Re-reads and bill complaints are what a misreading meter causes |

The score is the sum, at most 100. Bands: `replace_first` from 50, `plan` from 25, `watch` above 0, `none`. The list
is highest score first; on a tie the older meter, then the lower installation id.

Most meters have only a few months of bills (the app started in July 2026): every signal says what it needs and
says nothing without it, `fell_against_zone` says when it rests on fewer than 6 months and counts for less, and the
report's `history` says how much history the scores rest on (first and latest month, the median months of bills,
meters with fewer than 3, meters with 6 or more). Estimated bills are never taken as a meter's real use. It reads
only, and the export carries connection, meter and job numbers, never names or phone numbers.

## Use

```bash
php artisan meters:export-health --output=meters.json   # in belbur-aqua
meter-health meters.json             # the meters with a reason, highest first (exit 0: none, 1: some, 2: bad export)
meter-health --json meters.json      # what the app imports: every meter, ranked
```

In the app, `php artisan meters:health` (nightly at 01:35) does both and keeps the scores for *Water network →
Meters to replace first* (with a count by zone and a CSV). It does nothing while the binary isn't installed
(`METER_HEALTH_BINARY`, default `bin/meter-health`).

## Tests

`cargo test -p meter-health`: each signal on hand-made meters (and what does not count: a locked gate, one zero
month, a fall the whole zone had, one low month, estimates, a cancelled job, a single question), the ranking and
its tie-break, the history summary, the cap at 100, and the CLI's exit codes and JSON (`tests/cli.rs`).
belbur-aqua's `MeterHealthTest` runs the real binary on readings, walk-list reports, jobs, payments and bills the
app's own services made.
