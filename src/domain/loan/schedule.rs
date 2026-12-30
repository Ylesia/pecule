//! Monthly payments of a loan.

use jiff::civil::Date;
use rust_decimal::{Decimal, RoundingStrategy};
use serde::{Deserialize, Serialize};

use super::LoanError;
use crate::domain::{
    dates::same_day_after_months,
    money::to_cents,
    payments::{TWELVE, monthly_payment},
};

/// Longest duration that can be typed, in months.
pub const MAX_MONTHS: usize = 420;

/// How the insurance of a payment is worked out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "mode", content = "value")]
pub enum Insurance {
    /// Yearly rate on the amount borrowed at the start.
    InitialCapital(Decimal),
    /// Yearly rate on what is still owed.
    RemainingCapital(Decimal),
    /// Euros a month.
    Amount(Decimal),
}

impl Default for Insurance {
    fn default() -> Self {
        Self::Amount(Decimal::ZERO)
    }
}

impl Insurance {
    /// `owed` is what is owed before the payment.
    pub fn of_payment(self, initial_capital: Decimal, owed: Decimal) -> Decimal {
        match self {
            Self::Amount(amount) => amount,
            Self::InitialCapital(rate) => to_cents(initial_capital * rate / TWELVE),
            Self::RemainingCapital(rate) => to_cents(owed * rate / TWELVE),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Payment {
    pub number: usize,
    pub date: Option<Date>,
    pub interest: Decimal,
    pub principal: Decimal,
    pub insurance: Decimal,
    /// Still owed after the payment.
    pub remaining_capital: Decimal,
}

impl Payment {
    pub fn without_insurance(&self) -> Decimal {
        self.interest + self.principal
    }

    pub fn total(&self) -> Decimal {
        self.without_insurance() + self.insurance
    }
}

pub fn total_interest(payments: &[Payment]) -> Decimal {
    payments.iter().map(|p| p.interest).sum()
}

pub fn total_insurance(payments: &[Payment]) -> Decimal {
    payments.iter().map(|p| p.insurance).sum()
}

/// Largest amount for a payment **with insurance**, rounded down to the euro.
///
/// Insurance on the remaining capital costs the most in the first month: same formula as on
/// the initial capital.
pub fn borrowable_amount(
    total_monthly_payment: Decimal,
    rate: Decimal,
    months: usize,
    insurance: Insurance,
) -> Result<Decimal, LoanError> {
    let (budget, insurance_rate) = match insurance {
        Insurance::Amount(amount) if amount >= total_monthly_payment => {
            return Err(LoanError::InsuranceTooHigh);
        }
        Insurance::Amount(amount) => (total_monthly_payment - amount, Decimal::ZERO),
        Insurance::InitialCapital(rate) | Insurance::RemainingCapital(rate) => {
            (total_monthly_payment, rate)
        }
    };
    let amount = if rate.is_zero() {
        // The payment for one euro (1/240) would lose digits, and rounding down a whole euro.
        let months = Decimal::from(months);
        budget * TWELVE * months / (TWELVE + insurance_rate * months)
    } else {
        let per_euro = monthly_payment(Decimal::ONE, rate, as_months(months));
        budget
            .checked_div(per_euro + insurance_rate / TWELVE)
            .unwrap_or_default()
    }
    .round_dp_with_strategy(0, RoundingStrategy::ToZero);
    if amount <= Decimal::ZERO {
        return Err(LoanError::NothingToBorrow);
    }
    Ok(amount)
}

pub(super) fn as_months(count: usize) -> i32 {
    i32::try_from(count).unwrap_or(i32::MAX)
}

/// What is needed to roll out the payments of a loan.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct ScheduleTerms {
    pub principal: Decimal,
    pub rate: Decimal,
    /// Payments left.
    pub months: usize,
    /// Without insurance.
    pub monthly_payment: Decimal,
    #[serde(default)]
    pub insurance: Insurance,
    #[serde(default)]
    pub first_payment_on: Option<Date>,
    /// Payments made before these ones, after an early repayment: shifts numbers and dates.
    #[serde(default)]
    pub already_paid: usize,
    /// Base of [`Insurance::InitialCapital`] when it is not `principal`.
    #[serde(default)]
    pub initial_capital: Option<Decimal>,
}

/// The last payment settles the loan, which ends sooner when everything is already repaid.
pub fn repayment_schedule(terms: &ScheduleTerms) -> Vec<Payment> {
    let initial_capital = terms.initial_capital.unwrap_or(terms.principal);
    let last = terms.already_paid + terms.months;
    let mut owed = terms.principal;
    let mut payments = Vec::with_capacity(terms.months);
    for number in terms.already_paid + 1..=last {
        // Divided last: a twelfth of 4 % cannot be written exactly, and half a cent would be lost.
        let interest = to_cents(owed * terms.rate / TWELVE);
        let principal = if number == last {
            owed
        } else {
            owed.min((terms.monthly_payment - interest).max(Decimal::ZERO))
        };
        let insurance = terms.insurance.of_payment(initial_capital, owed);
        owed -= principal;
        payments.push(Payment {
            number,
            date: terms
                .first_payment_on
                .map(|first| same_day_after_months(first, as_months(number - 1))),
            interest,
            principal,
            insurance,
            remaining_capital: owed,
        });
        if owed.is_zero() {
            break;
        }
    }
    payments
}

/// Number of payments with a payment **without insurance**, found by rolling out the schedule.
pub fn required_duration(
    principal: Decimal,
    rate: Decimal,
    monthly_payment: Decimal,
) -> Result<usize, LoanError> {
    let interest = to_cents(principal * rate / TWELVE);
    if monthly_payment <= interest {
        return Err(LoanError::PaymentTooLow(interest));
    }
    // One payment more than the limit: when it is used, the loan is too long.
    let months = repayment_schedule(&ScheduleTerms {
        principal,
        rate,
        months: MAX_MONTHS + 1,
        monthly_payment,
        insurance: Insurance::default(),
        first_payment_on: None,
        already_paid: 0,
        initial_capital: None,
    })
    .len();
    if months > MAX_MONTHS {
        return Err(LoanError::TooLong);
    }
    Ok(months)
}

/// Payments of one calendar year, or of one year of the loan (1, 2, ...) without dates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LoanYear {
    pub year: i32,
    /// Never empty.
    pub payments: Vec<Payment>,
}

impl LoanYear {
    pub fn interest(&self) -> Decimal {
        total_interest(&self.payments)
    }

    pub fn principal(&self) -> Decimal {
        self.payments.iter().map(|p| p.principal).sum()
    }

    pub fn insurance(&self) -> Decimal {
        total_insurance(&self.payments)
    }

    pub fn total(&self) -> Decimal {
        self.payments.iter().map(Payment::total).sum()
    }

    /// At the end of the year.
    pub fn remaining_capital(&self) -> Decimal {
        self.payments
            .last()
            .map_or(Decimal::ZERO, |p| p.remaining_capital)
    }

    /// With insurance, at the first payment of the year.
    pub fn monthly_payment(&self) -> Decimal {
        self.payments.first().map_or(Decimal::ZERO, Payment::total)
    }

    pub fn has_constant_payment(&self) -> bool {
        self.payments
            .iter()
            .all(|p| p.total() == self.monthly_payment())
    }
}

pub fn by_year(payments: &[Payment]) -> Vec<LoanYear> {
    let mut years: Vec<LoanYear> = Vec::new();
    for payment in payments {
        let year = payment.date.map_or_else(
            || as_months((payment.number - 1) / 12 + 1),
            |date| i32::from(date.year()),
        );
        match years.last_mut() {
            Some(last) if last.year == year => last.payments.push(payment.clone()),
            _ => years.push(LoanYear {
                year,
                payments: vec![payment.clone()],
            }),
        }
    }
    years
}
