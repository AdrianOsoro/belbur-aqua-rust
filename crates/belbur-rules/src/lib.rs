//! Belbur Aqua's rules in one place, for every program that needs them: the server-side tools (as a Rust
//! library) and the meter agent's phone (as WebAssembly), so a rule can never say one thing on the phone and
//! another in the checker.
//!
//! PHP remains the reference. Each rule names the PHP code it mirrors, and `tests/php_parity.rs` checks the
//! answers against PHP's own for thousands of cases.
//!
//! - [`fixed`] holds exact decimals as whole units (readings in ten-thousandths, money in cents).
//! - [`bill`] holds `BillingService::calculateForTariff()`.
//! - [`consumption`] holds `ConsumptionCheck` (the high-use question) and the phone's checks on a typed reading.
//! - [`simulate`] tries a proposed tariff on past bills (the Tariffs page's "Try a change").
//! - [`php`] holds the PHP number behaviours the messages depend on.

pub mod bill;
pub mod consumption;
pub mod fixed;
pub mod php;
pub mod simulate;

#[cfg(target_arch = "wasm32")]
mod wasm;
