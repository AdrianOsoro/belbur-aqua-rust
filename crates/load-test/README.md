# load-test

Release 0.1.1 is the first that builds (0.1.0's release failed: it needed OpenSSL, which a static binary cannot link).

Peak load for Belbur Aqua before go-live: many meter agents saving readings at once while M-Pesa payment
notifications arrive, all competing for the same customers' locks. Built on [goose](https://book.goose.rs).

**Only against a throwaway copy of the app.** It writes readings, bills and payments.

## Run it

On the test copy of the app:

```bash
php artisan loadtest:prepare --agents 20 --customers 400 --password 'a-long-test-password'
# and in its .env: MPESA_C2B_ENABLED=true, MPESA_CALLBACK_TOKEN=<32+ characters>,
# MPESA_ALLOWED_IPS empty (or including the machine running the test); then php artisan config:cache
```

From another machine:

```bash
BELBUR_LOADTEST_PASSWORD='a-long-test-password' BELBUR_MPESA_TOKEN='<the token>' \
  load-test --host https://staging.example --users 22 --hatch-rate 4 --run-time 5m --report-file report.html
```

Users are split 10 to 1 between meter agents and payments. Each agent signs in, downloads the round, and saves
the next meter's reading (5 to 20 m³ more) as fast as the app answers. That's the phone's offline endpoint,
which runs the same `ReadingService::record` as the reading screen. Payments are Daraja C2B confirmations for
customers LT-0001 to LT-0400.

## What to look for

- **Failures** (any non-2xx) in goose's summary or `report.html`. A 500 means look in the app's log. A 419 or
  401 means sessions or CSRF.
- **p95 and p99 times** for *save reading* and *M-Pesa payment*. Readings and payments both lock the customer,
  so contention shows up as long tails there.
- **Afterwards, in the app:** each meter has at most one reading for the day (the offline endpoint refuses
  doubles), and the payments are on the M-Pesa page.

Run it again with more `--users` until something gives. That's the margin you have at peak.
