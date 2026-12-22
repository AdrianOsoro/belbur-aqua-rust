//! Replays every customer's payments and how they were spread over the charges (`PaymentService`), and lists:
//!
//! - **history**: an allocation whose logged increases and decreases do not come to what it holds, or a decrease
//!   that does not start from the amount the log had reached (money moved outside the app's own steps);
//! - **over_allocated**: a payment or a charge that, at some moment, had more allocated than it holds;
//! - **reversed_payment**, **older_payment**, **charge_ahead**, **amount**, **not_fifo_charge**: an oldest-first
//!   step (`applyCustomerCredit()`) that took money from a reversed payment, used a payment while an older one still
//!   had money, paid a charge while one ahead of it in the order (`eligibleCharges()`) was still open, moved another
//!   amount than the smaller of the two, or paid a charge oldest-first never pays. Steps an administrator aimed at a
//!   charge are that person's choice and are not judged, but count in what was paid.
//!
//! The database keeps whole seconds, so events in the same second cannot be put in order across its tables.
//! Increases are ordered by their log id (ids only grow); each allocation's own history is ordered by its amounts
//! (a decrease records what it started from). An oldest-first step is reported only if it breaks the rule both
//! with and without the other events of its second before it: not knowing the order can hide a finding, never make
//! one up.
//!
//! A customer with a reversed reading is left out (the reversal deletes its bill's allocations with their
//! history), and so is one with any payment or charge from before `check_since`.

use std::collections::{BTreeMap, HashMap, HashSet};

use belbur_rules::{fixed, php};
use serde::{Deserialize, Serialize};

pub const FORMAT: u32 = 1;

#[derive(Debug)]
pub struct Invalid(pub String);

/// `php artisan billing:export-allocations`, format 1 (see `App\Queries\AllocationCheckExport`).
#[derive(Deserialize)]
pub struct Export {
    pub format: u32,
    #[serde(default)]
    pub check_since: Option<String>,
    pub payments: Vec<Payment>,
    pub charges: Vec<Charge>,
    pub allocations: Vec<Allocation>,
    pub increases: Vec<Increase>,
    pub decreases: Vec<Decrease>,
    #[serde(default)]
    pub reversed_readings: Vec<ReversedReading>,
}

#[derive(Deserialize)]
pub struct Payment {
    pub id: i64,
    pub customer_id: i64,
    pub amount: String,
    pub paid_at: String,
    pub created_at: String,
    pub reversed_at: Option<String>,
}

#[derive(Deserialize)]
pub struct Charge {
    /// "bill_id", "reconnection_request_id", "account_adjustment_id" or "service_fee_id".
    #[serde(rename = "type")]
    pub kind: String,
    pub id: i64,
    pub customer_id: i64,
    pub date: String,
    pub amount: String,
    pub due_date: Option<String>,
    pub brought_forward: bool,
    pub void: bool,
    /// When it became void (its last change: no step of the app voids a bill).
    #[serde(default)]
    pub voided_at: Option<String>,
    /// Oldest-first may pay it (not a new-service fee).
    pub fifo: bool,
    pub created_at: String,
    /// What it was before each change, oldest first.
    #[serde(default)]
    pub changes: Vec<ChargeChange>,
    pub undone_at: Option<String>,
    pub cancelled_at: Option<String>,
    #[serde(default)]
    pub approvals: Vec<Approval>,
}

#[derive(Deserialize)]
pub struct ChargeChange {
    pub at: String,
    pub amount: String,
    pub due_date: Option<String>,
}

#[derive(Deserialize)]
pub struct Approval {
    pub at: String,
    pub unpaid_fee: bool,
}

#[derive(Deserialize)]
pub struct Allocation {
    pub id: i64,
    pub payment_id: i64,
    #[serde(rename = "type")]
    pub kind: String,
    pub target_id: i64,
    pub amount: String,
}

#[derive(Deserialize)]
pub struct Increase {
    pub id: i64,
    pub allocation_id: i64,
    pub amount: String,
    /// "FIFO" (oldest-first) or "ADMIN_TARGET" (an administrator chose the charge).
    pub mode: String,
    pub at: String,
}

#[derive(Deserialize)]
pub struct Decrease {
    pub id: i64,
    pub allocation_id: i64,
    pub previous: String,
    pub new: String,
    pub at: String,
}

#[derive(Deserialize)]
pub struct ReversedReading {
    pub customer_id: i64,
    pub at: String,
}

#[derive(Serialize, Debug)]
pub struct Report {
    pub format: u32,
    pub customers_checked: usize,
    pub steps_checked: usize,
    pub skipped: Vec<Skipped>,
    pub findings: Vec<Finding>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Skipped {
    pub reason: &'static str,
    pub count: usize,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Finding {
    pub customer_id: i64,
    pub kind: &'static str,
    /// When it happened (the step, or the second the total went over).
    pub at: String,
    pub payment_id: Option<i64>,
    pub allocation_id: Option<i64>,
    pub charge: Option<ChargeRef>,
    /// For office staff, with the amounts.
    pub detail: String,
}

#[derive(Serialize, Debug, PartialEq, Clone)]
pub struct ChargeRef {
    #[serde(rename = "type")]
    pub kind: String,
    pub id: i64,
}

const REVERSED_READING: &str = "A reading was reversed: its bill and the payments on it were taken away with their history.";
const BEFORE_RULES: &str = "Some of the money is from before the current oldest-first rules.";

pub fn check(export: &Export) -> Result<Report, Invalid> {
    if export.format != FORMAT {
        return Err(Invalid(format!("this checker reads export format {FORMAT}, not {}", export.format)));
    }
    let book = Book::new(export)?;
    let mut customers: Vec<i64> = export
        .payments
        .iter()
        .map(|p| p.customer_id)
        .chain(export.charges.iter().map(|c| c.customer_id))
        .collect();
    customers.sort_unstable();
    customers.dedup();
    let reversed: HashSet<i64> = export.reversed_readings.iter().map(|r| r.customer_id).collect();

    let mut report = Report {
        format: FORMAT,
        customers_checked: 0,
        steps_checked: 0,
        skipped: Vec::new(),
        findings: Vec::new(),
    };
    let mut skipped: BTreeMap<&'static str, usize> = BTreeMap::new();
    for customer in customers {
        if reversed.contains(&customer) {
            *skipped.entry(REVERSED_READING).or_default() += 1;
            continue;
        }
        let money = book.customer(customer);
        if money.payments.is_empty() {
            continue; // Charges and nothing paid: nothing to replay.
        }
        if let Some(since) = &export.check_since
            && (money.payments.iter().any(|p| p.created_at < *since) || money.charges.iter().any(|c| c.created_at < *since))
        {
            *skipped.entry(BEFORE_RULES).or_default() += 1;
            continue;
        }
        report.customers_checked += 1;
        let replay = money.replay(&book, &mut report.findings);
        if let Some(replay) = replay {
            report.steps_checked += replay.check_steps(&book, &money, &mut report.findings);
            replay.check_totals(&book, &money, &mut report.findings);
        }
    }
    report.skipped = skipped.into_iter().map(|(reason, count)| Skipped { reason, count }).collect();
    Ok(report)
}

/// The export, indexed, with the money as cents.
struct Book<'a> {
    payments: Vec<&'a Payment>,
    charges: HashMap<(&'a str, i64), &'a Charge>,
    allocations: Vec<&'a Allocation>,
    increases: HashMap<i64, Vec<&'a Increase>>,
    decreases: HashMap<i64, Vec<&'a Decrease>>,
    cents: HashMap<*const String, i128>,
}

impl<'a> Book<'a> {
    fn new(export: &'a Export) -> Result<Self, Invalid> {
        let mut cents = HashMap::new();
        let mut money = |text: &'a String, what: &str| -> Result<(), Invalid> {
            let value = fixed::parse(text, fixed::MONEY).ok_or_else(|| Invalid(format!("{what} {text:?} is not an amount")))?;
            cents.insert(text as *const String, value);
            Ok(())
        };
        for p in &export.payments {
            money(&p.amount, "payment amount")?;
        }
        for c in &export.charges {
            money(&c.amount, "charge amount")?;
            for change in &c.changes {
                money(&change.amount, "charge amount")?;
            }
        }
        for a in &export.allocations {
            money(&a.amount, "allocation amount")?;
        }
        for i in &export.increases {
            money(&i.amount, "increase")?;
        }
        for d in &export.decreases {
            money(&d.previous, "decrease")?;
            money(&d.new, "decrease")?;
        }
        let mut increases: HashMap<i64, Vec<&Increase>> = HashMap::new();
        for i in &export.increases {
            increases.entry(i.allocation_id).or_default().push(i);
        }
        for list in increases.values_mut() {
            list.sort_by_key(|i| i.id);
        }
        let mut decreases: HashMap<i64, Vec<&Decrease>> = HashMap::new();
        for d in &export.decreases {
            decreases.entry(d.allocation_id).or_default().push(d);
        }
        for list in decreases.values_mut() {
            list.sort_by_key(|d| d.id);
        }
        Ok(Book {
            payments: export.payments.iter().collect(),
            charges: export.charges.iter().map(|c| ((c.kind.as_str(), c.id), c)).collect(),
            allocations: export.allocations.iter().collect(),
            increases,
            decreases,
            cents,
        })
    }

    fn cents(&self, text: &String) -> i128 {
        self.cents[&(text as *const String)]
    }

    /// One customer's payments and charges, and every allocation that touches either.
    fn customer(&self, customer: i64) -> Money<'a> {
        let payments: Vec<&Payment> = self.payments.iter().copied().filter(|p| p.customer_id == customer).collect();
        let charges: Vec<&Charge> = self.charges.values().copied().filter(|c| c.customer_id == customer).collect();
        let paid: HashSet<i64> = payments.iter().map(|p| p.id).collect();
        let owed: HashSet<(&str, i64)> = charges.iter().map(|c| (c.kind.as_str(), c.id)).collect();
        let allocations = self
            .allocations
            .iter()
            .copied()
            .filter(|a| paid.contains(&a.payment_id) || owed.contains(&(a.kind.as_str(), a.target_id)))
            .collect();
        Money {
            customer,
            payments,
            charges,
            allocations,
        }
    }
}

struct Money<'a> {
    customer: i64,
    payments: Vec<&'a Payment>,
    charges: Vec<&'a Charge>,
    allocations: Vec<&'a Allocation>,
}

/// One allocation's history in the order it happened.
enum Step<'a> {
    Up(&'a Increase),
    Down(&'a Decrease),
}

impl Step<'_> {
    fn at(&self) -> &str {
        match self {
            Step::Up(i) => &i.at,
            Step::Down(d) => &d.at,
        }
    }
}

struct Replay<'a> {
    /// Each allocation's history, in order.
    history: HashMap<i64, Vec<Step<'a>>>,
}

impl<'a> Money<'a> {
    /// Puts each allocation's history in order and checks it adds up. `None` when one does not: the order checks
    /// would then be made on amounts that are not what happened.
    fn replay(&self, book: &Book<'a>, findings: &mut Vec<Finding>) -> Option<Replay<'a>> {
        let mut history = HashMap::new();
        let mut complete = true;
        for a in &self.allocations {
            let ups: &[&Increase] = book.increases.get(&a.id).map_or(&[], Vec::as_slice);
            let downs: &[&Decrease] = book.decreases.get(&a.id).map_or(&[], Vec::as_slice);
            let mut steps = Vec::new();
            let mut running = 0i128;
            let mut next = 0;
            let mut problem = None;
            for d in downs {
                while next < ups.len() && ups[next].at < d.at {
                    running += book.cents(&ups[next].amount);
                    steps.push(Step::Up(ups[next]));
                    next += 1;
                }
                // Same second: as many of its increases as bring it to where the decrease started.
                while running != book.cents(&d.previous) && next < ups.len() && ups[next].at == d.at {
                    running += book.cents(&ups[next].amount);
                    steps.push(Step::Up(ups[next]));
                    next += 1;
                }
                if running != book.cents(&d.previous) {
                    problem = Some((
                        d.at.clone(),
                        format!(
                            "A change on {} took it from KES {} to KES {}, but the payments logged on it by then came to KES {}.",
                            short_time(&d.at),
                            kes(book.cents(&d.previous)),
                            kes(book.cents(&d.new)),
                            kes(running)
                        ),
                    ));
                    break;
                }
                running = book.cents(&d.new);
                steps.push(Step::Down(d));
            }
            if problem.is_none() {
                for up in &ups[next..] {
                    running += book.cents(&up.amount);
                    steps.push(Step::Up(up));
                }
                if running != book.cents(&a.amount) {
                    problem = Some((
                        steps.last().map_or_else(String::new, |s| s.at().to_owned()),
                        format!(
                            "Its logged changes come to KES {}, but it holds KES {}.",
                            kes(running),
                            kes(book.cents(&a.amount))
                        ),
                    ));
                }
            }
            if let Some((at, detail)) = problem {
                complete = false;
                findings.push(Finding {
                    customer_id: self.customer,
                    kind: "history",
                    at,
                    payment_id: Some(a.payment_id),
                    allocation_id: Some(a.id),
                    charge: Some(ChargeRef {
                        kind: a.kind.clone(),
                        id: a.target_id,
                    }),
                    detail: format!("Check the payment's allocation to {}: {detail}", name(&a.kind, a.target_id)),
                });
            }
            history.insert(a.id, steps);
        }
        complete.then_some(Replay { history })
    }
}

/// What the app could see at an oldest-first step: before it, with (`with`) or without the other events of its
/// second.
struct Moment<'r> {
    at: &'r str,
    /// The step's own increase: every increase with a lower id came before it.
    step: i64,
    with: bool,
}

impl Moment<'_> {
    /// `time` had happened by this moment.
    fn after(&self, time: &str) -> bool {
        time < self.at || (self.with && time == self.at)
    }
}

impl<'a> Replay<'a> {
    /// What an allocation held at the moment: its history up to it.
    fn held(&self, book: &Book<'a>, allocation: i64, moment: &Moment) -> i128 {
        let mut amount = 0;
        for step in self.history.get(&allocation).into_iter().flatten() {
            match step {
                Step::Up(i) if i.id < moment.step => amount += book.cents(&i.amount),
                // An increase not yet made: what follows it in this allocation's history had not happened either.
                Step::Up(_) => break,
                Step::Down(d) if moment.after(&d.at) => amount = book.cents(&d.new),
                Step::Down(_) => break,
            }
        }
        amount
    }

    /// Checks every oldest-first step; returns how many were checked.
    fn check_steps(&self, book: &Book<'a>, money: &Money<'a>, findings: &mut Vec<Finding>) -> usize {
        let payment_of: HashMap<i64, &Payment> = money.payments.iter().map(|p| (p.id, *p)).collect();
        let allocation_of: HashMap<i64, &Allocation> = money.allocations.iter().map(|a| (a.id, *a)).collect();
        let mut steps: Vec<&Increase> = money
            .allocations
            .iter()
            .filter(|a| payment_of.contains_key(&a.payment_id))
            .flat_map(|a| book.increases.get(&a.id).into_iter().flatten().copied())
            .filter(|i| i.mode == "FIFO")
            .collect();
        steps.sort_by_key(|i| i.id);
        for step in &steps {
            let allocation = allocation_of[&step.allocation_id];
            let payment = payment_of[&allocation.payment_id];
            let target = book.charges.get(&(allocation.kind.as_str(), allocation.target_id)).copied();
            let judged: Vec<Option<(&'static str, String)>> = [true, false]
                .iter()
                .map(|&with| {
                    let moment = Moment {
                        at: &step.at,
                        step: step.id,
                        with,
                    };
                    self.judge(book, money, &moment, step, payment, allocation, target)
                })
                .collect();
            // Reported only if it breaks the rule however its second is ordered (the wording from the first).
            if let (Some((kind, detail)), Some((other, _))) = (&judged[0], &judged[1])
                && kind == other
            {
                findings.push(Finding {
                    customer_id: money.customer,
                    kind,
                    at: step.at.clone(),
                    payment_id: Some(payment.id),
                    allocation_id: Some(allocation.id),
                    charge: Some(ChargeRef {
                        kind: allocation.kind.clone(),
                        id: allocation.target_id,
                    }),
                    detail: detail.clone(),
                });
            }
        }
        steps.len()
    }

    #[allow(clippy::too_many_arguments)]
    fn judge(
        &self,
        book: &Book<'a>,
        money: &Money<'a>,
        moment: &Moment,
        step: &Increase,
        payment: &Payment,
        allocation: &Allocation,
        target: Option<&Charge>,
    ) -> Option<(&'static str, String)> {
        let amount = book.cents(&step.amount);
        let paid = name(&allocation.kind, allocation.target_id);
        let Some(target) = target.filter(|c| c.fifo && !void(c, moment)) else {
            return Some((
                "not_fifo_charge",
                format!("Check KES {} put on {paid} oldest first: oldest-first never pays it.", kes(amount)),
            ));
        };
        if payment.reversed_at.as_deref().is_some_and(|t| moment.after(t)) {
            return Some((
                "reversed_payment",
                format!("Check KES {} put on {paid} from a payment already reversed.", kes(amount)),
            ));
        }
        let by_allocation = |filter: &dyn Fn(&Allocation) -> bool| -> i128 {
            money
                .allocations
                .iter()
                .filter(|a| filter(a))
                .map(|a| self.held(book, a.id, moment))
                .sum()
        };
        let today = nairobi_date(moment.at);
        let state = |c: &Charge| {
            let (amount, due) = charge_at(book, c, moment);
            let allocated = by_allocation(&|a| a.kind == c.kind && a.target_id == c.id);
            (amount, due, allocated)
        };

        // The charge ahead of this one in the order, still open.
        let (target_amount, target_due, target_allocated) = state(target);
        let key = order_key(target, target_due.as_deref(), &today, moment);
        let ahead = money
            .charges
            .iter()
            .filter(|c| !std::ptr::eq(**c, target) && c.fifo && !void(c, moment) && moment.after(&c.created_at))
            .filter(|c| !(c.kind == "account_adjustment_id" && c.undone_at.as_deref().is_some_and(|t| moment.after(t))))
            .filter_map(|c| {
                let (amount, due, allocated) = state(c);
                (amount > allocated && order_key(c, due.as_deref(), &today, moment) < key).then_some((c, amount - allocated))
            })
            .min_by(|a, b| {
                let ka = order_key(a.0, charge_at(book, a.0, moment).1.as_deref(), &today, moment);
                let kb = order_key(b.0, charge_at(book, b.0, moment).1.as_deref(), &today, moment);
                ka.cmp(&kb)
            });
        if let Some((charge, open)) = ahead {
            return Some((
                "charge_ahead",
                format!(
                    "Check KES {} put on {paid} oldest first while {} still had KES {} open: it comes first in the order.",
                    kes(amount),
                    name(&charge.kind, charge.id),
                    kes(open)
                ),
            ));
        }

        // An older payment with money left.
        let left = |p: &Payment| book.cents(&p.amount) - by_allocation(&|a| a.payment_id == p.id);
        let older = money
            .payments
            .iter()
            .filter(|q| q.id != payment.id && moment.after(&q.created_at))
            .filter(|q| !q.reversed_at.as_deref().is_some_and(|t| moment.after(t)))
            .filter(|q| (&q.paid_at, q.id) < (&payment.paid_at, payment.id))
            .find(|q| left(q) > 0);
        if let Some(q) = older {
            return Some((
                "older_payment",
                format!(
                    "Check KES {} put on {paid} from a payment of {}, while the older payment of {} still had KES {} unused.",
                    kes(amount),
                    short_time(&payment.paid_at),
                    short_time(&q.paid_at),
                    kes(left(q))
                ),
            ));
        }

        let expected = left(payment).min(target_amount - target_allocated);
        if amount != expected {
            return Some((
                "amount",
                format!(
                    "Check KES {} put on {paid} oldest first: the payment had KES {} left and the charge needed KES {}.",
                    kes(amount),
                    kes(left(payment)),
                    kes(target_amount - target_allocated)
                ),
            ));
        }
        None
    }

    /// No payment or charge ever held more than it should, at the end of each second.
    fn check_totals(&self, book: &Book<'a>, money: &Money<'a>, findings: &mut Vec<Finding>) {
        let mut seconds: Vec<&str> = self.history.values().flatten().map(Step::at).collect();
        seconds.sort_unstable();
        seconds.dedup();
        let mut reported: HashSet<(&str, i64)> = HashSet::new();
        for second in seconds {
            let moment = Moment {
                at: second,
                step: i64::MAX,
                with: true,
            };
            // At the end of the second: everything in each allocation's history up to and including it.
            let held = |a: &Allocation| -> i128 {
                let mut amount = 0;
                for step in self.history.get(&a.id).into_iter().flatten() {
                    match step {
                        Step::Up(i) if i.at.as_str() <= second => amount += book.cents(&i.amount),
                        Step::Down(d) if d.at.as_str() <= second => amount = book.cents(&d.new),
                        _ => break,
                    }
                }
                amount
            };
            for p in &money.payments {
                let total: i128 = money.allocations.iter().filter(|a| a.payment_id == p.id).map(|a| held(a)).sum();
                if total > book.cents(&p.amount) && reported.insert(("payment", p.id)) {
                    findings.push(Finding {
                        customer_id: money.customer,
                        kind: "over_allocated",
                        at: second.to_owned(),
                        payment_id: Some(p.id),
                        allocation_id: None,
                        charge: None,
                        detail: format!(
                            "Check the payment of KES {}: KES {} of it was spread over charges.",
                            kes(book.cents(&p.amount)),
                            kes(total)
                        ),
                    });
                }
            }
            for c in &money.charges {
                let (amount, _) = charge_at(book, c, &moment);
                let total: i128 = money
                    .allocations
                    .iter()
                    .filter(|a| a.kind == c.kind && a.target_id == c.id)
                    .map(|a| held(a))
                    .sum();
                if total > amount && reported.insert((c.kind.as_str(), c.id)) {
                    findings.push(Finding {
                        customer_id: money.customer,
                        kind: "over_allocated",
                        at: second.to_owned(),
                        payment_id: None,
                        allocation_id: None,
                        charge: Some(ChargeRef {
                            kind: c.kind.clone(),
                            id: c.id,
                        }),
                        detail: format!(
                            "Check {}: KES {} was paid on it, more than its KES {}.",
                            name(&c.kind, c.id),
                            kes(total),
                            kes(amount)
                        ),
                    });
                }
            }
        }
    }
}

/// Void by the moment (a void bill whose time is not known counts as void all along).
fn void(charge: &Charge, moment: &Moment) -> bool {
    charge.void && charge.voided_at.as_deref().is_none_or(|t| moment.after(t))
}

/// A charge's amount and due date at the moment: what it was before the first change not yet made.
fn charge_at(book: &Book, charge: &Charge, moment: &Moment) -> (i128, Option<String>) {
    match charge.changes.iter().find(|c| !moment.after(&c.at)) {
        Some(change) => (
            book.cents(&change.amount),
            change.due_date.clone().or_else(|| charge.due_date.clone()),
        ),
        None => (book.cents(&charge.amount), charge.due_date.clone()),
    }
}

/// `eligibleCharges()`' order: not yet due last (an excused reconnection fee after that), balances brought forward
/// first, then by date, the kind's column name and id.
fn order_key<'c>(charge: &'c Charge, due: Option<&str>, today: &str, moment: &Moment) -> (u8, bool, &'c str, &'c str, i64) {
    let not_yet_due = match charge.kind.as_str() {
        "bill_id" => u8::from(due.is_some_and(|d| d > today)),
        "reconnection_request_id" => {
            let cancelled = charge.cancelled_at.as_deref().is_some_and(|t| moment.after(t));
            let excused = charge
                .approvals
                .iter()
                .rev()
                .find(|a| moment.after(&a.at))
                .is_some_and(|a| a.unpaid_fee);
            if excused && !cancelled { 2 } else { 0 }
        }
        _ => 0,
    };
    (not_yet_due, !charge.brought_forward, &charge.date, &charge.kind, charge.id)
}

fn name(kind: &str, id: i64) -> String {
    match kind {
        "bill_id" => format!("bill #{id}"),
        "reconnection_request_id" => format!("reconnection fee #{id}"),
        "service_fee_id" => format!("new-service fee #{id}"),
        _ => format!("account debit #{id}"),
    }
}

fn kes(cents: i128) -> String {
    php::decimal_format(&fixed::format(cents, fixed::MONEY), 2).unwrap_or_else(|| fixed::format(cents, fixed::MONEY))
}

/// "2026-12-04 05:06" from an instant, for the wording.
fn short_time(at: &str) -> String {
    at.get(..16).map_or_else(|| at.to_owned(), |t| t.replace('T', " "))
}

/// The business day (Africa/Nairobi, UTC+3 all year) of a UTC instant.
fn nairobi_date(at: &str) -> String {
    let date = at.get(..10).unwrap_or(at);
    let hour: u32 = at.get(11..13).and_then(|h| h.parse().ok()).unwrap_or(0);
    if hour < 21 {
        return date.to_owned();
    }
    let (y, m, d) = (
        date.get(0..4).and_then(|v| v.parse::<i64>().ok()).unwrap_or(1970),
        date.get(5..7).and_then(|v| v.parse::<i64>().ok()).unwrap_or(1),
        date.get(8..10).and_then(|v| v.parse::<i64>().ok()).unwrap_or(1),
    );
    let days_in_month = match m {
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    let (y, m, d) = if d < days_in_month {
        (y, m, d + 1)
    } else if m < 12 {
        (y, m + 1, 1)
    } else {
        (y + 1, 1, 1)
    };
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_business_day_turns_at_21_utc() {
        assert_eq!(nairobi_date("2026-11-30T20:59:59.000000Z"), "2026-11-30");
        assert_eq!(nairobi_date("2026-11-30T21:00:00.000000Z"), "2026-12-01");
        assert_eq!(nairobi_date("2026-12-31T22:00:00.000000Z"), "2027-01-01");
        assert_eq!(nairobi_date("2028-02-28T23:00:00.000000Z"), "2028-02-29");
    }

    #[test]
    fn writes_amounts_as_the_app_does() {
        assert_eq!(kes(123_450), "1,234.50");
        assert_eq!(name("reconnection_request_id", 3), "reconnection fee #3");
    }
}
