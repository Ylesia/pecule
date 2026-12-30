//! The payment of a loan with constant payments. Shared by the loan and rental modules.

use rust_decimal::Decimal;

use super::money::{power, to_cents};

pub const TWELVE: Decimal = Decimal::from_parts(12, 0, 0, false, 0);

/// Payment without insurance: `principal * i / (1 - (1 + i)^-n)`, where `i` is a twelfth of the
/// yearly rate. Not rounded. No principal or no duration: 0.
pub fn monthly_payment(principal: Decimal, yearly_rate: Decimal, months: i32) -> Decimal {
    if principal <= Decimal::ZERO || months <= 0 {
        return Decimal::ZERO;
    }
    if yearly_rate.is_zero() {
        return principal / Decimal::from(months);
    }
    let rate = yearly_rate / TWELVE;
    principal * rate / (Decimal::ONE - power(Decimal::ONE + rate, -months))
}

/// The same to the cent, as written on a loan offer.
pub fn bank_monthly_payment(principal: Decimal, yearly_rate: Decimal, months: i32) -> Decimal {
    to_cents(monthly_payment(principal, yearly_rate, months))
}
