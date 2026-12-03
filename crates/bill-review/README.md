# bill-review

Ranks one billing month's bills by the money at stake if they are wrong, each with the reasons in plain English,
so the office checks the riskiest before their bill texts go out. The app already holds bill texts for approval
and flags a reading against the meter's last three bills; this looks wider and puts a sum on each bill, so a
month of 400 texts is not checked in street order.

| Kind | When | Money at stake |
|---|---|---|
| `high_use` | Water a month at least twice the customer's usual (the median of its last six read bills, three needed), at least 5 m³ more, and over 1.25 times its highest of those bills | This bill less its usual bill |
| `low_use` | At most half its usual, at least 5 m³ less, under 0.8 times its lowest of those bills, and not next to nothing | Its usual bill less this one: what the next reading makes up if this one is too low |
| `zero_use` | Under 1 m³ a month on a connection that is on, from a customer who usually uses 3 m³ or more, when none of those read bills was that low | As `low_use` |
| `zone_high` / `zone_low` | Far from the other read bills of the same zone and tariff category this month (10 others needed): 3 times their median and 10 m³ more, or a quarter and 5 m³ less. For a customer with no history, the only comparison; otherwise only beside `high_use` or `low_use`/`zero_use`, so a household that always uses a lot is not flagged every month | The difference from their typical bill |
| `estimates_in_a_row` | The second estimated bill in a row or more (one estimate is routine: the billing run lists them and the next reading settles it) | Everything billed since the meter was last read |
| `total_jump` | The total at least twice its usual bill and KES 1,000 more, while its water is at most 1.5 times usual (a wrong tariff or category, a minimum charge, a fee) | This bill less its usual bill |
| `first_bill_large` | A connection's first bill at least twice what comparable customers in its zone were billed, and KES 1,000 more: usually an out-of-date opening reading | The difference from their typical bill |

Estimated bills are never taken as what a customer used. A bill's money at stake is its largest reason's; bills
come largest first, at most 50 (`flagged` counts them all). Every reason is worded as something to check, never
as a mistake found, with the figures in it: "Used about 8 m³ a month in its last 6 read bills; this bill is for
41 m³ (KES 7,995, about KES 6,795 more than its usual bill). Check the reading before the text goes out."

Money is whole cents (integers); water is read as the stored decimal string. Medians and ratios are floats, used
only to decide and to say "about". It reads only the export: bill and connection ids, no names or phone numbers.

## Use

```bash
bill-review export.json            # one block per bill (exit 0: nothing to check, 1: bills listed, 2: bad export)
bill-review --json -  < export.json  # what the app imports
```

Export format 1 (the app's `App\Queries\BillReviewExport`):

```json
{"format": 1, "period": "2026-10-01",
 "bills": [{"bill_id": 7, "connection_id": 3, "zone": "Zone A", "category": "DOMESTIC", "active": true, "months": 1,
            "previous_reading": "120.0000", "consumption": "41.0000", "total_cents": 799500, "estimated": false,
            "earlier": [{"period": "2026-09-01", "months": 1, "consumption": "8.0000", "total_cents": 120000, "estimated": false}]}]}
```

`earlier` is the connection's bills before the month, oldest first (the app sends twelve). The report:
`{"format": 1, "period", "bills_reviewed", "flagged", "bills": [{"bill_id", "connection_id", "at_stake_cents",
"reasons": [{"kind", "detail", "at_stake_cents"}]}]}`.

In the app, `php artisan billing:review-bills` (each morning at 06:20, after month-end's estimates; after Estimate
all; and *Check again* on the billing run) keeps the report: the billing run lists the bills, and *Bill texts to
approve* marks their held texts *worth checking first* and can show them riskiest first. It does nothing while
the binary isn't installed (`BILL_REVIEW_BINARY`, default `bin/bill-review`).

## Tests

`cargo test -p bill-review`: each signal found, and left alone where it would be a false alarm (a customer's own
range, a small user, a two-month bill, a disconnected connection, too few neighbours, another category, one
estimate), the ranking and the cap, the wording, and the CLI contract. belbur-aqua's `BillReviewTest` runs the
real binary on bills the app's `ReadingService` and `BillingService` made.
