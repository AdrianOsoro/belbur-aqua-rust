# belbur-rules

Belbur Aqua's rules in one place, so a rule can't say one thing on the agent's phone and another in a
server-side tool:

| Module | Rule | PHP original |
|---|---|---|
| `consumption` | The high-use question ("far above this meter's usual use: check the dial"), and the phone's checks on a typed reading | `App\Services\ConsumptionCheck` |
| `bill` | What a bill charges for two readings on a tariff | `BillingService::calculateForTariff()` |
| `fixed` | Exact decimals as whole units, with no floats | `App\Support\Decimal` (bcmath) |
| `php` | The PHP number behaviours messages depend on: `(string) $float`, `round()`, `Decimal::format()` | PHP 8.4 |

It's used two ways:

- **As a Rust library** by the other crates. `bill-checker` uses `bill` and `fixed` from here.
- **As WebAssembly on the phone.** The reading screen in belbur-aqua loads `belbur_rules.wasm` with
  `js/belbur-rules.js` and asks it the high-use question when there's no signal. It's the same code, and the
  same sentence, as the server.

## Build

```bash
cargo test -p belbur-rules
rustup target add wasm32-unknown-unknown
cargo build -p belbur-rules --release --target wasm32-unknown-unknown   # → target/…/belbur_rules.wasm (158 KB, 65 KB gzipped)
node --test crates/belbur-rules/js/belbur-rules.test.mjs              # the built .wasm, through the loader
```

The interface has no generated glue: the module exports `alloc`, `dealloc` and one function per rule, each
taking JSON and returning JSON (see `src/wasm.rs`). `js/belbur-rules.js` is the whole loader:

```js
const rules = await loadBelburRules('/build/belbur_rules.wasm');
rules.checkReading({ reading: '80', previous_reading: '20.0000', usual_use: '10.0000', months: 1 });
// → { high_use: "That is 60.00 m³ since the previous reading (20.00), more than three times the usual 10.00 m³. …" }
```

A `belbur-rules-v<version>` tag publishes `belbur_rules.wasm`, `belbur-rules.js` and `SHA256SUMS`. The app
pins the version it uses.

## Keeping it in step with PHP

`tests/php_parity.rs` checks `consumption::too_high` against PHP's own answers
(`tests/fixtures/consumption-php-answers.jsonl.gz`, written by belbur-aqua's
`tools/belbur-rules/export-consumption.php`). The cases cover every boundary, odd usual uses, many months
and awkward floats, with the same decision and the same sentence. The bill rules are checked against bills
made by the real PHP code through `bill-checker`'s tests.
