//! Belbur Aqua's rules in one place, for every program that needs them: the server-side tools (as a Rust
//! library) and the meter agent's phone (as WebAssembly), so a rule can never say one thing on the phone and
//! another in the checker.
//!
//! PHP remains the reference. Each rule names the PHP code it mirrors, and `tests/php_parity.rs` checks the
//! answers against PHP's own for thousands of cases.
//!
//! - [`fixed`] holds exact decimals as whole units (readings in ten-thousandths, money in cents).
//! - [`bill`] holds `BillingService::calculateForTariff()`.
//! - [`estimate`] holds the arithmetic of an estimated reading (`EstimationService`, `ZoneAdjustment`).
//! - [`consumption`] holds `ConsumptionCheck` (the high-use question) and the phone's checks on a typed reading.
//! - [`swap`] finds two neighbouring digits swapped (1425 for 1245): the phone's suggestion and the nightly scan's.
//! - [`quote`] works out a bill for so much water on a tariff, line by line (the office's bill calculator).
//! - [`simulate`] tries a proposed tariff on past bills (the Tariffs page's "Try a change").
//! - [`php`] holds the PHP number behaviours the messages depend on.

pub mod bill;
pub mod consumption;
pub mod estimate;
pub mod fixed;
pub mod php;
pub mod quote;
pub mod simulate;
pub mod swap;

#[cfg(target_arch = "wasm32")]
mod wasm;
