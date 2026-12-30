//! Income tax of a household, from the salaries to the balance.
//!
//! The taxable income is rounded to the euro. After that everything stays exact, and each
//! amount shown is rounded once, from its exact value.

pub mod benefits;
pub mod brackets;
pub mod household;
pub mod parameters;
pub mod rental_income;
pub mod tax;
pub mod withholding;

use rust_decimal::Decimal;

use super::money::round;

pub fn to_euro(amount: Decimal) -> Decimal {
    round(amount, 0)
}
