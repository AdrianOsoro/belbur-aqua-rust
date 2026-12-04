# receipt-verify

Checks the QR code on a Belbur Aqua payment receipt, so anyone (a landlord, a bank, an auditor, the customer)
can tell a genuine receipt from an edited one without calling the office.

**What it is for:** an exact check that runs in two places from one copy of the rules: in the browser, on the
app's public verify page (WebAssembly, offline once the page is loaded, nothing sent to the server), and on the
command line for staff and auditors. The signing is done by the app (PHP, libsodium); this crate only verifies,
so it has no secret and no randomness.

## The code

The app prints a QR code holding a link to its `/verify` page with the receipt's facts and an Ed25519 signature
after the `#` (browsers never send that part to the server):

```text
https://<app>/verify#1~iplRyzIx~R-00001~1500.00~2026-12-03~10234~CASH~<signature, base64url>
                     version, key id, receipt number, amount, date paid, customer number, method
```

- What is signed is exactly the text before the last `~`, prefixed by `belbur-receipt:`. The page shows the
  very characters that were signed.
- The **key id** is the first 8 characters of the public key (base64url). The checker is given the public keys it
  accepts (the app's current key and any retired ones it still lists); a code naming another key "cannot be
  confirmed".
- Fields are strict: amount `digits.two decimals` with no leading zeros or commas; a real calendar date;
  receipt and customer numbers of letters, digits and `. _ / -` (at most 40); the method in capitals. Anything
  else is *unreadable*, never read loosely. A new field or rule is a new version, refused by this one.
- **No names or phone numbers**: the code may be photographed and passed around.

## Rules

| Status | When | Exit (CLI) |
|---|---|---|
| `genuine` | Signed by a listed key and unchanged: "Genuine receipt: KES 1,500.00 paid 3 Dec 2026 (cash), receipt R-00001 for customer 10234." | 0 |
| `altered` | The signature does not match the details (amount, date, a number, the method, or the signature itself changed) | 1 |
| `unknown_key` | Signed with a key that is not listed: treat as not genuine until the office confirms | 1 |
| `unreadable` | Not a receipt code in the form above | 1 |

Signatures are checked with `verify_strict` (as libsodium does: no weak keys, no non-canonical signatures).

*Genuine* proves Belbur Aqua's system issued a receipt with these facts. It does **not** prove the payment still
stands: a payment reversed later (a mistake, money moved to another account) still has a genuine receipt. The
verify page says so, and to ask the office about a reversal.

## Command line

```bash
receipt-verify --key iplRyzIxRF9LKkaxpIfl1382G4w0M8PcDTmANXzrhZk 'https://…/verify#1~iplRyzIx~…'
receipt-verify [--json] request.json     # {"format": 1, "keys": ["…"], "receipts": ["link or code", …]}
```

Exit 0 when every receipt is genuine, 1 when any is not (each listed), 2 for a bad request or key (with a usage
line). No database, no network.

## WebAssembly

```bash
cargo build -p receipt-verify --release --target wasm32-unknown-unknown   # → target/…/receipt_verify.wasm
node --test crates/receipt-verify/js/receipt-verify.test.mjs
```

Same plain C interface as belbur-rules (`alloc`, `dealloc`, `verify_receipt`: JSON in, JSON out), loaded by
`js/receipt-verify.js`. Measured (3 Dec 2026, release build): 189 KB (78 KB gzipped); 0.2.0 (ed25519-dalek 3):
190 KB (80 KB gzipped). Loads in about 1 ms and checks a code in about 0.14 ms in Node 24 (0.13 ms in Node 22,
4 Dec 2026, the same for 0.1.0 and 0.2.0). (The musl build prints "dropping unsupported crate type `cdylib`":
expected, the binary does not need it.)

## Tests

`tests/fixtures/php-signed.json` holds codes signed by the app's own PHP with a published **test** key (written
by belbur-aqua's `tools/receipt-verify/export-fixtures.php`). They must all check here, and each changed amount,
date, number, method, key id or signature must not (`tests/php_signed.rs`); `tests/cli.rs` covers the tool
contract.

`tests/fixtures/dalek2-vectors.json` holds signatures written with ed25519-dalek 2 (what 0.1.0 shipped) before the
move to ed25519-dalek 3, from published test seeds: the same seeds must give the same public keys and the very
same signatures, every code must still be genuine, changed details and the wrong key must still fail, and
`verify_strict` must refuse the same hostile inputs (`tests/dalek2_vectors.rs`). Keep it: it is the proof that
receipts printed under 0.1.0 still check.
