# statement-reconciler

Checks a single M-Pesa portal or KCB CSV against live payments. The CLI calls the statement-reader library.
It reports missing receipts on either side, amount differences, reversals still recorded, and payments without
a reference. Duplicate credits within one file sum. Reversed and ignored receipts are excluded from missing
receipts. Only in-period M-Pesa payments contribute to the recorded total, while matching receipts can
belong to another day or method. The covered dates are the business dates in the supplied timezone of the first and last
received payments. All arithmetic uses integer cents.

Run `statement-reconciler --json statement.csv 10000 Africa/Nairobi ledger.json` (or `-` for the ledger
on stdin). Format 1 contains `from`, `to`, `codes` (all received and reversed codes), `ignored` (receipt
codes set aside) and `payments` (each ID once, normalized code, decimal amount and in_period boolean).
The app aliases free-form ledger references absent from the statement as #0, #1, and so on. An empty code means a payment without a reference. Codes must already be uppercase with whitespace removed. An out-of-period payment must match a statement code. The scope must agree with the
parsed CSV. Findings refer to payment IDs and original CSV record numbers. Laravel adds display details.
The program does not open a database or change a payment.

Exit 0 means everything matches, 1 means findings and 2 means the report could not be produced.

## Two files (0.2)
Use `--json --pair first.csv second.csv 10000 Africa/Nairobi ledger.json`. Ledger format 2 includes
`ranges`, the inclusive date range of credits in each file that has any. In-period ledger totals cover
the union of those ranges. Identical shared credits count once. When credited amounts differ between
files, that receipt has no amount in the received subtotal. Every reversal is listed for checking,
including a reversal in a file without new credits. The total is gross before reversals. Each overlap
and review item names the source file (1 or 2) and original CSV record number for each amount.
Missing receipts also carry separate `file` and `row` fields. A receipt present in both files with
an extra credit in either file is flagged for review. Equal amounts still count once and every source
row is shown. Conflicting amounts list all matching live payment IDs, including an empty list when
nothing is recorded. The CLI also accepts `--pair --json`.
