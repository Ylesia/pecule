//! From what the user types to the whole loan.

use jiff::civil::Date;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::{
    LoanError,
    schedule::{
        Insurance, Payment, ScheduleTerms, as_months, borrowable_amount, repayment_schedule,
        required_duration, total_insurance, total_interest,
    },
};
use crate::domain::{money::power, payments::bank_monthly_payment};

const APR_STEPS: u32 = 60;

/// Estimated annual percentage rate, as a fraction. None above 100 % a **month**, where it
/// means nothing.
pub fn apr(received: Decimal, paid: &[Decimal]) -> Option<Decimal> {
    let present_value = |rate: Decimal| {
        paid.iter().rev().fold(Decimal::ZERO, |total, payment| {
            (total + payment) / (Decimal::ONE + rate)
        })
    };
    if paid.iter().sum::<Decimal>() <= received {
        return Some(Decimal::ZERO);
    }
    let (mut low, mut high) = (Decimal::ZERO, Decimal::ONE);
    if present_value(high) > received {
        return None;
    }
    for _ in 0..APR_STEPS {
        let middle = (low + high) / Decimal::TWO;
        if present_value(middle) > received {
            low = middle;
        } else {
            high = middle;
        }
    }
    Some(power(Decimal::ONE + high, 12) - Decimal::ONE)
}

/// What is searched, with what is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case", tag = "solve_for")]
pub enum Question {
    MonthlyPayment {
        principal: Decimal,
        months: usize,
    },
    /// `monthly_payment` includes the insurance.
    Principal {
        monthly_payment: Decimal,
        months: usize,
    },
    /// `monthly_payment` does not include the insurance.
    Duration {
        principal: Decimal,
        monthly_payment: Decimal,
    },
}

/// For a loan already running, the principal is what is still owed and the months are the
/// payments left; it has neither fees nor APR.
#[derive(Debug, Clone, Deserialize)]
pub struct LoanRequest {
    #[serde(flatten)]
    pub question: Question,
    pub rate: Decimal,
    pub insurance: Insurance,
    /// The bank requires the insurance: it then counts in the APR.
    pub is_insurance_required: bool,
    /// Arrangement, guarantee and other fees.
    pub fees: Decimal,
    pub first_payment_on: Option<Date>,
    pub is_running: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Loan {
    pub principal: Decimal,
    pub requested_months: usize,
    /// Without insurance.
    pub monthly_payment: Decimal,
    pub fees: Decimal,
    pub payments: Vec<Payment>,
    pub apr: Option<Decimal>,
}

impl Loan {
    /// Real number of payments.
    pub fn months(&self) -> usize {
        self.payments.len()
    }

    /// The one of the first payment, which is the highest.
    pub fn monthly_insurance(&self) -> Decimal {
        self.payments
            .first()
            .map_or(Decimal::ZERO, |payment| payment.insurance)
    }

    pub fn total_monthly_payment(&self) -> Decimal {
        self.monthly_payment + self.monthly_insurance()
    }

    pub fn last_payment(&self) -> Option<&Payment> {
        self.payments.last()
    }

    pub fn interest(&self) -> Decimal {
        total_interest(&self.payments)
    }

    pub fn insurance(&self) -> Decimal {
        total_insurance(&self.payments)
    }

    pub fn total_cost(&self) -> Decimal {
        self.interest() + self.insurance() + self.fees
    }

    /// The rounded payment repays everything before the end (extreme rates and durations).
    pub fn ends_early(&self) -> bool {
        self.months() < self.requested_months
    }

    /// Last payment more than twice the others, for the same reason.
    pub fn has_odd_last_payment(&self) -> bool {
        self.last_payment()
            .is_some_and(|last| last.without_insurance() > Decimal::TWO * self.monthly_payment)
    }
}

pub fn simulate(request: &LoanRequest) -> Result<Loan, LoanError> {
    let principal = match request.question {
        Question::Principal {
            monthly_payment,
            months,
        } => borrowable_amount(monthly_payment, request.rate, months, request.insurance)?,
        Question::MonthlyPayment { principal, .. } | Question::Duration { principal, .. } => {
            principal
        }
    };
    let fees = if request.is_running {
        Decimal::ZERO
    } else {
        request.fees
    };
    if fees >= principal {
        return Err(LoanError::FeesTooHigh);
    }
    let (months, monthly_payment) = match request.question {
        Question::Duration {
            monthly_payment, ..
        } => (
            required_duration(principal, request.rate, monthly_payment)?,
            monthly_payment,
        ),
        Question::MonthlyPayment { months, .. } | Question::Principal { months, .. } => (
            months,
            bank_monthly_payment(principal, request.rate, as_months(months)),
        ),
    };
    let payments = repayment_schedule(&ScheduleTerms {
        principal,
        rate: request.rate,
        months,
        monthly_payment,
        insurance: request.insurance,
        first_payment_on: request.first_payment_on,
        already_paid: 0,
        initial_capital: None,
    });
    let apr = if request.is_running {
        None
    } else {
        let paid: Vec<_> = payments
            .iter()
            .map(|payment| {
                if request.is_insurance_required {
                    payment.total()
                } else {
                    payment.without_insurance()
                }
            })
            .collect();
        apr(principal - fees, &paid)
    };
    Ok(Loan {
        principal,
        requested_months: months,
        monthly_payment,
        fees,
        payments,
        apr,
    })
}
