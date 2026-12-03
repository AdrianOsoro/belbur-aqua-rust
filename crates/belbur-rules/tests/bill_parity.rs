//! Every bill must come out exactly as PHP makes it, in both band modes, with and without a minimum charge and
//! levies.
//!
//! tests/fixtures/bill-php-answers.jsonl.gz holds BillingService::calculateForTariff()'s answers for thousands of
//! bills (every band edge a ten-thousandth either side, times 1, 2, 3 and 7 months; odd rates; three standing
//! fees; random readings), written by `tools/belbur-rules/export-bills.php` in belbur-aqua.

use belbur_rules::bill::{BandMode, Refused, Tariff, calculate_tariff};
use belbur_rules::fixed::{self, MONEY, READING};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read};

fn number(value: &Value, scale: u32) -> i128 {
    fixed::parse(value.as_str().unwrap(), scale).unwrap()
}

#[test]
fn charges_every_bill_exactly_as_php_does() {
    let file = std::fs::File::open(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/bill-php-answers.jsonl.gz")).unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    let (mut checked, mut stepped, mut topped_up, mut levied) = (0, 0, 0, 0);
    let mut failures = Vec::new();
    for (line_number, line) in BufReader::new(text.as_bytes()).lines().enumerate() {
        let case: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let mut brackets: Vec<(i128, Option<i128>, i128)> = case["brackets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| {
                (
                    number(&b[0], READING),
                    b[1].as_str().map(|m| fixed::parse(m, READING).unwrap()),
                    number(&b[2], MONEY),
                )
            })
            .collect();
        brackets.sort_by_key(|b| b.0);
        let mode = if case["band_mode"] == "STEPPED" {
            BandMode::Stepped
        } else {
            BandMode::Whole
        };
        let levies: Vec<(String, i128)> = case["levies"]
            .as_array()
            .map(|levies| {
                levies
                    .iter()
                    .map(|l| (l[0].as_str().unwrap().to_owned(), number(&l[1], 4)))
                    .collect()
            })
            .unwrap_or_default();
        let tariff = Tariff {
            brackets: &brackets,
            standing_fee: number(&case["standing_fee"], MONEY),
            mode,
            minimum_charge: case["minimum_charge"].as_str().map(|m| fixed::parse(m, MONEY).unwrap()),
            levies: &levies,
        };
        let result = calculate_tariff(
            &tariff,
            number(&case["previous"], READING),
            number(&case["current"], READING),
            case["months"].as_u64().unwrap() as u32,
        );
        let answer = &case["answer"];
        let same = match (&result, answer.get("refused")) {
            (Err(Refused::NoBracket { .. } | Refused::CurrentBelowPrevious | Refused::SteppedNotFromZero), Some(_)) => true,
            (Ok(c), None) => {
                let bands_match = match (&c.water_bands, answer["water_bands"].as_array()) {
                    (None, None) => true,
                    (Some(ours), Some(theirs)) => {
                        ours.len() == theirs.len()
                            && ours.iter().zip(theirs).all(|(o, t)| {
                                o.from == number(&t["from"], READING)
                                    && o.to == t["to"].as_str().map(|v| fixed::parse(v, READING).unwrap())
                                    && o.m3 == number(&t["m3"], READING)
                                    && o.rate == number(&t["rate"], MONEY)
                                    && o.charge == number(&t["charge"], MONEY)
                            })
                    }
                    _ => false,
                };
                let levies_match = match answer["levies"].as_array() {
                    None => c.levies.is_empty(),
                    Some(theirs) => {
                        c.levies.len() == theirs.len()
                            && c.levies.iter().zip(theirs).all(|(o, t)| {
                                o.name == t["name"].as_str().unwrap()
                                    && o.percent == number(&t["percent"], 4)
                                    && o.amount == number(&t["amount"], MONEY)
                            })
                    }
                };
                levied += usize::from(c.levies_total > 0);
                stepped += usize::from(c.water_bands.as_ref().is_some_and(|b| !b.is_empty()));
                topped_up += usize::from(c.minimum_top_up > 0);
                bands_match
                    && levies_match
                    && c.levies_total == number(&answer["levies_total"], MONEY)
                    && c.consumption == number(&answer["consumption"], READING)
                    && c.rate_per_m3 == number(&answer["rate_per_m3"], MONEY)
                    && c.consumption_charge == number(&answer["consumption_charge"], MONEY)
                    && c.standing_fee == number(&answer["standing_fee"], MONEY)
                    && c.minimum_top_up == number(&answer["minimum_top_up"], MONEY)
                    && c.total_charges == number(&answer["total_charges"], MONEY)
            }
            _ => false,
        };
        if !same {
            failures.push(format!("line {}: {case}\n  Rust: {result:?}", line_number + 1));
        }
        checked += 1;
    }
    assert!(checked > 5_000, "only {checked} cases");
    // The fixture must exercise what it is for.
    assert!(
        stepped > 1_000 && topped_up > 500 && levied > 1_000,
        "{stepped} stepped bills, {topped_up} topped up, {levied} with levies"
    );
    assert!(
        failures.is_empty(),
        "{} of {checked} differ from PHP; the first:\n{}",
        failures.len(),
        failures.iter().take(5).cloned().collect::<Vec<_>>().join("\n")
    );
}
