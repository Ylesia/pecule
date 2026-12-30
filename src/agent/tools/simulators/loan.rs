//! Loan: the figures of its page.

use serde_json::{Value, json};

use super::{Calculated, Detail, section, state};
use crate::{
    agent::tools::{
        Call, ToolError,
        json::{percent, rounded, sentence},
    },
    db::scenarios::Scenario,
    domain::loan::{debt_ratio::DebtRatio, schedule::Payment, schedule::by_year},
    simulators::{
        Failure,
        loan::{LoanForm, Simulation, load_parameters, simulate_form},
    },
    web::{
        loan::{
            DEBT_RATIO_FIELDS, INSURANCE_FIELDS, LOAN_FIELDS, PREPAYMENT_FIELDS, from_scenario,
            results::prepayment_view,
        },
        page::Page,
    },
};

pub async fn calculate(
    call: &Call<'_>,
    scenarios: &[Scenario],
    is_detailed: bool,
) -> Result<Vec<Calculated>, ToolError> {
    let page = call.page;
    let parameters = load_parameters(call.db, page.now.year()).await?;
    let calculated = scenarios.iter().map(|scenario| {
        let form = from_scenario(page.lang, scenario);
        let simulation = simulate_form(&form, &parameters).map_err(Failure::Mistakes);
        let loan = simulation.as_ref().ok().map(|done| &done.loan);
        Calculated {
            state: state(page, simulation.as_ref().err()),
            summary: json!({
                "kind": form.form.text("loan_kind"),
                "situation": form.form.text("situation"),
                "monthly_payment_with_insurance": rounded(
                    loan.map(|loan| loan.total_monthly_payment()),
                ),
                "total_cost_without_principal": rounded(loan.map(|loan| loan.total_cost())),
            }),
            detail: is_detailed.then(|| Detail {
                inputs: inputs(page, &form),
                results: match &simulation {
                    Ok(simulation) => results(page, &form, simulation),
                    Err(_) => Value::Null,
                },
            }),
        }
    });
    Ok(calculated.collect())
}

fn inputs(page: &Page, form: &LoanForm) -> Vec<Value> {
    let form = &form.form;
    let mut loan = vec!["situation"];
    for name in LOAN_FIELDS {
        loan.push(name);
        if name == "duration" {
            loan.push("duration_unit");
        }
    }
    let sections = [
        ("loan", loan.as_slice()),
        ("insurance", &INSURANCE_FIELDS),
        ("prepayment", &PREPAYMENT_FIELDS),
        ("debt_ratio", &DEBT_RATIO_FIELDS),
    ];
    let sections = sections.iter().filter_map(|(name, fields)| {
        section(
            page,
            form,
            &page.t(&format!("loan.section.{name}")),
            *fields,
        )
    });
    sections.collect()
}

/// An optional section that misses something.
fn incomplete(message: &str) -> Value {
    json!({"state": "inputs_to_complete", "message": sentence(message)})
}

fn prepayment(page: &Page, form: &LoanForm, simulation: &Simulation) -> Option<Value> {
    let done = match simulation.prepayment.as_ref()? {
        Ok((_, done)) => done,
        Err(message) => return Some(incomplete(message)),
    };
    let view = prepayment_view(page, form, simulation)?;
    Some(json!({
        "state": "calculated",
        "amount": rounded(done.amount),
        "is_limited_to_what_is_owed": done.is_capped,
        "after_payment": done.after,
        "date": done.date,
        "is_loan_settled": done.is_settled(),
        "net_gain": rounded(done.net_gain()),
        "months_saved": done.months_saved,
        "new_monthly_payment_without_insurance": rounded(done.new_monthly_payment),
        "saved_interest": rounded(done.saved_interest),
        "saved_insurance": rounded(done.saved_insurance),
        "refunded_fees": rounded(done.refunded_fees),
        "early_repayment_fee": rounded(done.early_fee),
        "owed_after": rounded(done.owed_after()),
        "can_be_refused_by_the_bank": view.can_be_refused,
        // The first amount of a current loan is not known.
        "could_be_refused_by_the_bank": view.could_be_refused,
        "has_unknown_refund_of_fees": view.has_unknown_fees,
    }))
}

fn debt_ratio(ratio: &DebtRatio) -> Value {
    // The usual limits of the banks only exist for a mortgage.
    let benchmark = ratio.benchmark.as_ref();
    json!({
        "state": "calculated",
        "ratio": percent(ratio.ratio),
        "counted_income": rounded(ratio.counted_income),
        "costs": rounded(ratio.costs),
        "limit_of_the_banks": percent(benchmark.map(|limit| limit.ratio_max)),
        "is_above_the_limit": benchmark.map(|_| ratio.is_above_benchmark()),
        "highest_monthly_payment": rounded(benchmark.map(|limit| limit.monthly_payment_max)),
        "highest_amount": rounded(benchmark.map(|limit| limit.principal_max)),
        "longest_duration_in_months": benchmark.map(|limit| limit.months_max),
        "is_too_long": benchmark.map(|limit| limit.is_too_long),
    })
}

fn results(page: &Page, form: &LoanForm, simulation: &Simulation) -> Value {
    let loan = &simulation.loan;
    let done = simulation.done_prepayment().map(|(_, done)| done);
    let payments = done.map_or(&loan.payments, |done| &done.payments);
    let years = by_year(payments);
    let years = years.iter().map(|year| {
        json!({
            "year": year.year,
            "monthly_payment_with_insurance_at_the_start": rounded(year.monthly_payment()),
            "interest": rounded(year.interest()),
            "principal": rounded(year.principal()),
            "insurance": rounded(year.insurance()),
            "remaining_capital": rounded(year.remaining_capital()),
        })
    });
    let ratio = simulation.debt_ratio.as_ref();
    json!({
        "amount": rounded(loan.principal),
        "duration_in_months": loan.months(),
        "requested_duration_in_months": loan.requested_months,
        "monthly_payment_without_insurance": rounded(loan.monthly_payment),
        "monthly_insurance": rounded(loan.monthly_insurance()),
        "is_insurance_falling": simulation.has_falling_insurance(),
        "monthly_payment_with_insurance": rounded(loan.total_monthly_payment()),
        "interest": rounded(loan.interest()),
        "insurance": rounded(loan.insurance()),
        "fees": if simulation.request.is_running { Value::Null } else { rounded(loan.fees) },
        "total_cost_without_principal": rounded(loan.total_cost()),
        "estimated_apr": percent(loan.apr),
        "is_insurance_in_the_apr": loan.apr.map(|_| !simulation.has_insurance_outside_apr()),
        "last_payment_without_insurance": rounded(
            loan.last_payment().map(Payment::without_insurance),
        ),
        "is_last_payment_odd": loan.has_odd_last_payment(),
        "prepayment": prepayment(page, form, simulation),
        "debt_ratio": ratio.map(|ratio| match ratio {
            Ok(ratio) => debt_ratio(ratio),
            Err(message) => incomplete(message),
        }),
        "schedule": {
            "includes_the_prepayment": done.is_some(),
            // Without the date of the first payment: years of the loan (1, 2...).
            "has_calendar_years": simulation.request.first_payment_on.is_some(),
            "years": years.collect::<Vec<_>>(),
        },
    })
}
