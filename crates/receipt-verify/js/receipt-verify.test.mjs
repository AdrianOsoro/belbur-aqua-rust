// The built module through the loader, as the app's verify page uses it:
//   cargo build -p receipt-verify --release --target wasm32-unknown-unknown && node --test crates/receipt-verify/js/receipt-verify.test.mjs
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { loadReceiptVerify } from './receipt-verify.js';

const here = (path) => new URL(path, import.meta.url);
const fixture = JSON.parse(readFileSync(here('../tests/fixtures/php-signed.json')));
const checker = await loadReceiptVerify(readFileSync(here('../../../target/wasm32-unknown-unknown/release/receipt_verify.wasm')));
const keys = [fixture.public_key];

test('a receipt signed by the app (PHP, libsodium) is genuine, with its facts', () => {
    const outcome = checker.verify(fixture.receipts[1].link, keys);
    assert.equal(outcome.status, 'genuine');
    assert.equal(outcome.message, 'Genuine receipt: KES 1,500.00 paid 3 Dec 2026 (cash), receipt R-00001 for customer 10234.');
    assert.deepEqual([outcome.facts.receipt, outcome.facts.amount, outcome.facts.paid_on, outcome.facts.customer], ['R-00001', '1500.00', '2026-12-03', '10234']);
});

test('a changed amount is not genuine', () => {
    const outcome = checker.verify(fixture.receipts[1].link.replace('~1500.00~', '~7500.00~'), keys);
    assert.equal(outcome.status, 'altered');
    assert.equal(outcome.genuine, false);
});

test('a key that is not a key is an error, not a verdict', () => {
    assert.match(checker.verify(fixture.receipts[0].link, ['nope!']).error, /not base64url/);
});

test('memory stays put over many checks', () => {
    for (let i = 0; i < 2000; i++) checker.verify(fixture.receipts[i % 4].link, keys);
    const pages = checker._memoryPages();
    for (let i = 0; i < 2000; i++) checker.verify(fixture.receipts[i % 4].link, keys);
    assert.equal(checker._memoryPages(), pages);
});
