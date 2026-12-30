//! Share of the income taken by the loans.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::{
    LoanError,
    parameters::LoanParameters,
    prepayment::LoanKind,
    schedule::{as_months, borrowable_amount},
    simulation::{Loan, LoanRequest},
};
use crate::domain::{money::to_cents, tax_parameters::TaxParameter};

/// Amounts per month.
#[derive(Debug, Clone, Deserialize)]
pub struct DebtRatioRequest {
    /// Net, before income tax.
    pub income: Decimal,
    pub other_loans: Decimal,
    pub rents: Decimal,
    /// Share of the rents that the bank counts, as a fraction.
    pub rent_share_counted: Decimal,
    pub kind: LoanKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DebtRatio {
    pub counted_income: Decimal,
    pub costs: Decimal,
    pub ratio: Decimal,
    /// Only for a mortgage.
    pub benchmark: Option<Benchmark>,
}

/// What banks usually accept for a mortgage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Benchmark {
    pub ratio_max: Decimal,
    /// With insurance.
    pub monthly_payment_max: Decimal,
    pub principal_max: Decimal,
    pub months_max: i32,
    pub is_too_long: bool,
}

impl DebtRatio {
    pub fn is_above_benchmark(&self) -> bool {
        self.benchmark
            .as_ref()
            .is_some_and(|benchmark| self.ratio > benchmark.ratio_max)
    }
}

pub fn debt_ratio(
    request: &LoanRequest,
    loan: &Loan,
    asked: &DebtRatioRequest,
    parameters: &LoanParameters,
) -> Result<DebtRatio, LoanError> {
    let counted_income = asked.income + asked.rents * asked.rent_share_counted;
    if counted_income <= Decimal::ZERO {
        return Err(LoanError::NoIncome);
    }
    let costs = loan.total_monthly_payment() + asked.other_loans;
    let benchmark = match asked.kind {
        LoanKind::Consumer => None,
        LoanKind::Mortgage => {
            let (ratio, months) = (parameters.debt_ratio_max, parameters.mortgage_duration_max);
            let (Some(ratio_max), Some(months_max)) = (ratio, months) else {
                return Err(parameters
                    .missing(&[
                        (TaxParameter::LoanDebtRatioMax, ratio.is_some()),
                        (TaxParameter::MortgageDurationMax, months.is_some()),
                    ])
                    .into());
            };
            let monthly_payment_max =
                to_cents(ratio_max * counted_income - asked.other_loans).max(Decimal::ZERO);
            Some(Benchmark {
                ratio_max,
                monthly_payment_max,
                // Nothing to borrow with that payment: 0.
                principal_max: borrowable_amount(
                    monthly_payment_max,
                    request.rate,
                    loan.requested_months,
                    request.insurance,
                )
                .unwrap_or_default(),
                months_max,
                is_too_long: as_months(loan.requested_months) > months_max,
            })
        }
    };
    Ok(DebtRatio {
        counted_income,
        costs,
        ratio: costs / counted_income,
        benchmark,
    })
}
