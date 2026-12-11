# ledger-seal

Tamper-evident money records for belbur-aqua. Each night the app exports its bills, payments and adjustments
(their money facts only), every earlier night's fingerprint and changes, and which records its own trail explains
(a bill corrected through a bill revision since the last seal). This tool, independently of the app:

1. **Checks the chain.** Each night's root is SHA-256 of the night before's root, the date and that night's changes.
   A stored night that no longer follows from its changes is reported (`broken_on`).
2. **Compares every record with its sealed version**, taken from the chain itself rather than from a separate list
   someone could edit. A record changed without the app's own trail is a finding (`changed`), and so is a sealed
   record that has gone (`deleted`). Each is reported once: it is sealed as it now is.
3. **Seals tonight.** It returns tonight's changes (deleted records as `-`), root and **fingerprint**: the root's first
   eight hex digits, as `7F3A-91C2`.

The app texts each night's fingerprint to the staff phones in Settings. **That is what makes a rewrite visible.**
Someone with database access who edits a record *and* rewrites the nights after it to match gets a chain that
checks out on its own, but whose fingerprints no longer match the texts already on staff phones.

A record's hash covers its key and its fields sorted by name (`name=value` lines, escaped; a null field is just
`name`), so it never depends on the order fields arrive in.

## Nights removed or rewritten: `verify`

The chain cannot show that nights were **removed**, or that all of it was rewritten to match: what is left still
follows. `verify` compares the app's nights with copies of their roots kept where the app's server can add but not
delete (its backup bucket):

```bash
ledger-seal verify nights.json copies.txt [accepted.txt]
```

- `nights.json`: `{"format": 1, "days": [{sealed_on, root, changes}]}`, oldest first, as in an export.
- `copies.txt`: `YYYY-MM-DD <root>` a line. A date may have two roots: the app can only match one, so that is a finding.
- `accepted.txt`: copies, in the same form, that are out of date for a known reason (the database was restored from a
  backup). Each line excuses only that night and root.

Same exit codes. A night with no copy is only counted as uncopied.

## Use

```bash
ledger-seal --json export.json      # or - for stdin
```

Exit 0: the chain holds and nothing changed outside the app. Exit 1: something to look at. Exit 2: bad input or
usage. No database, no network.

Format 1: `{"format": 1, "sealed_on": "YYYY-MM-DD", "days": [{sealed_on, root, changes: {key: hash}}] (oldest first),
"records": [{key, fields: {name: string|null}}], "explained": [key]}`.
