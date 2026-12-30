//! Cost of a purchase and its loan. Unlike a bank, nothing is rounded here.

use rust_decimal::Decimal;
use serde::Serialize;

use crate::domain::payments::{TWELVE, monthly_payment};

/// In euros, typed as euros or as a share of the price.
pub fn agency_fee(price: Decimal, value: Decimal, is_share_of_price: bool) -> Decimal {
    if is_share_of_price {
        price * value
    } else {
        value
    }
}

pub fn notary_fee(price: Decimal, rate: Decimal) -> Decimal {
    price * rate
}

pub fn total_cost(
    price: Decimal,
    agency_fee: Decimal,
    notary_fee: Decimal,
    works: Decimal,
    furniture: Decimal,
    bank_fees: Decimal,
) -> Decimal {
    price + agency_fee + notary_fee + works + furniture + bank_fees
}

/// Never negative.
pub fn borrowed_capital(cost: Decimal, down_payment: Decimal) -> Decimal {
    (cost - down_payment).max(Decimal::ZERO)
}

/// The same each month, on the amount borrowed.
pub fn monthly_insurance(capital: Decimal, yearly_rate: Decimal) -> Decimal {
    capital * yearly_rate / TWELVE
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PurchasePayment {
    pub number: i32,
    /// 1 for the first twelve payments.
    pub year: i32,
    pub interest: Decimal,
    pub principal: Decimal,
    pub remaining_capital: Decimal,
}

/// The last payment repays exactly the rest.
pub fn repayment_schedule(capital: Decimal, rate: Decimal, months: i32) -> Vec<PurchasePayment> {
    let payment = monthly_payment(capital, rate, months);
    if payment.is_zero() {
        return Vec::new();
    }
    let mut owed = capital;
    (1..=months)
        .map(|number| {
            let interest = owed * rate / TWELVE;
            let principal = if number == months {
                owed
            } else {
                payment - interest
            };
            owed -= principal;
            PurchasePayment {
                number,
                year: (number - 1) / 12 + 1,
                interest,
                principal,
                remaining_capital: owed,
            }
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LoanYear {
    pub year: i32,
    pub payment_count: i32,
    pub interest: Decimal,
    pub principal: Decimal,
    /// At the end of the year.
    pub remaining_capital: Decimal,
}

pub fn yearly_sums(payments: &[PurchasePayment]) -> Vec<LoanYear> {
    let mut years: Vec<LoanYear> = Vec::new();
    for payment in payments {
        if years.last().is_none_or(|last| last.year != payment.year) {
            years.push(LoanYear {
                year: payment.year,
                payment_count: 0,
                interest: Decimal::ZERO,
                principal: Decimal::ZERO,
                remaining_capital: Decimal::ZERO,
            });
        }
        if let Some(year) = years.last_mut() {
            year.payment_count += 1;
            year.interest += payment.interest;
            year.principal += payment.principal;
            year.remaining_capital = payment.remaining_capital;
        }
    }
    years
}
