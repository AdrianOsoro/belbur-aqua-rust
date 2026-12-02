# collection-priority

Who to call first among the customers due for disconnection, from how they've paid this year, **with the
reasons**. belbur-aqua runs it each morning (`collections:prioritise`), and the disconnections page offers
*Who to call first* next to *Largest amount first*.

## Fairness

- **Only payment behaviour counts:** bills, the days they were paid, payments, and broken payment plans. The
  export has no names, places or phone numbers.
- **Every point comes with a sentence**, and the office sees the sentences, not just a number.
- **A good record lowers the score.**
- **It only orders** the same list the disconnection rule already makes. Nobody is added or dropped.

## The rules

| Reason | Points |
|---|---|
| No payment for 60 days or more | 10, plus 1 for every 6 days beyond 60 (at most 30) |
| No payment at all in the last 12 months | 30 |
| Owed more at the end of each of the last three months | 20 |
| Paid late (15+ days after due) on 4 or more of the last 6 paid bills | 10 |
| Broke a payment plan in the last 6 months | 15 |
| Paid on time on 5 or more of the last 6 bills, and paid in the last 45 days | −20 |

Scores never go below zero. Ties go by customer id.
