#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Loan calculations against the recorded values of `tests/golden`, and what must be true of any loan.

mod golden_support;

use std::collections::BTreeMap;

use golden_support::{Input, assert_all_checked, check, with};
use pecule::domain::{
    dates, legal_rules,
    loan::{
        LoanError,
        debt_ratio::debt_ratio,
        parameters::LoanParameters,
        prepayment::{
            self, EarlyFee, EarlyFeeBase, Keep, LoanKind, Prepayment, PrepaymentRequest, prepay,
        },
        schedule::{self, Insurance, Payment, ScheduleTerms, total_insurance, total_interest},
        simulation::{self, Loan, LoanRequest, Question, simulate},
    },
    payments,
    tax_parameters::{TaxParameter, YearValues},
};
use rust_decimal::{Decimal, dec};
use serde_json::{Value, json};

#[test]
fn every_recorded_function_is_checked() {
    assert_all_checked("loan", include_str!("loan.rs"));
}

/// A refusal is recorded as an object, like a result.
fn result(found: Result<Value, LoanError>) -> Result<Value, String> {
    Ok(found.unwrap_or_else(|error| json!(error)))
}

fn payment(payment: &Payment) -> Value {
    json!(payment)
}

fn kind(input: &Input, name: &str) -> LoanKind {
    if input.0[name] == json!(true) {
        LoanKind::Mortgage
    } else {
        LoanKind::Consumer
    }
}

#[test]
fn payments_and_dates() {
    check("loan/monthly_payment", |i| {
        Ok(payments::monthly_payment(
            i.get("principal"),
            i.get("rate"),
            i.get("months"),
        ))
    });
    check("loan/bank_monthly_payment", |i| {
        Ok(payments::bank_monthly_payment(
            i.get("principal"),
            i.get("rate"),
            i.get("months"),
        ))
    });
    check("loan/same_day_after_months", |i| {
        Ok(dates::same_day_after_months(i.get("date"), i.get("count")))
    });
}

#[test]
fn schedules() {
    check("loan/borrowable_amount", |i| {
        result(
            schedule::borrowable_amount(
                i.get("monthly_payment"),
                i.get("rate"),
                i.get("months"),
                i.get("insurance"),
            )
            .map(|amount| json!(amount)),
        )
    });
    check("loan/repayment_schedule", |i| {
        Ok(schedule::repayment_schedule(
            &i.get::<ScheduleTerms>("terms"),
        ))
    });
    check("loan/by_year", |i| {
        let payments = schedule::repayment_schedule(&i.get::<ScheduleTerms>("terms"));
        Ok(schedule::by_year(&payments)
            .iter()
            .map(|year| {
                json!({
                    "year": year.year,
                    "interest": year.interest(),
                    "principal": year.principal(),
                    "insurance": year.insurance(),
                    "total": year.total(),
                    "remaining_capital": year.remaining_capital(),
                    "monthly_payment": year.monthly_payment(),
                    "has_constant_payment": year.has_constant_payment(),
                })
            })
            .collect::<Vec<_>>())
    });
    check("loan/required_duration", |i| {
        result(
            schedule::required_duration(
                i.get("principal"),
                i.get("rate"),
                i.get("monthly_payment"),
            )
            .map(|months| json!(months)),
        )
    });
}

fn loan_view(loan: &Loan) -> Value {
    let mut view = with(
        loan,
        json!({
            "months": loan.months(),
            "monthly_insurance": loan.monthly_insurance(),
            "total_monthly_payment": loan.total_monthly_payment(),
            "last_payment": loan.last_payment().map(payment),
            "interest": loan.interest(),
            "insurance": loan.insurance(),
            "total_cost": loan.total_cost(),
            "ends_early": loan.ends_early(),
            "has_odd_last_payment": loan.has_odd_last_payment(),
        }),
    );
    view.as_object_mut().unwrap().remove("payments");
    view
}

#[test]
fn simulations() {
    check("loan/apr", |i| {
        Ok(simulation::apr(
            i.get("received"),
            &i.get::<Vec<Decimal>>("paid"),
        ))
    });
    check("loan/simulate", |i| {
        result(simulate(&i.get::<LoanRequest>("request")).map(|loan| loan_view(&loan)))
    });
}

fn prepayment_request(asked: &Value) -> PrepaymentRequest {
    let input = Input(asked);
    PrepaymentRequest {
        amount: input.get("amount"),
        after: input.get("after"),
        keep: input.get("keep"),
        kind: kind(&input, "is_mortgage"),
        early_fee: match input.get::<String>("early_fee").as_str() {
            "legal" => EarlyFee::Legal,
            "none" => EarlyFee::None,
            _ => EarlyFee::Typed(input.get("typed_early_fee")),
        },
        lender_fees: input.get("lender_fees"),
    }
}

fn prepayment_view(found: &Prepayment) -> Value {
    let kept: Vec<_> = found
        .payments
        .iter()
        .filter(|p| (found.after..=found.after + 2).contains(&p.number))
        .collect();
    with(
        found,
        json!({
            "is_settled": found.is_settled(),
            "owed_after": found.owed_after(),
            "interest": found.interest(),
            "insurance": found.insurance(),
            "net_gain": found.net_gain(),
            "payments": kept,
            "last_payment": found.payments.last(),
        }),
    )
}

#[test]
fn early_repayments() {
    check("loan/legal_early_fee", |i| {
        result(
            prepayment::legal_early_fee(
                &i.get("parameters"),
                kind(&i, "is_mortgage"),
                &EarlyFeeBase {
                    repaid: i.get("repaid"),
                    owed: i.get("owed"),
                    rate: i.get("rate"),
                    months_left: i.get("months_left"),
                    saved_interest: i.get("saved_interest"),
                },
            )
            .map(|fee| json!(fee)),
        )
    });
    check("loan/refunded_fees", |i| {
        Ok(prepayment::refunded_fees(
            i.get("lender_fees"),
            i.get("months"),
            i.get("after"),
        ))
    });
    check("loan/prepay", |i| {
        let request: LoanRequest = i.get("request");
        let asked = prepayment_request(&i.0["asked"]);
        result(
            simulate(&request)
                .and_then(|loan| prepay(&request, &loan, &asked, &i.get("parameters")))
                .map(|found| prepayment_view(&found)),
        )
    });
}

#[test]
fn debt_ratios() {
    check("loan/debt_ratio", |i| {
        let request: LoanRequest = i.get("request");
        let asked = Input(&i.0["asked"]);
        let asked = pecule::domain::loan::debt_ratio::DebtRatioRequest {
            income: asked.get("income"),
            other_loans: asked.get("other_loans"),
            rents: asked.get("rents"),
            rent_share_counted: asked.get("rent_share_counted"),
            kind: kind(&asked, "is_mortgage"),
        };
        result(
            simulate(&request)
                .and_then(|loan| debt_ratio(&request, &loan, &asked, &i.get("parameters")))
                .map(|found| {
                    // The reference puts the benchmark beside the other fields.
                    let benchmark = found.benchmark.as_ref();
                    json!({
                        "counted_income": found.counted_income,
                        "costs": found.costs,
                        "ratio": found.ratio,
                        "ratio_max": benchmark.map(|b| b.ratio_max),
                        "monthly_payment_max": benchmark.map(|b| b.monthly_payment_max),
                        "principal_max": benchmark.map(|b| b.principal_max),
                        "months_max": benchmark.map(|b| b.months_max),
                        "is_too_long": benchmark.is_some_and(|b| b.is_too_long),
                        "is_above_benchmark": found.is_above_benchmark(),
                    })
                }),
        )
    });
}

#[test]
fn parameters() {
    check("loan/parameters_in_force", |i| {
        let years: BTreeMap<i32, YearValues> = i.get("years");
        Ok(LoanParameters::in_force(&years, i.get("current_year")))
    });
    let keys: Vec<_> = TaxParameter::ALL.iter().map(|p| p.key()).collect();
    assert_eq!(keys.len(), 67);
    assert_eq!(json!(TaxParameter::ALL), json!(keys));
    assert_eq!(legal_rules::REFUSABLE_PREPAYMENT_SHARE, dec!(0.1));
}

/// Draws without an extra library: same sequence on each run.
struct Draws(u64);

impl Draws {
    fn next(&mut self, below: i64) -> i64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        i64::try_from(self.0 >> 33).unwrap() % below
    }
}

/// Whatever the loan: it ends at zero, repays exactly what was borrowed, and the totals of the
/// years are those of the loan.
#[test]
fn a_loan_always_adds_up() {
    let mut draws = Draws(5);
    for _ in 0..400 {
        let principal = Decimal::new(draws.next(90_000_000) + 1, 2);
        let request = LoanRequest {
            question: Question::MonthlyPayment {
                principal,
                months: usize::try_from(draws.next(420)).unwrap() + 1,
            },
            rate: Decimal::new(draws.next(1500), 4),
            insurance: match draws.next(3) {
                0 => Insurance::Amount(Decimal::new(draws.next(9000), 2)),
                1 => Insurance::InitialCapital(Decimal::new(draws.next(90), 4)),
                _ => Insurance::RemainingCapital(Decimal::new(draws.next(90), 4)),
            },
            is_insurance_required: true,
            fees: Decimal::ZERO,
            first_payment_on: None,
            is_running: true,
        };
        let loan = simulate(&request).unwrap();
        assert_eq!(
            loan.last_payment().unwrap().remaining_capital,
            Decimal::ZERO
        );
        let repaid = |payments: &[Payment]| payments.iter().map(|p| p.principal).sum::<Decimal>();
        assert_eq!(repaid(&loan.payments), principal);
        let years = schedule::by_year(&loan.payments);
        assert_eq!(
            years.iter().map(|y| y.total()).sum::<Decimal>(),
            principal + loan.total_cost()
        );

        if loan.months() < 2 {
            continue;
        }
        let asked = PrepaymentRequest {
            amount: Decimal::new(draws.next(9_000_000) + 1, 2),
            after: Some(usize::try_from(draws.next(9999)).unwrap() % (loan.months() - 1) + 1),
            keep: if draws.next(2) == 0 {
                Keep::Duration
            } else {
                Keep::MonthlyPayment
            },
            kind: LoanKind::Mortgage,
            early_fee: EarlyFee::None,
            lender_fees: Decimal::ZERO,
        };
        let after = prepay(&request, &loan, &asked, &LoanParameters::default()).unwrap();
        assert_eq!(repaid(&after.payments) + after.amount, principal);
        assert_eq!(
            after.saved_interest,
            total_interest(&loan.payments) - total_interest(&after.payments)
        );
        assert_eq!(
            after.saved_insurance,
            total_insurance(&loan.payments) - total_insurance(&after.payments)
        );
    }
}

/// At 0 % the exact answer is known: 2,111.70 a month for 240 months.
#[test]
fn a_loan_without_interest_is_exact() {
    let amount = |payment, months, insurance| {
        schedule::borrowable_amount(payment, Decimal::ZERO, months, insurance).unwrap()
    };
    assert_eq!(
        amount(dec!(2111.70), 240, Insurance::default()),
        dec!(506808)
    );
    // The recorded case has one euro less, because of its rounding.
    let insurance = Insurance::InitialCapital(dec!(0.0012));
    assert_eq!(amount(dec!(3671.04), 240, insurance), dec!(860400));
}
