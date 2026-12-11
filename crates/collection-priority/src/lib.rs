//! Who to call first among the customers due for disconnection, from how they have paid, with the reasons.
//!
//! Fairness: only payment behaviour counts (no names, places or anything else about the person), every point
//! comes with a sentence saying why, and a good record lowers the score. The office sees the reasons, not just
//! a number, and the list it orders is the same one, so nobody is added or dropped by it.
//!
//! | Reason | Points |
//! |---|---|
//! | No payment for 60 days or more | 10, plus 1 for every 6 days beyond 60 (at most 30) |
//! | No payment at all in the last 12 months | 30 |
//! | Owed more at the end of each of the last three months | 20 |
//! | Paid late (15+ days after due) on 4 or more of the last 6 paid bills | 10 |
//! | Broke a payment plan in the last 6 months | 15 |
//! | Paid on time on 5 or more of the last 6 bills, and paid in the last 45 days | −20 |

use serde::{Deserialize, Serialize};

pub const FORMAT: u32 = 1;
const LATE_AFTER_DAYS: i64 = 15;

#[derive(Debug, Deserialize)]
pub struct Export {
    pub format: u32,
    /// The business day the export was made, "2026-12-02".
    pub today: String,
    pub customers: Vec<Customer>,
}

#[derive(Debug, Deserialize)]
pub struct Customer {
    pub customer_id: u64,
    /// The last 12 months' bills, oldest first.
    pub bills: Vec<Bill>,
    /// The last 12 months' payment days, oldest first.
    pub payments: Vec<String>,
    /// Days payment plans were broken.
    #[serde(default)]
    pub broken_plans: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct Bill {
    pub due_date: String,
    pub amount: String,
    /// The day it was paid in full, null while it is not.
    pub paid_on: Option<String>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Priority {
    pub customer_id: u64,
    pub score: i64,
    pub reasons: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub format: u32,
    pub priorities: Vec<Priority>,
}

#[derive(Debug, PartialEq)]
pub struct Invalid(pub String);

pub fn prioritise(export: &Export) -> Result<Report, Invalid> {
    if export.format != FORMAT {
        return Err(Invalid(format!("this reads export format {FORMAT}, not {}", export.format)));
    }
    let today = day(&export.today).ok_or_else(|| Invalid(format!("today {:?} is not a date", export.today)))?;
    let mut priorities = export.customers.iter().map(|c| score(c, today)).collect::<Result<Vec<_>, _>>()?;
    priorities.sort_by(|a, b| b.score.cmp(&a.score).then(a.customer_id.cmp(&b.customer_id)));
    Ok(Report {
        format: FORMAT,
        priorities,
    })
}

fn score(customer: &Customer, today: i64) -> Result<Priority, Invalid> {
    let invalid = |what: &str| Invalid(format!("customer {}: {what}", customer.customer_id));
    let mut points = 0i64;
    let mut reasons = Vec::new();
    let mut add = |p: i64, reason: String| {
        points += p;
        reasons.push(reason);
    };

    let payments = customer
        .payments
        .iter()
        .map(|d| day(d).ok_or_else(|| invalid("a payment day is not a date")))
        .collect::<Result<Vec<_>, _>>()?;
    let last_payment = payments.iter().copied().max();
    match last_payment {
        None => add(30, "No payment in the last 12 months.".into()),
        Some(last) if today - last >= 60 => {
            let days = today - last;
            add((10 + (days - 60) / 6).min(30), format!("No payment for {days} days."));
        }
        Some(_) => {}
    }

    // Owed at the end of each of the last three months: bills due by then and not yet paid by then.
    let bills = customer
        .bills
        .iter()
        .map(|b| {
            Ok((
                day(&b.due_date).ok_or_else(|| invalid("a due date is not a date"))?,
                cents(&b.amount).ok_or_else(|| invalid("a bill amount is not an amount"))?,
                b.paid_on
                    .as_deref()
                    .map(|d| day(d).ok_or_else(|| invalid("a paid day is not a date")))
                    .transpose()?,
            ))
        })
        .collect::<Result<Vec<_>, Invalid>>()?;
    let owed_at = |when: i64| -> i64 {
        bills
            .iter()
            .filter(|(due, _, paid)| *due <= when && paid.is_none_or(|p| p > when))
            .map(|(_, amount, _)| amount)
            .sum()
    };
    let month_ends = last_month_ends(today, 3);
    let owed: Vec<i64> = month_ends.iter().map(|&end| owed_at(end)).collect();
    if owed.windows(2).all(|w| w[1] > w[0]) && owed.len() == 3 && owed[0] > 0 {
        add(20, "Owed more at the end of each of the last three months.".into());
    }

    let paid: Vec<&(i64, i64, Option<i64>)> = bills.iter().filter(|b| b.2.is_some()).collect();
    let last_paid = &paid[paid.len().saturating_sub(6)..];
    let late = last_paid
        .iter()
        .filter(|(due, _, p)| p.is_some_and(|p| p - due > LATE_AFTER_DAYS))
        .count();
    if last_paid.len() >= 4 && late >= 4 {
        add(10, format!("Paid late on {late} of the last {} paid bills.", last_paid.len()));
    }

    let broken = customer
        .broken_plans
        .iter()
        .filter_map(|d| day(d))
        .filter(|&d| today - d <= 183)
        .max();
    if let Some(when) = broken {
        add(15, format!("Broke a payment plan in {}.", month_name(when)));
    }

    let recent: Vec<&(i64, i64, Option<i64>)> = bills.iter().filter(|(due, _, _)| *due <= today).collect();
    let recent = &recent[recent.len().saturating_sub(6)..];
    let on_time = recent
        .iter()
        .filter(|(due, _, p)| p.is_some_and(|p| p - due <= LATE_AFTER_DAYS))
        .count();
    if recent.len() >= 5 && on_time >= 5 && last_payment.is_some_and(|l| today - l <= 45) {
        add(
            -20,
            format!(
                "Paid on time on {on_time} of the last {} bills: a reminder may be enough.",
                recent.len()
            ),
        );
    }

    Ok(Priority {
        customer_id: customer.customer_id,
        score: points.max(0),
        reasons,
    })
}

/// "2026-12-02" → days since 1970-01-01. Only a real calendar date in exactly that form: "2026-02-31" and
/// "-999-01-15" were accepted before (the second then panicked working out month ends).
fn day(date: &str) -> Option<i64> {
    let b = date.as_bytes();
    let digits = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' || !digits(0..4) || !digits(5..7) || !digits(8..10) {
        return None;
    }
    let y: i64 = date[..4].parse().ok()?;
    let m: i64 = date[5..7].parse().ok()?;
    let d: i64 = date[8..10].parse().ok()?;
    if !(1..=12).contains(&m) || d < 1 || d > days_in_month(y, m) {
        return None;
    }
    Some(from_civil(y, m, d))
}

fn days_in_month(y: i64, m: i64) -> i64 {
    match m {
        4 | 6 | 9 | 11 => 30,
        2 if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) => 29,
        2 => 28,
        _ => 31,
    }
}

/// Days since 1970-01-01 for a date already known to be valid.
fn from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

fn civil(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, doy - (153 * mp + 2) / 5 + 1)
}

/// The last day of each of the `n` months before today's, oldest first.
fn last_month_ends(today: i64, n: usize) -> Vec<i64> {
    let (y, m, _) = civil(today);
    let first_of_this_month = from_civil(y, m, 1);
    let mut ends = Vec::new();
    let mut end = first_of_this_month - 1;
    for _ in 0..n {
        ends.push(end);
        let (y, m, _) = civil(end);
        end = from_civil(y, m, 1) - 1;
    }
    ends.reverse();
    ends
}

fn month_name(day: i64) -> String {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let (y, m, _) = civil(day);
    format!("{} {y}", MONTHS[(m - 1) as usize])
}

/// "1250.50" → 125050.
fn cents(amount: &str) -> Option<i64> {
    let (whole, fraction) = amount.split_once('.').unwrap_or((amount, ""));
    // More than twelve whole digits is no customer's balance, and would overflow below.
    if whole.is_empty() || whole.len() > 12 || fraction.len() > 2 || !whole.bytes().chain(fraction.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(whole.parse::<i64>().ok()? * 100 + format!("{fraction:0<2}").parse::<i64>().ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bill(due: &str, amount: &str, paid: Option<&str>) -> Bill {
        Bill {
            due_date: due.into(),
            amount: amount.into(),
            paid_on: paid.map(Into::into),
        }
    }

    fn run(customers: Vec<Customer>) -> Vec<Priority> {
        prioritise(&Export {
            format: FORMAT,
            today: "2026-12-02".into(),
            customers,
        })
        .unwrap()
        .priorities
    }

    #[test]
    fn a_customer_who_stopped_paying_and_owes_more_each_month_comes_first() {
        let stopped = Customer {
            customer_id: 1,
            bills: vec![
                bill("2026-09-10", "800.00", None),
                bill("2026-10-10", "800.00", None),
                bill("2026-11-10", "800.00", None),
            ],
            payments: vec!["2026-08-20".into()],
            broken_plans: vec!["2026-10-15".into()],
        };
        // Pays, mostly on time; overdue only on the last bill.
        let reliable = Customer {
            customer_id: 2,
            bills: ["2026-06-10", "2026-07-10", "2026-08-10", "2026-09-10", "2026-10-10"]
                .iter()
                .map(|d| bill(d, "800.00", Some(d)))
                .chain([bill("2026-11-10", "800.00", None)])
                .collect(),
            payments: vec!["2026-10-10".into(), "2026-11-25".into()],
            broken_plans: vec![],
        };
        let order = run(vec![reliable, stopped]);
        assert_eq!(order.iter().map(|p| p.customer_id).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(
            order[0].reasons,
            [
                "No payment for 104 days.",
                "Owed more at the end of each of the last three months.",
                "Broke a payment plan in October 2026."
            ]
        );
        assert_eq!(order[0].score, 10 + (104 - 60) / 6 + 20 + 15);
        assert_eq!(
            order[1].reasons,
            ["Paid on time on 5 of the last 6 bills: a reminder may be enough."]
        );
        assert_eq!(order[1].score, 0); // never below zero
    }

    #[test]
    fn no_payment_in_a_year_and_a_habit_of_paying_late() {
        let never = Customer {
            customer_id: 3,
            bills: vec![bill("2026-11-10", "500.00", None)],
            payments: vec![],
            broken_plans: vec![],
        };
        let late = Customer {
            customer_id: 4,
            bills: ["2026-05-10", "2026-06-10", "2026-07-10", "2026-08-10"]
                .iter()
                .map(|d| bill(d, "500.00", Some(&format!("{}-28", &d[..7]))))
                .collect(),
            payments: vec!["2026-11-30".into()],
            broken_plans: vec![],
        };
        let order = run(vec![never, late]);
        assert_eq!(order[0].reasons, ["No payment in the last 12 months."]);
        assert_eq!(order[1].reasons, ["Paid late on 4 of the last 4 paid bills."]);
    }

    #[test]
    fn month_ends_and_dates() {
        assert_eq!(
            last_month_ends(day("2026-12-02").unwrap(), 3),
            [day("2026-09-30").unwrap(), day("2026-10-31").unwrap(), day("2026-11-30").unwrap()]
        );
        assert_eq!(last_month_ends(day("2026-03-15").unwrap(), 1), [day("2026-02-28").unwrap()]);
        assert_eq!(cents("1250.5"), Some(125_050));
        assert_eq!(day("2026-13-01"), None);
        // (Review before launch: both were accepted, and the second panicked instead of exiting 2.)
        assert_eq!(day("2026-02-31"), None);
        assert_eq!(day("-999-01-15"), None);
        assert_eq!(day("2028-02-29"), Some(day("2028-03-01").unwrap() - 1));
        assert_eq!(day("0000-01-15").map(|today| last_month_ends(today, 3).len()), Some(3));
    }
}
