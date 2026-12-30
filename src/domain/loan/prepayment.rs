//! Repaying a part or all of a loan before its end.

use jiff::civil::Date;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::{
    LoanError,
    parameters::LoanParameters,
    schedule::{
        Payment, ScheduleTerms, as_months, repayment_schedule, total_insurance, total_interest,
    },
    simulation::{Loan, LoanRequest},
};
use crate::domain::{
    legal_rules::LONG_CONSUMER_LOAN_MONTHS,
    money::to_cents,
    payments::{TWELVE, bank_monthly_payment},
    tax_parameters::TaxParameter,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoanKind {
    Mortgage,
    Consumer,
}

/// What stays the same after the early repayment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Keep {
    MonthlyPayment,
    Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EarlyFee {
    /// Highest fee allowed by the law.
    Legal,
    None,
    /// Typed by the user; empty is an error.
    Typed(Option<Decimal>),
}

/// The numbers a legal early fee depends on.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct EarlyFeeBase {
    pub repaid: Decimal,
    /// Before the early repayment.
    pub owed: Decimal,
    pub rate: Decimal,
    pub months_left: usize,
    pub saved_interest: Decimal,
}

pub fn legal_early_fee(
    parameters: &LoanParameters,
    kind: LoanKind,
    base: &EarlyFeeBase,
) -> Result<Decimal, LoanError> {
    match kind {
        LoanKind::Mortgage => {
            let (months, share) = (
                parameters.mortgage_early_fee_months,
                parameters.mortgage_early_fee_rate,
            );
            let (Some(months), Some(share)) = (months, share) else {
                return Err(parameters
                    .missing(&[
                        (TaxParameter::MortgageEarlyFeeMonths, months.is_some()),
                        (TaxParameter::MortgageEarlyFeeRate, share.is_some()),
                    ])
                    .into());
            };
            let interest = base.repaid * base.rate * Decimal::from(months) / TWELVE;
            Ok(to_cents(interest.min(base.owed * share)))
        }
        LoanKind::Consumer => {
            let (threshold, long, short) = (
                parameters.consumer_early_fee_threshold,
                parameters.consumer_early_fee_rate,
                parameters.consumer_early_fee_rate_short,
            );
            let (Some(threshold), Some(long), Some(short)) = (threshold, long, short) else {
                return Err(parameters
                    .missing(&[
                        (TaxParameter::ConsumerEarlyFeeThreshold, threshold.is_some()),
                        (TaxParameter::ConsumerEarlyFeeRate, long.is_some()),
                        (TaxParameter::ConsumerEarlyFeeRateShort, short.is_some()),
                    ])
                    .into());
            };
            if base.repaid <= threshold {
                return Ok(Decimal::ZERO);
            }
            let share = if base.months_left > LONG_CONSUMER_LOAN_MONTHS {
                long
            } else {
                short
            };
            // Saved interest can be negative (see `Prepayment`): the fee cannot.
            Ok(to_cents(base.repaid * share)
                .min(base.saved_interest)
                .max(Decimal::ZERO))
        }
    }
}

/// Share of the lender's fees given back when the loan is settled: by the months left.
pub fn refunded_fees(lender_fees: Decimal, months: usize, after: usize) -> Decimal {
    let left = Decimal::from(months) - Decimal::from(after);
    to_cents(lender_fees * left / Decimal::from(months))
}

#[derive(Debug, Clone, Deserialize)]
pub struct PrepaymentRequest {
    pub amount: Decimal,
    /// Number of the last payment made before the early repayment.
    pub after: Option<usize>,
    pub keep: Keep,
    pub kind: LoanKind,
    pub early_fee: EarlyFee,
    /// Fees of the lender to give back when the loan is settled; 0 when the rule does not apply.
    pub lender_fees: Decimal,
}

/// The loan with an early repayment, compared with the same loan without it.
///
/// Saved interest can be negative: when the last payment of the loan was small, keeping the
/// duration lowers the payment and slows down the repayment of the rest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Prepayment {
    pub after: usize,
    pub date: Option<Date>,
    /// Really repaid.
    pub amount: Decimal,
    /// More was asked than what is owed.
    pub is_capped: bool,
    /// Before the early repayment.
    pub owed: Decimal,
    /// Without insurance. None when the loan is settled.
    pub new_monthly_payment: Option<Decimal>,
    pub payments: Vec<Payment>,
    pub months_saved: usize,
    pub saved_interest: Decimal,
    pub saved_insurance: Decimal,
    pub refunded_fees: Decimal,
    pub early_fee: Decimal,
}

impl Prepayment {
    pub fn is_settled(&self) -> bool {
        self.amount == self.owed
    }

    pub fn owed_after(&self) -> Decimal {
        self.owed - self.amount
    }

    pub fn interest(&self) -> Decimal {
        total_interest(&self.payments)
    }

    pub fn insurance(&self) -> Decimal {
        total_insurance(&self.payments)
    }

    pub fn net_gain(&self) -> Decimal {
        self.saved_interest + self.saved_insurance + self.refunded_fees - self.early_fee
    }
}

/// Early repayment right after payment `asked.after` of `loan`.
pub fn prepay(
    request: &LoanRequest,
    loan: &Loan,
    asked: &PrepaymentRequest,
    parameters: &LoanParameters,
) -> Result<Prepayment, LoanError> {
    let months = loan.months();
    if months < 2 {
        return Err(LoanError::TooShort);
    }
    let after = asked.after.ok_or(LoanError::PrepaymentDateMissing)?;
    let too_late = LoanError::PrepaymentTooLate(months - 1);
    if after >= months {
        return Err(too_late);
    }
    // Payment 0 does not exist either.
    let last_paid = after
        .checked_sub(1)
        .and_then(|index| loan.payments.get(index))
        .ok_or(too_late)?;
    if asked.early_fee == EarlyFee::Typed(None) {
        return Err(LoanError::EarlyFeeMissing);
    }
    let owed = last_paid.remaining_capital;
    let amount = asked.amount.min(owed);
    let rest = owed - amount;
    let months_left = months - after;
    let mut payments = loan.payments[..after].to_vec();
    let mut new_monthly_payment = None;
    if rest > Decimal::ZERO {
        let monthly_payment = match asked.keep {
            Keep::MonthlyPayment => loan.monthly_payment,
            Keep::Duration => bank_monthly_payment(rest, request.rate, as_months(months_left)),
        };
        new_monthly_payment = Some(monthly_payment);
        payments.extend(repayment_schedule(&ScheduleTerms {
            principal: rest,
            rate: request.rate,
            months: months_left,
            monthly_payment,
            insurance: request.insurance,
            first_payment_on: request.first_payment_on,
            already_paid: after,
            initial_capital: Some(loan.principal),
        }));
    }
    let saved_interest = loan.interest() - total_interest(&payments);
    let early_fee = match asked.early_fee {
        EarlyFee::Legal => legal_early_fee(
            parameters,
            asked.kind,
            &EarlyFeeBase {
                repaid: amount,
                owed,
                rate: request.rate,
                months_left,
                saved_interest,
            },
        )?,
        EarlyFee::Typed(Some(fee)) => fee,
        EarlyFee::Typed(None) | EarlyFee::None => Decimal::ZERO,
    };
    Ok(Prepayment {
        after,
        date: last_paid.date,
        amount,
        is_capped: asked.amount > owed,
        owed,
        new_monthly_payment,
        months_saved: months - payments.len(),
        saved_interest,
        saved_insurance: loan.insurance() - total_insurance(&payments),
        refunded_fees: if rest.is_zero() {
            refunded_fees(asked.lender_fees, months, after)
        } else {
            Decimal::ZERO
        },
        early_fee,
        payments,
    })
}
