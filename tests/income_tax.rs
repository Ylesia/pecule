#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Income tax calculations against the recorded values of `tests/golden`.

mod golden_support;

use std::collections::BTreeMap;

use golden_support::{Input, assert_all_checked, check, with};
use pecule::domain::{
    income_tax::{
        benefits::{self, Benefits, Childcare, TaxWithBenefits, compute_with_benefits},
        brackets::{self, bracket_tax, household_shares},
        household::{self, Filer, FilerIncome, Filers, Household},
        parameters::{IncomeTaxParameters, default_year},
        rental_income::{self, RentalIncome},
        tax::{self, IncomeTax},
        to_euro,
        withholding::{self, WithholdingRates, withholding_rates},
    },
    tax_parameters::YearValues,
};
use rust_decimal::{Decimal, dec};
use serde_json::{Value, json};

#[test]
fn every_recorded_function_is_checked() {
    assert_all_checked("income_tax", include_str!("income_tax.rs"));
}

fn parameters(input: &Input) -> IncomeTaxParameters {
    input.get("parameters")
}

#[test]
fn salaries_and_deductions() {
    check("income_tax/to_euro", |i| Ok(to_euro(i.get("amount"))));
    check("income_tax/flat_work_expenses", |i| {
        Ok(household::flat_work_expenses(
            i.get("salary"),
            &parameters(&i),
        ))
    });
    check("income_tax/filer_income", |i| {
        Ok(household::filer_income(
            &i.get::<Filer>("filer"),
            &parameters(&i),
        ))
    });
    check("income_tax/total_deductions", |i| {
        Ok(household::total_deductions(&i.get("household")))
    });
    check("income_tax/capital_under_brackets", |i| {
        Ok(household::capital_under_brackets(
            &i.get("household"),
            &parameters(&i),
        ))
    });
    check("income_tax/increase_as_salary", |i| {
        Ok(household::increase_as_salary(
            i.get("increase"),
            &i.get::<Vec<FilerIncome>>("filers"),
            &parameters(&i),
        ))
    });
}

#[test]
fn brackets_and_family() {
    check("income_tax/household_shares", |i| {
        Ok(household_shares(i.get("adults"), i.get("children")))
    });
    check("income_tax/bracket_tax", |i| {
        Ok(bracket_tax(
            i.get("income"),
            i.get("shares"),
            &parameters(&i),
        ))
    });
    check("income_tax/marginal_rate", |i| {
        Ok(brackets::marginal_rate(
            i.get("income"),
            i.get("shares"),
            &parameters(&i),
        ))
    });
    check("income_tax/family_quotient", |i| {
        Ok(brackets::family_quotient(
            i.get("income"),
            i.get("adults"),
            i.get("children"),
            &parameters(&i),
        ))
    });
    check("income_tax/quotient_by_shares", |i| {
        Ok(brackets::quotient_by_shares(
            i.get("income"),
            i.get("adult_shares"),
            i.get("shares"),
            &parameters(&i),
        ))
    });
    check("income_tax/low_tax_relief", |i| {
        Ok(brackets::low_tax_relief(
            i.get("gross_tax"),
            i.get("adults"),
            &parameters(&i),
        ))
    });
    check("income_tax/cap_crossing", |i| {
        Ok(brackets::cap_crossing(
            i.get("adult_shares"),
            i.get("shares"),
            &parameters(&i),
        ))
    });
    check("income_tax/bracket_table", |i| {
        let table = brackets::bracket_table(
            i.get("income"),
            i.get("adults"),
            i.get("children"),
            &parameters(&i),
        );
        let more = json!({
            "is_reached": table.reached().map(|row| row.rate),
            "next": table.next(),
            "room_left": table.room_left(),
            "skipped": table.rows.iter().map(|row| row.is_skipped()).collect::<Vec<_>>(),
        });
        Ok(with(&table, more))
    });
}

fn tax_view(result: &IncomeTax) -> Value {
    with(
        result,
        json!({
            "marginal_rate": result.marginal_rate(),
            "tax_before_credits": result.tax_before_credits(),
            "rounded_net_tax": result.rounded_net_tax(),
            "rounded_total": result.rounded_total(),
            "rounded_balance": result.rounded_balance(),
        }),
    )
}

#[test]
fn whole_tax() {
    check("income_tax/apply_collection_thresholds", |i| {
        Ok(tax::apply_collection_thresholds(
            i.get("before_credits"),
            i.get("after_credits"),
            &parameters(&i),
        ))
    });
    check("income_tax/compute_tax", |i| {
        let household: Household = i.try_get("household")?;
        Ok(tax_view(&tax::compute_tax(&household, &parameters(&i))))
    });
}

#[test]
fn limits_of_the_benefits() {
    check("income_tax/home_help_cap", |i| {
        Ok(benefits::home_help_cap(
            i.get("children"),
            i.get("people_over_65"),
            i.get("is_first_year"),
            &parameters(&i),
        ))
    });
    check("income_tax/home_help_credit", |i| {
        Ok(benefits::home_help_credit(
            i.get("expenses"),
            i.get("subsidies"),
            i.get("cap"),
            &parameters(&i),
        ))
    });
    check("income_tax/childcare_credit", |i| {
        Ok(benefits::childcare_credit(
            &i.get::<Vec<Childcare>>("children"),
            &parameters(&i),
        ))
    });
    check("income_tax/donation_reduction", |i| {
        Ok(benefits::donation_reduction(
            i.get("donations"),
            i.get("aid_donations"),
            i.get("taxable_income"),
            &parameters(&i),
        ))
    });
    check("income_tax/union_dues_credit", |i| {
        Ok(benefits::union_dues_credit(
            i.get("dues"),
            &i.get("income"),
            &parameters(&i),
        ))
    });
    check("income_tax/per_cap", |i| {
        Ok(benefits::per_cap(
            &i.get("income"),
            i.get("from_notice"),
            &parameters(&i),
        ))
    });
    check("income_tax/deductible_per", |i| {
        let paid: Vec<Decimal> = i.get("paid");
        let contributions: Vec<_> = paid
            .into_iter()
            .zip(i.get::<Vec<Decimal>>("caps"))
            .collect();
        Ok(benefits::deductible_per(&contributions, i.get("is_shared")))
    });
    check("income_tax/deductible_support", |i| {
        Ok(benefits::deductible_support(
            i.get("support"),
            &parameters(&i),
        ))
    });
    check("income_tax/cap_tax_breaks", |i| {
        let found =
            benefits::cap_tax_breaks(i.get("reductions"), i.get("credits"), &parameters(&i));
        Ok([found.reductions, found.credits, found.lost])
    });
    check("income_tax/without", |i| {
        Ok(benefits::without(
            &i.get("benefits"),
            i.get("kind"),
            i.get("filer"),
        ))
    });
}

fn with_benefits_view(found: &TaxWithBenefits) -> Value {
    let mut view = with(
        found,
        json!({
            "result": tax_view(&found.result),
            "benefit_lines": found.lines,
            "capital": found.capital.as_ref().map(|choice| json!({
                "flat": tax_view(&choice.flat),
                "brackets": tax_view(&choice.brackets),
                "are_brackets_better": choice.are_brackets_better(),
            })),
        }),
    );
    view.as_object_mut().unwrap().remove("lines");
    view
}

#[test]
fn tax_with_benefits() {
    check("income_tax/compute_with_benefits", |i| {
        let found = compute_with_benefits(&i.get("household"), &i.get("benefits"), &parameters(&i));
        Ok(with_benefits_view(&found))
    });
}

fn rental_view(rental: &RentalIncome) -> Value {
    with(rental, json!({"taxable": rental.taxable()}))
}

#[test]
fn lettings() {
    check("income_tax/typed_rental_income", |i| {
        Ok(rental_view(&rental_income::typed_rental_income(
            i.get("typed"),
            &i.get("parameters"),
        )))
    });
    check("income_tax/imported_rental_income", |i| {
        Ok(rental_view(&rental_income::imported_rental_income(
            i.get("regime"),
            i.get("revenue"),
            i.get("base"),
            i.get("deficit_on_income"),
            &i.get("parameters"),
        )))
    });
    check("income_tax/add_rental", |i| {
        Ok(rental_income::add_rental(
            &i.get("household"),
            &i.get("rental"),
        ))
    });
    check("income_tax/rental_cost", |i| {
        let household: Household = i.get("household");
        let typed: Benefits = i.get("benefits");
        let parameters = parameters(&i);
        let whole = rental_income::add_rental(&household, &i.get("rental"));
        let whole = compute_with_benefits(&whole, &typed, &parameters);
        Ok(rental_income::rental_cost(
            &household,
            &typed,
            &whole.result,
            &parameters,
        ))
    });
}

fn rates(input: &Input) -> Result<(WithholdingRates, IncomeTax), String> {
    let parameters = parameters(input);
    let mut household: Household = input.get("household");
    let rental: Option<RentalIncome> = input.get("rental");
    if let Some(rental) = &rental {
        household = rental_income::add_rental(&household, rental);
    }
    let result = compute_with_benefits(&household, &input.get("benefits"), &parameters).result;
    let declared_by = input.get("declared_by");
    let rates = withholding_rates(&result, rental.as_ref(), declared_by, &parameters)
        .map_err(|error| error.to_string())?;
    Ok((rates, result))
}

#[test]
fn withholding() {
    check("income_tax/round_rate", |i| {
        Ok(withholding::round_rate(i.get("rate")))
    });
    check("income_tax/withholding_rates", |i| {
        let (rates, _) = rates(&i)?;
        Ok(with(&rates, json!({"reference": rates.reference()})))
    });
    check("income_tax/compare_withholding", |i| {
        let (rates, result) = rates(&i)?;
        Ok(withholding::compare_withholding(&rates, &result))
    });
}

#[test]
fn tax_parameters() {
    check("income_tax/load", |i| {
        let years: BTreeMap<i32, YearValues> = i.get("years");
        Ok(match IncomeTaxParameters::load(&years, i.get("year")) {
            Ok(found) => json!(found),
            Err(missing) => json!(missing),
        })
    });
    check("income_tax/default_year", |i| {
        Ok(default_year(&i.get::<Vec<(i32, bool)>>("years")))
    });
}

/// Invented values, close enough to real ones for the rules below to mean something.
fn invented() -> IncomeTaxParameters {
    let text = std::fs::read_to_string("tests/golden/income_tax/compute_tax.json").unwrap();
    let golden: Value = serde_json::from_str(&text).unwrap();
    serde_json::from_value(golden["cases"][1]["input"]["parameters"].clone()).unwrap()
}

/// The table of brackets gives the same tax as the family quotient, its parts add up to the
/// income, and one more euro never costs more than one euro.
#[test]
fn brackets_always_add_up() {
    let parameters = invented();
    for (adults, children) in [(1, 0), (1, 1), (1, 3), (2, 0), (2, 1), (2, 2), (2, 5)] {
        let mut previous = Decimal::ZERO;
        for step in 0..700 {
            let income = Decimal::from(step * 431);
            let table = brackets::bracket_table(income, adults, children, &parameters);
            let quotient = brackets::family_quotient(income, adults, children, &parameters);
            assert!(
                (table.total - quotient.gross_tax).abs() < dec!(0.000001),
                "{income}"
            );
            let spread: Decimal = table.rows.iter().map(|row| row.income).sum();
            assert_eq!(spread.round_dp(12), income);
            assert_eq!(table.reached().unwrap().rate, quotient.marginal_rate);
            assert!(quotient.gross_tax >= previous && quotient.gross_tax <= previous + dec!(431));
            previous = quotient.gross_tax;
        }
    }
}

/// What the tax is made of always adds up to the balance.
#[test]
fn the_balance_always_adds_up() {
    let parameters = invented();
    for step in 0..400 {
        let step = Decimal::from(step);
        let filer = |salary| Filer {
            taxable_salary: salary,
            capital_tax_withheld: dec!(11),
            ..Filer::default()
        };
        let household = Household {
            filers: Filers {
                first: filer(step * dec!(310.55)),
                second: Some(filer(step * dec!(97.13))),
            },
            children: 1,
            reductions: step,
            credits: step * dec!(1.5),
            withheld_tax: dec!(900),
            credit_advances: dec!(45),
            ..Household::default()
        };
        let result = tax::compute_tax(&household, &parameters);
        assert_eq!(
            result.balance,
            result.net_tax - dec!(900) - dec!(22) + dec!(45)
        );
        assert_eq!(
            result.tax_after_relief - result.tax_after_reductions + result.lost_reductions,
            household.reductions
        );
        assert!(result.is_waived || result.net_tax == result.tax_after_credits);
    }
}
