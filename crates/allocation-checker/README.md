# allocation-checker

Replays every customer's payments and how they were spread over the charges, the way the app's
`PaymentService::applyCustomerCredit()` and `eligibleCharges()` do it, and lists any allocation whose history does
not add up, anything that held more than it should, and any oldest-first step the order would not have made. It is
a second, independent working of the part every balance and statement rests on.

```bash
php artisan billing:export-allocations > allocations.json   # or let billing:check-allocations run it nightly
allocation-checker allocations.json           # readable
allocation-checker --json allocations.json    # what the app keeps
```

Exit 0: nothing found. 1: findings. 2: the export could not be read (format other than 1, an amount the app does
not write).

## What it checks, for each customer

- **History** (`history`): each allocation's logged increases (`payment_allocation_operations`) and decreases
  (`payment_allocation_adjustments`) come to what it holds, and each decrease starts from the amount the log had
  reached. A gap means money was moved outside the app's own steps.
- **Totals** (`over_allocated`): at the end of every second, no payment had more spread over charges than its
  amount, and no charge had more paid on it than it then came to (a corrected bill's total before the correction,
  a cancelled reconnection's fee before it was cancelled).
- **Oldest first**, for every step the app made on its own (not those an administrator aimed at a charge):
  - the payment was not reversed (`reversed_payment`), and no older live payment still had money (`older_payment`);
  - no charge ahead of it in the order was still open (`charge_ahead`): not yet due last (an excused reconnection
    fee after that), balances brought forward first, then by date, kind and id, as `eligibleCharges()` sorts;
  - it moved the smaller of what the payment had left and what the charge still needed (`amount`);
  - the charge is one oldest-first pays (`not_fifo_charge`): not a new-service fee, not a void bill.

The order of each step is judged as things stood then: a bill's due date before a later correction, an approval
that excused a reconnection fee from its time on, a debit undone from the credit that undid it, the Nairobi date of
the step for "not yet due".

## One second

The database keeps whole seconds. Increases are put in order by their log id, and each allocation's own history by
its amounts (a decrease records what it started from). Events in other tables in the same second as a step cannot be
put before or after it, so a step is judged both ways and reported only if it breaks the rule either way: not
knowing the order can hide a finding, never make one up.

## Not checked

A customer with a reversed reading (the reversal deletes its bill's allocations with their history), and one with
any payment or charge from before `check_since` (the app's `billing.allocation_check_since`: the order rule as it is
now came in on 28 Nov 2026, and the log of increases on 11 Oct). The report counts them with the reason.

Ids, amounts and times only: no names or phone numbers.

## Parity with PHP

`tests/fixtures/app-allocations.json` holds the data of every test in belbur-aqua whose payments were all spread by
the real code (211 tests: 258 customers, 377 oldest-first steps, 47 decreases), exported by
`App\Queries\AllocationCheckExport`. The checker must find nothing in any of them. Tests that write allocations or
change bills straight in the database to set up their case are left out: the checker reports those, as it should. To
refresh it, run the suite with a teardown that writes each test's export, then bundle those the checker finds
nothing in (and that have a step to check) as `[{"test", "export"}]`.
