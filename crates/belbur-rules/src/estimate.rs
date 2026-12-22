//! The arithmetic of an estimated reading, as `EstimationService::preview()` and `ZoneAdjustment` work it out:
//! how many months each past bill counts for, the monthly average, the zone's adjustment, and the reading the
//! estimate comes to. Which bills go into the average (the premises, runs of estimates, the bill that settled
//! them) is the caller's: estimate-checker chooses them from the app's export.
//!
//! Exact where the app is exact (bcmath): water totals, the average and the estimated reading. The span in months
//! and the zone ratios are floats in PHP too, and are worked out the same way, in the same order.

use crate::{fixed, php};

/// `EstimationService::DAYS_PER_MONTH`.
pub const DAYS_PER_MONTH: f64 = 30.4375;

/// `EstimationService::MIN_DAYS`: a bill read over fewer days than this a month counts by its days, and fewer days
/// than this in all is too little to estimate from.
pub const MIN_DAYS: f64 = 20.0;

/// `EstimationService::MAX_DAYS`: a bill read over more days than this a month counts by its days.
pub const MAX_DAYS: f64 = 45.0;

/// The months one past bill counts for in the average.
///
/// `days`: days between its reading and the billing reading before it at the premises (`None` for the first one,
/// which counts as the months it charged). `off`: days the water was off in that span. `charged`: the bill's
/// `months_covered`, at least 1.
pub fn months_counted(days: Option<f64>, off: i64, charged: i64) -> f64 {
    let charged = charged.max(1);
    match days {
        None => charged as f64,
        // A bill after a reconnection counts the days supplied.
        Some(days) if off > 0 => (days - off as f64).max(0.0) / DAYS_PER_MONTH,
        // Read over a normal span: the months it charged.
        Some(days) if days >= MIN_DAYS * charged as f64 && days <= MAX_DAYS * charged as f64 => charged as f64,
        Some(days) => days / DAYS_PER_MONTH,
    }
}

/// Too few days of readings to estimate from (`$span * DAYS_PER_MONTH < MIN_DAYS`).
pub fn too_few_days(span: f64) -> bool {
    span * DAYS_PER_MONTH < MIN_DAYS
}

/// The average a month, in hundredths of a m³: `Decimal::normalize(bcdiv($total, number_format($span, 8), 8), 2)`.
/// `total` is in ten-thousandths of a m³. `None` when the span is zero after rounding to 8 places.
pub fn monthly_average(total: i128, span: f64) -> Option<i128> {
    // number_format() rounds as round() does, then writes 8 decimals.
    let span = (php::round(span, 8) * 1e8).round() as i128;
    if span <= 0 {
        return None;
    }
    // bcdiv to 8 places truncates; the rounding to 2 then looks only at the third decimal.
    let quotient = total * 10i128.pow(12) / span;
    Some(fixed::round(quotient, 8, 2))
}

/// `ZoneAdjustment`'s factor in hundredths (113 for +13%), from each meter's use this month over its usual use:
/// the median, capped at ±`max_change` percent, to whole percent. `None` with fewer than `min_meters` meters, or
/// when it comes to no change.
pub fn zone_factor(ratios: &[f64], min_meters: usize, max_change: i64) -> Option<i64> {
    if ratios.len() < min_meters.max(1) {
        return None;
    }
    let mut sorted = ratios.to_vec();
    sorted.sort_by(f64::total_cmp);
    let middle = sorted.len() / 2;
    let median = if sorted.len() % 2 == 1 {
        sorted[middle]
    } else {
        (sorted[middle - 1] + sorted[middle]) / 2.0
    };
    let cap = max_change.max(0) as f64 / 100.0;
    let factor = php::round((1.0 + cap).min((1.0 - cap).max(median)), 2);
    let hundredths = (factor * 100.0).round() as i64;
    (hundredths != 100).then_some(hundredths)
}

/// The average with the zone's factor: `Decimal::normalize(bcmul($average, number_format($factor, 2), 8), 2)`.
pub fn adjusted(average: i128, factor: i64) -> i128 {
    fixed::round(average * factor as i128, 4, 2)
}

/// The estimated reading, in ten-thousandths: the last reading plus the average for each month the bill covers.
pub fn reading(previous: i128, average: i128, covered: i64) -> i128 {
    previous + average * covered as i128 * 100
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_a_normal_bill_as_the_months_it_charged_and_an_odd_one_by_its_days() {
        assert_eq!(months_counted(Some(30.0), 0, 1), 1.0);
        assert_eq!(months_counted(Some(61.0), 0, 2), 2.0);
        assert_eq!(months_counted(None, 0, 3), 3.0);
        // (An 8-day final bill counted as a month cut the average by a quarter.)
        assert_eq!(months_counted(Some(8.0), 0, 1), 8.0 / DAYS_PER_MONTH);
        assert_eq!(months_counted(Some(49.0), 0, 1), 49.0 / DAYS_PER_MONTH);
        // (After a reconnection, only the days supplied.)
        assert_eq!(months_counted(Some(30.0), 15, 1), 15.0 / DAYS_PER_MONTH);
        assert_eq!(months_counted(Some(30.0), 40, 1), 0.0);
    }

    #[test]
    fn averages_as_bcmath_does() {
        // 29.1700 m³ over 3 months: 9.72333… → 9.72.
        assert_eq!(monthly_average(291_700, 3.0), Some(972));
        // 9.725 → 9.73 (half up), as meters are read.
        assert_eq!(monthly_average(97_250, 1.0), Some(973));
        // Over 2/3 of a month: 6 / 0.66666667 = 8.99999995… → 9.00.
        assert_eq!(monthly_average(60_000, 2.0 / 3.0), Some(900));
        assert_eq!(monthly_average(60_000, 0.0), None);
    }

    #[test]
    fn takes_the_median_capped_and_to_whole_percent() {
        let ratios = [1.10, 1.20, 1.125, 0.5, 3.0];
        assert_eq!(zone_factor(&ratios, 5, 30), Some(113));
        assert_eq!(zone_factor(&ratios, 6, 30), None);
        assert_eq!(zone_factor(&[2.0, 2.5], 1, 30), Some(130));
        assert_eq!(zone_factor(&[1.001, 0.999], 1, 30), None);
        // Even count: the mean of the middle two.
        assert_eq!(zone_factor(&[0.8, 0.9, 1.0, 1.1], 1, 30), Some(95));
    }

    #[test]
    fn adjusts_and_adds_up_exactly() {
        assert_eq!(adjusted(972, 113), 1098); // 10.9836 → 10.98
        assert_eq!(adjusted(1000, 95), 950);
        assert_eq!(reading(1_200_000, 972, 2), 1_394_400);
    }
}
