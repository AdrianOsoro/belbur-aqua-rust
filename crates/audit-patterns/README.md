# audit-patterns

Looks across what staff did through the app over the last 90 days and lists patterns worth a look, each with the
reasons in plain English and the money involved. It never says anyone did wrong: there is often an innocent
reason, and each finding says what it might be.

| Kind | What it means | Needs |
|---|---|---|
| `many_downward_corrections` | One person lowered far more meter readings (Reading corrections) than colleagues in the same role, for the amount of work each did in the app. Estimates trued up or replaced by recording a reading are not counted | At least 10; colleagues with 100 or more things done; at least 3 times their rate, and a chance under 1 in 1,000 (Poisson) |
| `many_credits` | The same for credits and write-offs (refunds and debits are not credits) | As above |
| `just_under_threshold` | Write-offs, refunds, payment reversals and moves bunched in the tenth just under the approval limit | A limit, another active administrator, at least 5 in that band and 3 times as many as in the busier neighbouring band (the tenth below, or the tenth from the limit up) |
| `split_under_threshold` | One customer's write-off (or refund) made in parts within 7 days, each part under the limit, together at or over it | A limit, another active administrator, two customers or more |
| `month_end_credits` | Credits and write-offs bunched in the last 3 days of a month | At least 8 then; 3 times the calendar's share (or colleagues', with 10 or more of theirs, if higher), chance under 1 in 1,000 |
| `quick_reversals` | Payments reversed or moved by the person who recorded them, within 3 days of recording | At least 5; colleagues with 100 or more payments recorded; 3 times their rate, chance under 1 in 1,000 |
| `after_hours` | Readings lowered, credits, write-offs, refunds, reversals and moves made between 21:00 and 06:00 Nairobi time | At least 5, a quarter or more of theirs; with 10 or more of colleagues', 3 times their share |

"Work" is everything the app records with the person's name in the window: readings (estimates included),
payments recorded, adjustments, corrections, phone readings dealt with in the office, and other changes in the
activity log. A rate against work is fair only if people share the same kind of work: when one administrator
handles corrections or customer disputes by arrangement, their rate will stand out, and the finding says so.
With no colleague in the same role (one administrator), the rate patterns say nothing.

An action another administrator approved counts for the one who asked for it. Automatic actions (the system
user) are not counted for anyone.

Every finding has `money_cents` (what bills went down by, or the amounts credited, written off, refunded,
reversed or moved) and the report lists the most money first.

## Privacy

Staff are user ids and roles only; customers are customer numbers. No names, emails or phone numbers go in or come
out: the app shows names.

## Use

```bash
php artisan audit:export-actions --output=actions.json   # in belbur-aqua
audit-patterns actions.json          # one block per finding (exit 0: none, 1: findings, 2: bad export)
audit-patterns --json actions.json   # what the app imports
```

In the app, `php artisan audit:find-patterns` (nightly at 01:40, before the data health scan) does both and keeps
the findings for the data health page (*Staff actions worth a look*, administrators only). It does nothing while
the binary isn't installed (`AUDIT_PATTERNS_BINARY`, default `bin/audit-patterns`).

## Export format 1

```json
{"format": 1, "from": "2026-09-04", "to": "2026-12-02", "approval_threshold_cents": 500000,
 "staff": [{"user_id": 1, "role": "ADMIN", "active": true,
            "work": {"readings": 0, "payments": 12, "adjustments": 3, "corrections": 2, "offline_resolved": 0, "logged": 40}}],
 "corrections": [{"id": 5, "by": 1, "at": "2026-11-30T22:15:00", "kind": "manual",
                  "previous": 12340000, "corrected": 12040000, "bill_change_cents": -50000}],
 "adjustments": [{"id": 9, "by": 1, "approved_by": null, "at": "2026-11-30T10:00:00", "customer": "BA-00012",
                  "kind": "write_off", "amount_cents": 450000}],
 "reversals": [{"payment_id": 3, "recorded_by": 1, "recorded_at": "2026-11-02T09:00:00", "by": 1, "approved_by": null,
                "at": "2026-11-03T10:00:00", "customer": "BA-00012", "moved": false, "amount_cents": 150000}]}
```

Times are Nairobi wall times. Readings are ten-thousandths of a m³; money is cents. `kind` of a correction is
`manual`, `estimate_true_up` or `estimate_replaced`; of an adjustment `credit`, `write_off`, `refund` or `debit`.
`approval_threshold_cents` is left out (or null) when there is no limit. Unknown fields are refused.

## Tests

`cargo test -p audit-patterns`: each pattern found, and left alone with one event too few, with no colleagues to
compare with, or when colleagues do the same; the CLI's exit codes, usage line and JSON. belbur-aqua's
`AuditPatternsTest` runs the real binary on actions made through the app's own services.
