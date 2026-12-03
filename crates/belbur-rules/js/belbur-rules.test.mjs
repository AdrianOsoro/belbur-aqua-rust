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

test('suggests the reading meant when two neighbouring digits look swapped', () => {
    // Last reading 1230, usually 15 m³ a month: 1425 typed, 1245 meant. Only a suggestion: it is still a reading.
    const check = rules.checkReading({ reading: '1425', previous_reading: '1230.0000', usual_use: '15.0000', months: 1 });
    assert.equal(check.likely_swap.reading, '1245');
    assert.match(check.likely_swap.message, /^Did you mean 1245\? 1425 would be 195 m³ since the last reading/);
    assert.ok(check.high_use, 'the high-use question still stands for what was typed');
    // Below the last reading: refused as typed, with the suggestion.
    const lower = rules.checkReading({ reading: '1132', previous_reading: '1300', usual_use: '12', months: 1 });
    assert.ok(lower.error);
    assert.equal(lower.likely_swap.reading, '1312');
    // An ordinary reading: nothing.
    assert.equal(rules.checkReading({ reading: '1245', previous_reading: '1230', usual_use: '15', months: 1 }).likely_swap, undefined);
});

test('tries a step-by-step tariff with a minimum charge on past bills', () => {
    const outcome = rules.simulateTariff({
        band_mode: 'STEPPED',
        minimum_charge: '300',
        standing_fee: '200',
        brackets: [{ min: '0', max: '3.9999', rate: '95' }, { min: '4', max: null, rate: '125' }],
        // 10 m³: 4 × 95 + 6 × 125 + 200 = 1,330; 0.5 m³: 47.50 + 200, topped up to 300.
        bills: [
            { period: '2026-10-01', previous: '0', current: '10', months: 1, charged: '1450.00' },
            { period: '2026-10-01', previous: '0', current: '0.5', months: 1, charged: '247.50' },
        ],
    });
    assert.equal(outcome.proposed, '1630.00');
    assert.deepEqual([outcome.more, outcome.less], [1, 1]);
    // Without band_mode: whole-band, as before.
    assert.equal(rules.simulateTariff({ standing_fee: '0', brackets: [{ min: '0', max: null, rate: '10' }], bills: [{ period: '2026-10-01', previous: '0', current: '1', months: 1, charged: '10.00' }] }).proposed, '10.00');
});

test('tries proposed levies on the water charge only', () => {
    // 10 m³ at a flat 100: water 1,000 + 200 standing + 10% levy (100.00) + 2.5% levy (25.00).
    const outcome = rules.simulateTariff({
        standing_fee: '200',
        brackets: [{ min: '0', max: null, rate: '100' }],
        levies: [{ name: 'Sewerage levy', percent: '10' }, { name: 'Conservation levy', percent: '2.5' }],
        bills: [{ period: '2026-10-01', previous: '0', current: '10', months: 1, charged: '1200.00' }],
    });
    assert.equal(outcome.proposed, '1325.00');
});

test('quotes a bill line by line for the office calculator', () => {
    const quote = rules.quoteBill({
        band_mode: 'STEPPED', standing_fee: '200', early_discount_percent: '2',
        brackets: [{ min: '0', max: '3.9999', rate: '95' }, { min: '4', max: null, rate: '125' }],
        levies: [{ name: 'Sewerage levy', percent: '10' }],
        water: '10',
    });
    // 4 × 95 + 6 × 125 = 1,130; levy 113.00; + 200 = 1,443.00; 2% of 1,130 = 22.60 off if paid in time.
    assert.equal(quote.water_charge, '1130.00');
    assert.equal(quote.water_bands.length, 2);
    assert.equal(quote.levies[0].amount, '113.00');
    assert.equal(quote.total, '1443.00');
    assert.equal(quote.early_discount, '22.60');
    assert.equal(rules.quoteBill({ standing_fee: '0', brackets: [{ min: '0', max: null, rate: '10' }] }).error, 'Type the water used, or the previous and current readings.');
});
