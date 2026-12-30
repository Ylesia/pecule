//! What `curves.js` draws for a loan. The texts are written here.

use askama::filters::Safe;
use rust_decimal::Decimal;
use serde::Serialize;

use super::results::year_name;
use crate::{
    domain::{
        dates::same_day_after_months,
        loan::{prepayment::Prepayment, schedule::LoanYear, simulation::Loan},
    },
    i18n::Lang,
    web::{error::AppError, page::Page, simulator::embedded_json},
};

/// Months between two marks of the axis.
const STEPS: [usize; 9] = [1, 2, 3, 6, 12, 24, 36, 60, 120];
const MAX_MARKS: usize = 5;
/// Beyond this number of months, the axis counts in years.
const LONG: usize = 24;
const EURO_SIGN: &str = "\u{20ac}";

#[derive(Serialize)]
struct Curve {
    unit: &'static str,
    unit_first: bool,
    average_cost: Option<String>,
    from_zero: bool,
    step: usize,
    /// Text of the axis at each point.
    labels: Vec<String>,
    points: Vec<Point>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reference: Option<Vec<Reference>>,
}

#[derive(Serialize)]
struct Point {
    /// Number of the payment; 0 is the start of the loan.
    day: usize,
    value: Decimal,
    date: String,
    text: String,
    is_complete: bool,
}

#[derive(Serialize)]
struct Reference {
    value: Decimal,
    text: String,
}

/// Remaining capital. With an early repayment, the main curve follows it, down to zero after
/// its end, and the original loan is the dashed one.
pub fn remaining_capital(
    page: &Page,
    loan: &Loan,
    prepayment: Option<&Prepayment>,
) -> Result<Safe<String>, AppError> {
    let months = loan.months();
    let is_long = months > LONG;
    let first_payment = loan.payments.first().and_then(|payment| payment.date);
    let label = |rank: usize| match first_payment {
        Some(first) => {
            // The start is one month before the first payment.
            let months = i32::try_from(rank).unwrap_or_default() - 1;
            let date = same_day_after_months(first, months);
            if is_long {
                date.year().to_string()
            } else {
                format!("{:02}/{}", date.month(), date.year())
            }
        }
        // French says "0 an", in the singular.
        None if is_long && rank < 12 && page.lang == Lang::Fr => {
            page.with("loan.chart.years.one", "count", "0")
        }
        None if is_long => page.count("loan.chart.years", rank / 12),
        None => page.count("loan.chart.months", rank),
    };
    let step = STEPS
        .into_iter()
        .find(|step| months <= step * MAX_MARKS && (step.is_multiple_of(12) || !is_long))
        .unwrap_or(120);
    let title = |rank: usize| {
        let Some(payment) = rank
            .checked_sub(1)
            .and_then(|index| loan.payments.get(index))
        else {
            return page.t("loan.chart.start");
        };
        let title = page.with("loan.chart.payment", "number", rank.to_string());
        match payment.date {
            Some(date) => format!("{title} · {}", page.date(date)),
            None => title,
        }
    };
    let without: Vec<Decimal> = std::iter::once(loan.principal)
        .chain(
            loan.payments
                .iter()
                .map(|payment| payment.remaining_capital),
        )
        .collect();
    let with = prepayment.map(|prepayment| {
        let kept = prepayment.payments.iter().map(|p| p.remaining_capital);
        let mut values: Vec<Decimal> = std::iter::once(loan.principal).chain(kept).collect();
        values.resize(without.len(), Decimal::ZERO);
        // At the early repayment: what is owed once it is done.
        if let Some(value) = values.get_mut(prepayment.after) {
            *value = prepayment.owed_after();
        }
        values
    });
    let text = |value: Decimal| {
        let amount = page.money(value);
        if with.is_some() {
            page.with("loan.chart.with", "amount", amount)
        } else {
            amount
        }
    };
    embedded_json(&Curve {
        unit: EURO_SIGN,
        unit_first: page.lang == Lang::En,
        average_cost: None,
        from_zero: true,
        step,
        labels: (0..without.len()).map(label).collect(),
        points: with
            .as_ref()
            .unwrap_or(&without)
            .iter()
            .enumerate()
            .map(|(rank, value)| Point {
                day: rank,
                value: *value,
                date: title(rank),
                text: text(*value),
                is_complete: true,
            })
            .collect(),
        reference: with.is_some().then(|| {
            without
                .iter()
                .map(|value| Reference {
                    value: *value,
                    text: page.with("loan.chart.without", "amount", page.money(value)),
                })
                .collect()
        }),
    })
}

#[derive(Serialize)]
struct Bars {
    unit: &'static str,
    unit_first: bool,
    labels: Vec<String>,
    titles: Vec<String>,
    principal: Vec<Decimal>,
    interest: Vec<Decimal>,
    texts: Vec<[String; 3]>,
}

/// Principal and interest of each year.
pub fn yearly_bars(
    page: &Page,
    years: &[LoanYear],
    has_dates: bool,
) -> Result<Safe<String>, AppError> {
    let texts = |year: &LoanYear| {
        let monthly = if year.has_constant_payment() {
            "loan.chart.monthly_payment"
        } else {
            "loan.chart.monthly_payment_at_start"
        };
        [
            page.with("loan.chart.interest", "amount", page.money(year.interest())),
            page.with(
                "loan.chart.principal",
                "amount",
                page.money(year.principal()),
            ),
            page.with(monthly, "amount", page.money(year.monthly_payment())),
        ]
    };
    embedded_json(&Bars {
        unit: EURO_SIGN,
        unit_first: page.lang == Lang::En,
        labels: years.iter().map(|year| year.year.to_string()).collect(),
        titles: years
            .iter()
            .map(|year| year_name(page, year, has_dates))
            .collect(),
        principal: years.iter().map(LoanYear::principal).collect(),
        interest: years.iter().map(LoanYear::interest).collect(),
        texts: years.iter().map(texts).collect(),
    })
}
