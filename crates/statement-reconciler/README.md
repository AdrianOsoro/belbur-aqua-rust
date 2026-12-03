# statement-reconciler

Checks a single M-Pesa portal or KCB CSV against live payments. The CLI calls the statement-reader library.
It reports missing receipts on either side, amount differences, reversals still recorded, and payments without
a reference. Duplicate credits within one file sum. Reversed and ignored receipts are excluded from missing
receipts. Only in-period M-Pesa payments contribute to the recorded total, while matching receipts can
belong to another day or method. The covered dates are the Nairobi business dates of the first and last
received payments. All arithmetic uses integer cents.

Run `statement-reconciler --json statement.csv 10000 Africa/Nairobi ledger.json` (or `-` for the ledger
on stdin). Format 1 contains `from`, `to`, `codes` (all received and reversed codes), `ignored` (receipt
codes set aside) and `payments` (each ID once, normalized code, decimal amount and in_period boolean).
The app aliases free-form ledger references absent from the statement. The scope must agree with the
parsed CSV. Findings refer to payment IDs and original CSV record numbers. Laravel adds display details.
The program does not open a database or change a payment.

Exit 0 means everything matches, 1 means findings and 2 means the report could not be produced.
