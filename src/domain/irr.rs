//! Search of the yearly rate that makes dated payments balance.

use rust_decimal::{Decimal, prelude::ToPrimitive};

pub const DAYS_IN_YEAR: i32 = 365;

/// A payment, `days` days after the first one. Negative: money given.
pub type Flow = (i32, Decimal);

/// Sum of the flows brought back to the first day, with 365-day years.
///
/// This is the one place with binary floating-point numbers: at -99 % over some years the powers
/// leave the range of `Decimal`. Only the sign of the result is used, to choose the next rate to
/// try; no amount is ever computed from it.
pub fn net_present_value(flows: &[Flow], rate: Decimal) -> f64 {
    let yearly = (Decimal::ONE + rate).to_f64().unwrap_or(f64::NAN);
    flows
        .iter()
        .map(|(days, amount)| {
            amount.to_f64().unwrap_or(f64::NAN)
                / yearly.powf(f64::from(*days) / f64::from(DAYS_IN_YEAR))
        })
        .sum()
}

/// Cuts the interval in two until it is smaller than `precision`, and gives its middle.
/// None when both ends have the same sign: no rate fits.
pub fn yearly_rate(
    flows: &[Flow],
    mut low: Decimal,
    mut high: Decimal,
    precision: Decimal,
) -> Option<Decimal> {
    let at_low = net_present_value(flows, low);
    let at_high = net_present_value(flows, high);
    if at_low == 0.0 {
        return Some(low);
    }
    if at_high == 0.0 {
        return Some(high);
    }
    if (at_low > 0.0) == (at_high > 0.0) {
        return None;
    }
    while high - low >= precision {
        let middle = (low + high) / Decimal::TWO;
        let value = net_present_value(flows, middle);
        if value == 0.0 {
            return Some(middle);
        }
        if (value > 0.0) == (at_low > 0.0) {
            low = middle;
        } else {
            high = middle;
        }
    }
    Some((low + high) / Decimal::TWO)
}
