//! Amounts are exact decimals, never binary floating-point numbers.

use rust_decimal::{Decimal, RoundingStrategy};

/// Half goes away from zero: 0.125 gives 0.13 and -0.125 gives -0.13.
pub fn round(value: Decimal, decimals: u32) -> Decimal {
    value.round_dp_with_strategy(decimals, RoundingStrategy::MidpointAwayFromZero)
}

pub fn to_cents(value: Decimal) -> Decimal {
    round(value, 2)
}

/// `base` to a whole power, by repeated squaring. Zero has no negative power: it gives 0.
pub fn power(base: Decimal, exponent: i32) -> Decimal {
    let mut result = Decimal::ONE;
    let mut factor = base;
    let mut left = exponent.unsigned_abs();
    while left > 0 {
        if left % 2 == 1 {
            result *= factor;
        }
        left /= 2;
        if left > 0 {
            factor *= factor;
        }
    }
    if exponent < 0 {
        return Decimal::ONE.checked_div(result).unwrap_or_default();
    }
    result
}
