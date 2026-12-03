# fuzzy-match

Two things the office works out by hand today, now with the reasons:

1. **Whose is this payment?** When a payer mistypes their customer number, the M-Pesa payment matches nobody and
   waits on the M-Pesa page. For each one, this ranks the customers it most likely belongs to (at most three),
   each with a confidence word and plain-English reasons. Staff confirm with one click; **nothing is ever
   assigned by this tool or by the app on its own.**
2. **Is this the same person twice?** Pairs of active customer records that are probably one person, for the
   data health page (*Customers who may be the same person*). Read-only: staff decide.

## Privacy: a departure from the other tools

The other tools never see a name or a phone number. This one has to: comparing them is the job. So:

- **The export carries only what the comparison needs:** for each active customer, its account numbers
  (customer number, earlier customer number, connection numbers), name, phone numbers as their last nine digits,
  its connections' addresses, and amounts (latest payments, unpaid bills, what it owes). For each unmatched
  payment: the account typed, the payer's name and phone as M-Pesa gave them, and the amount. Nothing else
  (no ID numbers, emails, KRA PINs, landlords, readings).
- **The report names nobody.** Customers and payments are referred to by id only. The reasons quote account
  numbers and amounts, never a name, a phone number or an address (a unit test checks this).
- It reads a file and prints a report: no database, no network, nothing kept.

## The rules

### Likely customers for a payment

Each reason has a weight; they combine as independent evidence (score = 1 − Π(1 − weight)).

| Reason | Weight |
|---|---|
| The account typed is one of the customer's numbers (a payment held back by hand) | 0.9 |
| The account typed is the customer's number with two neighbouring digits swapped (12354 for 12345) | 0.6 |
| ... with one digit different, left out or too many | 0.55 |
| ... two keystrokes away (numbers of 5 characters or more) | 0.3 |
| The payer's phone is the customer's phone (says how many customers share it, if more than one) | 0.6 |
| The digits M-Pesa shows of a hidden number (2547\*\*\*\*678) fit the customer's phone, at least 4 shown | 0.1 |
| The payer's name has all of the customer's names (2 or more), or 3 or more of them | 0.4 |
| The payer's name has 2 of the customer's names | 0.25 |
| The payer's name shares one name with the customer, and at most 2 customers have that name | 0.15 |
| The amount is exactly what the customer owes in all, or what is unpaid on one of its bills | 0.25 |
| The customer paid this amount 2 or more times in its latest payments | 0.2 |
| ... once | 0.1 |

- A customer is suggested only with an account, full phone or name reason: an amount or a hidden phone number
  alone suggests nobody (hundreds of customers pay KES 1,000).
- Name words match allowing one spelling slip (Jaro-Winkler ≥ 0.92, words of 4 letters or more); initials and
  titles are left out.
- **Confidence:** *very likely* from 0.75, *likely* from 0.5, *possible* from 0.3; below that, not suggested.
  When another customer's score is within 0.05, each is one step less sure (*very likely* → *likely* → *possible*),
  with "Another customer fits this payment about as well: check which one before assigning." So *very likely* is
  never said of two customers for one payment.
- At most three customers, highest score first, then lowest id.

### Customers who may be the same person

Only active customers sharing a phone number or an address are compared. A phone or address shared by more than
4 customers (a landlord's or caretaker's number, a block of flats) is not taken as evidence. An address of one
word (an estate's name) is too vague to compare; short forms are spelt out (Rd → road).

| Names | Same phone | Same address | Confidence |
|---|---|---|---|
| The same (or one has every name of the other) | yes | either | very likely |
| The same | no | yes | likely |
| 2 or more names in common | yes | either | likely |
| 2 or more names in common | no | yes | possible |
| Different | yes | yes | possible |

A shared phone alone is left to the app's own *Customers sharing a phone number* check.

## Format

Input (`"format": 1`; another format is refused):

```json
{"format": 1,
 "customers": [{"id": 7, "numbers": ["12345", "CON0042"], "name": "Jane Mwangi", "phones": ["712345678"],
                "addresses": ["Plot 12 Kiambu Road"], "recent_payments": ["1500.00"], "open_bills": ["1234.00"],
                "owed": "1234.00"}],
 "payments": [{"id": 3, "account": "12354", "payer_name": "JANE MWANGI", "payer_phone": "7*678", "amount": "1500.00"}]}
```

Amounts are decimal strings, read exactly into cents. A hidden phone number is its first and last digits around
one `*`.

Output (`--json`):

```json
{"format": 1, "payments_checked": 1, "customers_compared": 1,
 "suggestions": [{"transaction_id": 3, "candidates": [{"customer_id": 7, "confidence": "very likely", "score": 0.78,
   "reasons": ["The account typed, 12354, is this customer's number 12345 with two neighbouring digits swapped.", "..."]}]}],
 "duplicates": [{"customer_ids": [7, 9], "confidence": "likely", "reasons": ["..."]}]}
```

The score is for ordering; the office sees the confidence word and the reasons.

## Use

```bash
fuzzy-match export.json           # readable text
fuzzy-match --json export.json    # what the app imports; - reads standard input
```

Exit 0: nothing found. 1: suggestions or duplicates found. 2: bad input or usage (with a usage line).

In the app, `php artisan mpesa:find-likely-matches` (nightly) exports, runs this and keeps the results. It does
nothing while the binary isn't installed (`FUZZY_MATCH_BINARY`, default `bin/fuzzy-match`).

## Why strsim

[`strsim`](https://crates.io/crates/strsim) has what is needed, edit distance with a swap of neighbours counted
as one slip (optimal string alignment) and Jaro-Winkler for names, has no dependencies of its own, and builds
for static musl without fuss. `rapidfuzz` is faster and has token-set ratios, but the work here is small (a few
hundred customers against a few dozen payments, and only customers sharing a phone or an address for
duplicates), and the name rules above want word-by-word matching we can explain in a sentence anyway.

## Tests

`cargo test -p fuzzy-match`: each rule above on hand-made customers (a swap found, a short number not compared,
an amount or a hidden phone alone suggesting nobody, a common surname saying nothing, customers who fit about as
well each less sure, at most three), the duplicate rules (a shared phone alone and a crowded phone not counted),
exact money, a report with no names or phones in it, and the CLI's exit codes and usage line. belbur-aqua's
`FuzzyMatchTest` runs the real binary on customers, bills and payments the app made.
