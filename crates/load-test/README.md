# load-test

Release 0.1.1 is the first that builds (0.1.0's release failed: it needed OpenSSL, which a static binary cannot link).
Release 0.2.0 moves to goose 0.19 (from 0.17), whose TLS and command-line libraries are maintained and free of
known security advisories; the load it sends and the command line are the same (see "Since 0.2.0" below).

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
  load-test --host https://staging.example --users 22 --increase-rate 4 --run-time 5m --report-file report.html
```

`load-test --help` lists goose's options (`-h` for the short list).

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

## Since 0.2.0 (goose 0.19)

- **`--hatch-rate` is now `--increase-rate`** in goose (and `--startup-time` is `--increase-time`); `-r` and `-s`
  are unchanged. load-test still accepts the old names, so existing notes and scripts keep working.
- **HTTPS trusts the machine's own certificates** (the system store, as a browser does) instead of a list built into
  the binary. Any normal Linux has them (`ca-certificates`); a bare container may need that package installed.
- Requests stay HTTP/1.1. A GET whose kept-alive connection the server closed just as it was sent is sent once more
  on a new connection, as a browser does (goose never repeats a POST, so readings and payments are sent once).
- Goose's summary and `report.html` look a little different, and a JSON `--report-file` has goose 0.19's layout.
  Goose also adds options of its own, such as `--threshold 'p95<500ms'` to fail the run when it's too slow.
