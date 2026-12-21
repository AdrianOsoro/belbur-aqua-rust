//! The billing rules, checked on thousands of random bills rather than a few chosen ones.

use bill_checker::BandMode;
use bill_checker::fixed::{self, MONEY, READING};
use bill_checker::{Bill, Bracket, Export, Tariff, calculate, check};
use proptest::prelude::*;

/// Readings up to 100,000 m³, in ten-thousandths; rates up to 1,000.00 and fees up to 5,000.00, in cents.
fn reading() -> impl Strategy<Value = i128> {
    0i128..1_000_000_000
}

/// Two to four bands with increasing minimums, the last open-ended: e.g. 0–9.9999, 10–19.9999, 20+.
fn bands() -> impl Strategy<Value = Vec<(i128, Option<i128>, i128)>> {
    (
        prop::collection::vec(1i128..500_000, 1..4),
        prop::collection::vec(1i128..100_000, 4),
    )
        .prop_map(|(widths, rates)| {
            let mut bands = Vec::new();
            let mut min = 0;
            for (i, width) in widths.iter().enumerate() {
                bands.push((min, Some(min + width - 1), rates[i]));
                min += width;
            }
            bands.push((min, None, rates[widths.len()]));
            bands
        })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(5_000))]

    #[test]
    fn the_total_is_the_charge_plus_the_fee(bands in bands(), fee in 0i128..500_000, a in reading(), b in reading(), months in 1u32..13) {
        let (previous, current) = (a.min(b), a.max(b));
        let charges = calculate(&bands, fee, previous, current, months).unwrap();
        prop_assert_eq!(charges.total_charges, charges.consumption_charge + charges.standing_fee);
        prop_assert_eq!(charges.standing_fee, fee * i128::from(months));
        prop_assert_eq!(charges.consumption, current - previous);
    }

    #[test]
    fn the_charge_is_within_half_a_cent_of_the_exact_amount(bands in bands(), a in reading(), b in reading(), months in 1u32..13) {
        let (previous, current) = (a.min(b), a.max(b));
        let charges = calculate(&bands, 0, previous, current, months).unwrap();
        // In millionths of a shilling: exact = consumption × rate; the charge is in cents (10⁴ millionths).
        let exact = charges.consumption * charges.rate_per_m3;
        let error = (charges.consumption_charge * 10_000 - exact).abs();
        prop_assert!(error <= 5_000, "off by {error} millionths");
        // Exactly half a cent always rounds up.
        if exact % 10_000 == 5_000 {
            prop_assert_eq!(charges.consumption_charge * 10_000, exact + 5_000);
        }
    }

    #[test]
    fn the_band_comes_from_the_truncated_monthly_average(bands in bands(), consumption in reading(), months in 1u32..13) {
        let charges = calculate(&bands, 0, 0, consumption, months).unwrap();
        let average = consumption / i128::from(months);
        let band = bands.iter().find(|(min, max, _)| *min <= average && max.is_none_or(|m| m >= average)).unwrap();
        prop_assert_eq!(charges.rate_per_m3, band.2);
    }

    #[test]
    fn a_correct_bill_passes_and_any_one_cent_error_is_caught(
        bands in bands(), fee in 0i128..500_000, a in reading(), b in reading(), months in 1u32..13,
        field in 0usize..4, up in any::<bool>(),
    ) {
        let (previous, current) = (a.min(b), a.max(b));
        let charges = calculate(&bands, fee, previous, current, months).unwrap();
        let mut stored = [charges.rate_per_m3, charges.consumption_charge, charges.standing_fee, charges.total_charges];
        let export = |stored: [i128; 4]| export_of(&bands, fee, previous, current, charges.consumption, stored, months);

        prop_assert!(check(&export(stored)).unwrap().findings.is_empty());

        if !up && stored[field] == 0 {
            return Ok(()); // a stored amount is never negative
        }
        stored[field] += if up { 1 } else { -1 };
        let report = check(&export(stored)).unwrap();
        let name = ["rate_per_m3", "consumption_charge", "standing_fee", "total_charges"][field];
        prop_assert!(report.findings.iter().any(|f| f.check == name), "{name} changed by a cent was not caught: {:?}", report.findings);
    }
}

fn export_of(
    bands: &[(i128, Option<i128>, i128)],
    fee: i128,
    previous: i128,
    current: i128,
    consumption: i128,
    stored: [i128; 4],
    months: u32,
) -> Export {
    Export {
        format: 1, // the charges only: months and due dates have their own tests
        period: Some("2026-11".into()),
        tariffs: vec![Tariff {
            band_mode: BandMode::Whole,
            minimum_charge: None,
            levies: Vec::new(),
            id: 1,
            category: "DOMESTIC".into(),
            effective_from: "2026-01-01".into(),
            effective_to: None,
            standing_fee: fixed::format(fee, MONEY),
            due_days: None,
            brackets: bands
                .iter()
                .map(|(min, max, rate)| Bracket {
                    min_consumption: fixed::format(*min, READING),
                    max_consumption: max.map(|m| fixed::format(m, READING)),
                    rate_per_m3: fixed::format(*rate, MONEY),
                })
                .collect(),
        }],
        reversals: vec![],
        bills: vec![Bill {
            meter_installation_id: None,
            minimum_top_up: None,
            water_bands: None,
            levies: None,
            levies_total: None,
            id: 7,
            bill_number: "BILL-202611-7".into(),
            tariff_category: "DOMESTIC".into(),
            billing_period: "2026-11-01".into(),
            tariff_schedule_id: 1,
            previous_reading: fixed::format(previous, READING),
            current_reading: fixed::format(current, READING),
            consumption: fixed::format(consumption, READING),
            rate_per_m3: fixed::format(stored[0], MONEY),
            consumption_charge: fixed::format(stored[1], MONEY),
            standing_fee: fixed::format(stored[2], MONEY),
            total_charges: fixed::format(stored[3], MONEY),
            months_covered: months,
            connection_id: None,
            issued_on: None,
            due_date: None,
            revised: false,
            previous_billing_period: None,
        }],
        reading_cutoff_day: None,
        connections: vec![],
    }
}
