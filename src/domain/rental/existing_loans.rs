//! Loans already running on an owned property. Rounded as a bank does, and summed by calendar
//! year.

use std::collections::BTreeMap;

use jiff::civil::Date;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::{
    dates::same_day_after_months,
    money::{power, to_cents},
    payments::{TWELVE, bank_monthly_payment},
};

/// In euros. Beyond, the payment typed is reported as odd: wrong rate or duration, or insurance
/// included.
const TOLERATED_GAP: Decimal = Decimal::ONE;
/// Safety limit of a loan known by its balance: 50 years.
const MAX_PAYMENTS: i32 = 600;

/// How the loan is described.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum LoanTerms {
    /// By its offer. The payment is optional; when typed, it is the one used.
    Offer {
        capital: Decimal,
        duration_months: i32,
        first_payment_on: Option<Date>,
    },
    /// By what is owed at a date, after the payment of that day. The payment is needed.
    Balance {
        remaining_capital: Decimal,
        remaining_capital_on: Option<Date>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExistingLoan {
    pub label: String,
    #[serde(flatten)]
    pub terms: LoanTerms,
    pub rate: Decimal,
    /// Without insurance.
    pub monthly_payment: Option<Decimal>,
    /// In year 1 of the projection.
    pub monthly_insurance: Decimal,
    /// Yearly.
    pub insurance_growth: Decimal,
}

impl ExistingLoan {
    /// An empty line of the form is ignored.
    pub fn is_used(&self) -> bool {
        let capital = match &self.terms {
            LoanTerms::Offer { capital, .. } => capital,
            LoanTerms::Balance {
                remaining_capital, ..
            } => remaining_capital,
        };
        *capital > Decimal::ZERO
    }
}

/// From the offer, or the one typed for a balance.
pub fn computed_monthly_payment(loan: &ExistingLoan) -> Decimal {
    match loan.terms {
        LoanTerms::Offer {
            capital,
            duration_months,
            ..
        } => bank_monthly_payment(capital, loan.rate, duration_months),
        LoanTerms::Balance { .. } => loan.monthly_payment.unwrap_or_default(),
    }
}

pub fn applied_monthly_payment(loan: &ExistingLoan) -> Decimal {
    loan.monthly_payment
        .filter(|payment| *payment > Decimal::ZERO)
        .unwrap_or_else(|| computed_monthly_payment(loan))
}

/// Typed payment minus computed payment, when it is worth a warning.
pub fn monthly_payment_gap(loan: &ExistingLoan) -> Option<Decimal> {
    if matches!(loan.terms, LoanTerms::Balance { .. }) || !loan.is_used() {
        return None;
    }
    let gap = loan.monthly_payment? - computed_monthly_payment(loan);
    (gap.abs() > TOLERATED_GAP).then_some(gap)
}

/// Insurance of one payment in the calendar year `year`; the amount typed is the one of
/// `reference_year`.
pub fn insurance_for_year(loan: &ExistingLoan, year: i32, reference_year: i32) -> Decimal {
    let growth = power(Decimal::ONE + loan.insurance_growth, year - reference_year);
    to_cents(loan.monthly_insurance * growth)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DatedPayment {
    pub number: i32,
    pub date: Date,
    pub interest: Decimal,
    pub principal: Decimal,
    pub insurance: Decimal,
    pub remaining_capital: Decimal,
}

impl DatedPayment {
    pub fn monthly_payment(&self) -> Decimal {
        self.interest + self.principal
    }

    pub fn total(&self) -> Decimal {
        self.monthly_payment() + self.insurance
    }

    pub fn year(&self) -> i32 {
        i32::from(self.date.year())
    }
}

/// All the payments until the loan is settled. Empty when the loan is incomplete.
pub fn loan_schedule(loan: &ExistingLoan, reference_year: i32) -> Vec<DatedPayment> {
    let payment = applied_monthly_payment(loan);
    // A balance is known after a payment: the next one comes a month later.
    let (capital, start, shift, count) = match loan.terms {
        LoanTerms::Offer {
            capital,
            duration_months,
            first_payment_on: Some(first),
        } => (capital, first, 0, duration_months),
        LoanTerms::Balance {
            remaining_capital,
            remaining_capital_on: Some(date),
        } => (remaining_capital, date, 1, MAX_PAYMENTS),
        _ => return Vec::new(),
    };
    if !loan.is_used() || payment <= Decimal::ZERO {
        return Vec::new();
    }
    let mut owed = capital;
    let mut payments = Vec::new();
    for number in 1..=count {
        let date = same_day_after_months(start, number - 1 + shift);
        let interest = to_cents(owed * loan.rate / TWELVE);
        let principal = if number == count {
            owed
        } else {
            owed.min((payment - interest).max(Decimal::ZERO))
        };
        owed -= principal;
        payments.push(DatedPayment {
            number,
            date,
            interest,
            principal,
            insurance: insurance_for_year(loan, i32::from(date.year()), reference_year),
            remaining_capital: owed,
        });
        if owed.is_zero() {
            break;
        }
    }
    payments
}

/// One calendar year, for one loan or for all of them.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct CalendarYear {
    pub year: i32,
    pub payment_count: usize,
    pub interest: Decimal,
    pub principal: Decimal,
    pub insurance: Decimal,
    /// On 31 December.
    pub remaining_capital: Decimal,
}

impl CalendarYear {
    pub fn monthly_payments(&self) -> Decimal {
        self.interest + self.principal
    }

    pub fn total(&self) -> Decimal {
        self.monthly_payments() + self.insurance
    }
}

/// Before the first payment, what is owed is the starting amount; after the last, all is 0.
fn sum_of_year(payments: &[DatedPayment], year: i32) -> CalendarYear {
    let mut sum = CalendarYear {
        year,
        ..CalendarYear::default()
    };
    if let Some(first) = payments.first().filter(|first| year < first.year()) {
        sum.remaining_capital = first.remaining_capital + first.principal;
    }
    for payment in payments.iter().filter(|payment| payment.year() == year) {
        sum.payment_count += 1;
        sum.interest += payment.interest;
        sum.principal += payment.principal;
        sum.insurance += payment.insurance;
        sum.remaining_capital = payment.remaining_capital;
    }
    sum
}

/// Every year asked is there, even without a payment.
pub fn calendar_year_sums(
    payments: &[DatedPayment],
    years: impl IntoIterator<Item = i32>,
) -> BTreeMap<i32, CalendarYear> {
    years
        .into_iter()
        .map(|year| (year, sum_of_year(payments, year)))
        .collect()
}

pub fn loans_summary(
    schedules: &[&[DatedPayment]],
    years: impl IntoIterator<Item = i32>,
) -> Vec<CalendarYear> {
    years
        .into_iter()
        .map(|year| {
            let mut all = CalendarYear {
                year,
                ..CalendarYear::default()
            };
            for payments in schedules {
                let one = sum_of_year(payments, year);
                all.payment_count += one.payment_count;
                all.interest += one.interest;
                all.principal += one.principal;
                all.insurance += one.insurance;
                all.remaining_capital += one.remaining_capital;
            }
            all
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ComputedLoan {
    /// Place in the form, from 1.
    pub number: usize,
    pub loan: ExistingLoan,
    pub payments: Vec<DatedPayment>,
    pub computed_monthly_payment: Decimal,
    pub applied_monthly_payment: Decimal,
    pub gap: Option<Decimal>,
}

pub fn compute_loans(loans: &[ExistingLoan], reference_year: i32) -> Vec<ComputedLoan> {
    loans
        .iter()
        .zip(1..)
        .filter(|(loan, _)| loan.is_used())
        .map(|(loan, number)| ComputedLoan {
            number,
            loan: loan.clone(),
            payments: loan_schedule(loan, reference_year),
            computed_monthly_payment: computed_monthly_payment(loan),
            applied_monthly_payment: applied_monthly_payment(loan),
            gap: monthly_payment_gap(loan),
        })
        .collect()
}
