//! Loan simulator. Rounded as a bank does: payment, interest and insurance of each month to the
//! cent, and a last payment that settles the rest. Rates are fractions (3.6 % is 0.036).

pub mod debt_ratio;
pub mod parameters;
pub mod prepayment;
pub mod schedule;
pub mod simulation;

use rust_decimal::Decimal;
use serde::Serialize;

use super::tax_parameters::MissingParameters;

/// Each field is valid alone, but the calculation is impossible.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize)]
#[serde(rename_all = "snake_case", tag = "error", content = "value")]
pub enum LoanError {
    #[error("the payment does not cover the interest of the first month ({0})")]
    PaymentTooLow(Decimal),
    #[error("the loan would last too long")]
    TooLong,
    #[error("the insurance takes the whole payment")]
    InsuranceTooHigh,
    #[error("nothing can be borrowed")]
    NothingToBorrow,
    #[error("the fees exceed the principal")]
    FeesTooHigh,
    #[error("the payment after which to repay early is missing")]
    PrepaymentDateMissing,
    #[error("an early repayment comes at the latest after payment {0}")]
    PrepaymentTooLate(usize),
    #[error("a loan of one payment cannot be repaid early")]
    TooShort,
    #[error("the early fee is missing")]
    EarlyFeeMissing,
    #[error("there is no income")]
    NoIncome,
    #[error(transparent)]
    MissingParameters(#[from] MissingParameters),
}
