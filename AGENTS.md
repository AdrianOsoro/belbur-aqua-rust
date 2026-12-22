# Working on belbur-aqua-rust

Rust tools for the Laravel app **belbur-aqua** (water billing, Kenya). The app adopts each tool's pinned release,
**off by default**, and always works without it. Read belbur-aqua's `CONTRIBUTING.md` too: the app-side rules live there.

## Ground rules
- **Never push to `main`, never merge your own PR.** Branch from `origin/main`, one tool or change per PR.
- **Never move or delete a published tag.** A mistake found after a release is fixed forward with a patch release
  (0.2.0 → 0.2.1). Releases are tagged after the PR merges.
- **Rust where it earns its place:** an exact engine shared by the phone (WebAssembly) and the server, an
  independent second check on money, or heavy maths in a small tool. Not for speed alone: measured, the existing
  ports are about as fast as PHP once process start-up and JSON are counted. Say what a new tool is for.
- **New features start here (owner's choice, 22 Dec 2026):** no wholesale port of the app. A new feature's logic
  (calculations, matching, scoring, checks on money) goes in a tool here where it fits; the app keeps the glue
  (export, page, schedule, findings table), and a feature that is mostly screens stays PHP. So this repo grows
  and a later port gets smaller. The app's checklist for adopting a tool is in belbur-aqua's `CONTRIBUTING.md`.
- **The app runs every report tool the same way** (`App\Support\RustTool`): the export as a file path or `-`, with
  `--json`, and exactly the exit codes below. A tool that answers any other way needs its own runner in the app, so
  keep to the contract.

## Layout and releases
- One crate per tool under `crates/`, edition 2024, in one workspace.
- A tag `<crate>-v<version>` releases a static musl binary `<crate>-x86_64-linux` and `SHA256SUMS`
  (`belbur-rules` releases its `.wasm` and JS loader instead). CI builds the musl binaries on every PR, so a release
  never fails to build (it did once, over OpenSSL: use rustls, and musl-tools' `musl-gcc` for its C).
- Keep `README.md`'s tool table and the crate's own `README.md` (what it finds or does, and its rules) up to date.

## The tool contract
- **Input:** a file path or `-` for stdin; JSON with a `"format": N` field. Refuse a format you don't read.
  New optional fields may be added without a new format (`#[serde(default)]`); anything else is a new format.
- **Output:** JSON on stdout (`--json`), or readable text.
- **Exit codes:** 0 nothing to report, 1 something found (not a failure), 2 bad input or usage, with a usage line on
  stderr. The app's installer smoke-tests a binary by running it with no arguments and expecting 1 or 2 with usage.
- **No database, no network.** Tools read what the app exports and print a report; the app stores it.
- **No personal data** in exports or reports: connection and meter numbers, never names or phone numbers. The one
  exception is `fuzzy-match`, whose job is comparing names and phones: its export carries only what that needs and
  its report names customers by id only (see its README).

## How code is written here
- **Money and readings are exact:** integers (cents; readings in ten-thousandths of a m³), never floats. Floats are
  fine for statistics (ratios, medians), never for an amount billed.
- Words for office staff are plain English sentences with the numbers in them ("Use fell from about 12 to about
  5 m³ a month in August 2026 ..."). Anything that could cast suspicion on a person says *check*, never accuses,
  and must be exactly true.
- Comments say why. Constants that encode a rule are named and documented.
- Work out shared values once (a zone's median once, not per meter).

## Checks before a PR
`cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`. Unit tests name the case they
protect and include any reviewer's reproduction. PR body: **Why**, **What**, **Tests**; say what you measured and
what you didn't run.
