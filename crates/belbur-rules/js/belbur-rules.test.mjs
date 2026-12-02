// The built belbur_rules.wasm through the loader the reading screen uses: `node --test <this file>` after
// `cargo build -p belbur-rules --release --target wasm32-unknown-unknown`.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { loadBelburRules } from './belbur-rules.js';

const wasm = readFileSync(new URL('../../../target/wasm32-unknown-unknown/release/belbur_rules.wasm', import.meta.url));
const rules = await loadBelburRules(wasm);

test('asks about a reading far above usual use, in the server\'s words', () => {
    assert.deepEqual(rules.checkReading({ reading: '80', previous_reading: '20.0000', usual_use: '10.0000', months: 1 }), {
        high_use: 'That is 60.00 m³ since the previous reading (20.00), more than three times the usual 10.00 m³. Check the dial. If the number is right, tick "I have checked the reading" and save again.',
    });
    assert.deepEqual(rules.checkReading({ reading: '50', previous_reading: '20.0000', usual_use: '10.0000', months: 1 }), {});
});

test('refuses what cannot be a reading', () => {
    assert.deepEqual(rules.checkReading({ reading: '19', previous_reading: '20.0000', usual_use: null, months: 1 }), { error: 'That is lower than the previous reading (20). Check the dial.' });
    assert.deepEqual(rules.checkReading({ reading: '1e3', previous_reading: '0', usual_use: null, months: 1 }), { error: 'Type the reading as a number, with at most four decimals.' });
    assert.match(rules.checkReading({ nonsense: true }).error, /^bad request/);
});

test('gives its memory back: thousands of calls do not grow it', () => {
    const call = () => rules.checkReading({ reading: '80', previous_reading: '20.0000', usual_use: '10.0000', months: 1 });
    for (let i = 0; i < 1000; i++) call();
    const before = wasmMemory();
    for (let i = 0; i < 20000; i++) call();
    assert.equal(wasmMemory(), before);
});

function wasmMemory() {
    return rules._memoryPages?.() ?? 0;
}

test('tries a proposed tariff on past bills', () => {
    const outcome = rules.simulateTariff({
        bills: [{ period: '2026-09-01', previous: '0', current: '10', months: 1, charged: '1050.00' }, { period: '2026-10-01', previous: '10', current: '30', months: 1, charged: '3050.00' }],
        brackets: [{ min: '0', max: '13.9999', rate: '100.00' }, { min: '14', max: null, rate: '175.00' }],
        standing_fee: '50.00',
    });
    assert.equal(outcome.difference, '500.00');
    assert.deepEqual([outcome.more, outcome.less, outcome.same], [1, 0, 1]);
    assert.match(rules.simulateTariff({ bills: [], brackets: [{ min: '0', max: null, rate: 'x' }], standing_fee: '0' }).error, /rate "x"/);
});
