//! Income tax: the figures of its page.

use serde_json::{Value, json};

use super::{Calculated, Detail, section, state};
use crate::{
    agent::tools::{
        Call, ToolError,
        json::{exact, percent, rounded, sentence, sentences, whole},
    },
    db::scenarios::Scenario,
    domain::income_tax::brackets::bracket_table,
    modules::Module,
    simulators::income_tax::{
        CAPITAL_FIELDS, CHILDCARE_MAX, FILING, INCOME_FIELDS, IncomeTaxForm, Known,
        PARTNER_BENEFIT_FIELDS, RENTAL_AMOUNTS, RENTAL_MODE, RENTAL_SCENARIO, Simulation, YEAR,
        childcare_field, partner_field, simulate_form,
    },
    web::{
        income_tax::{
            results::alerts,
            steps::{benefit_name, losses},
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
    // With the rental module off, nothing is read from it.
    let is_rental_enabled = page.modules.is_enabled(Module::Rental);
    let mut db = call.db.acquire().await?;
    let known = Known::load(&mut db, page.lang, &page.now, is_rental_enabled).await?;
    let calculated = scenarios.iter().map(|scenario| {
        let form = IncomeTaxForm::saved(page.lang, &scenario.inputs, &known);
        let simulation = simulate_form(&form, &known);
        let done = simulation.as_ref().ok();
        Calculated {
            state: state(page, simulation.as_ref().err()),
            summary: json!({
                "income_year": form.year(),
                "total": exact(done.map(|done| done.result().rounded_total())),
                "balance": exact(done.map(|done| done.result().rounded_balance())),
            }),
            detail: is_detailed.then(|| Detail {
                inputs: inputs(page, &form),
                results: done
                    .map(|done| results(page, done, form.names()))
                    .unwrap_or_default(),
            }),
        }
    });
    Ok(calculated.collect())
}

/// Without the fields that the page hides: second partner, children in excess, other choices of
/// letting.
fn inputs(page: &Page, form: &IncomeTaxForm) -> Vec<Value> {
    let (names, is_couple) = (form.names(), form.filer_count() > 1);
    let form = &form.form;
    let title = |key: &str| page.t(&format!("income_tax.section.{key}"));
    let partners = |key: Option<&str>, fields: &[&str]| {
        let sections = names.iter().enumerate().map(|(rank, name)| {
            let title = key.map_or_else(|| name.clone(), |key| format!("{}: {name}", title(key)));
            section(
                page,
                form,
                &title,
                fields.iter().map(|field| partner_field(rank, field)),
            )
        });
        sections.collect::<Vec<_>>()
    };
    let of = |key: &str, fields: &[&str]| section(page, form, &title(key), fields);

    let mut sections = vec![section(
        page,
        form,
        &page.t("income_tax.title"),
        [YEAR, FILING],
    )];
    sections.extend(partners(None, &INCOME_FIELDS));
    sections.push(of(
        "household",
        &["children", "deductible_csg", "credit_advances"],
    ));
    sections.extend(partners(Some("capital"), &CAPITAL_FIELDS));
    sections.push(of(
        "home_help",
        &[
            "home_help_expenses",
            "home_help_subsidies",
            "people_over_65",
            "home_help_first_year",
        ],
    ));
    let children = form.whole::<usize>("children_under_6").unwrap_or_default();
    let costs = (1..=children.min(CHILDCARE_MAX))
        .flat_map(|child| ["expenses", "subsidies"].map(|name| childcare_field(child, name)));
    let childcare = std::iter::once("children_under_6".to_owned()).chain(costs);
    sections.push(section(page, form, &title("childcare"), childcare));
    sections.push(of("donations", &["donations", "aid_donations"]));
    sections.extend(partners(Some("benefits"), &PARTNER_BENEFIT_FIELDS));
    if is_couple {
        sections.push(of("couple_per", &["per_shared_cap"]));
    }
    sections.push(of(
        "others",
        &[
            "adult_child_support",
            "other_deductions",
            "other_reduction",
            "other_reduction_is_capped",
            "other_credit",
            "other_credit_is_capped",
        ],
    ));
    let mut rental = vec![RENTAL_MODE, "rental_regime"];
    rental.extend(RENTAL_AMOUNTS.iter().map(|(name, _)| *name));
    rental.extend([RENTAL_SCENARIO, "rental_scenario_regime"]);
    sections.push(of("rental", &rental));
    sections.into_iter().flatten().collect()
}

fn brackets(simulation: &Simulation) -> Vec<Value> {
    let table = bracket_table(
        simulation.result().taxable_income,
        simulation.household.filers.count(),
        simulation.household.children,
        &simulation.parameters,
    );
    let rows = table.rows.iter().filter(|row| !row.is_skipped());
    rows.map(|row| {
        json!({
            "rate": percent(row.rate),
            "from": whole(row.start),
            // Null: the highest bracket.
            "to": whole(row.end),
            "income_in_the_bracket": whole(row.income),
            "tax": rounded(row.tax),
            "is_bracket_of_the_household": row.is_reached,
        })
    })
    .collect()
}

/// None without a letting.
fn rental(simulation: &Simulation) -> Option<Value> {
    let rental = &simulation.rental;
    let effect = simulation.rental_effect();
    if effect.is_none() && rental.message.is_empty() {
        return None;
    }
    let import = rental.import.as_ref();
    let source = import.and_then(|import| {
        let values = import.values.as_ref()?;
        Some(json!({
            "number": values.scenario,
            "name": values.name,
            "regime": values.regime,
            "is_deleted": import.is_deleted,
        }))
    });
    let income = rental.income.as_ref();
    let cost = effect.as_ref().map(|effect| &effect.cost);
    Some(json!({
        "is_counted": effect.is_some(),
        "message": super::super::json::filled(&sentence(&rental.message)),
        "rental_scenario": source,
        "taxable_income": rounded(income.map(|income| income.base)),
        "deficit_on_other_income": rounded(income.map(|income| income.deficit_on_income)),
        "added_to_income_tax": exact(cost.map(|cost| cost.income_tax)),
        "added_to_social_contributions": exact(cost.map(|cost| cost.social_contributions)),
        "added_to_the_total": exact(cost.map(|cost| cost.total)),
    }))
}

fn results(page: &Page, simulation: &Simulation, names: &[String]) -> Value {
    let (result, tax) = (simulation.result(), &simulation.tax);
    let with_child = simulation.with_one_more_child().rounded_net_tax();
    let partners = names.iter().zip(&result.filers).map(|(name, filer)| {
        json!({
            "name": name,
            "salary": rounded(filer.salary),
            "work_expenses": rounded(filer.work_expenses),
            "has_actual_expenses": filer.has_actual_expenses,
            "other_income": rounded(filer.other_income),
            "net_income": rounded(filer.net),
        })
    });
    let benefits = tax.lines.iter().map(|line| {
        json!({
            "name": sentence(&benefit_name(page, line, names)),
            "typed": rounded(line.typed),
            "kept": rounded(line.kept),
            "tax_saving": rounded(line.saving),
        })
    });
    let capital = tax.capital.as_ref().map(|choice| {
        json!({
            "option_kept": if choice.are_brackets_better() { "brackets" } else { "flat_tax" },
            "tax_with_the_flat_tax": exact(choice.flat.rounded_net_tax()),
            "tax_with_the_brackets": exact(choice.brackets.rounded_net_tax()),
        })
    });
    let alerts = alerts(page, simulation, names);
    json!({
        "are_parameters_estimated": simulation.is_estimated,
        "partners": partners.collect::<Vec<_>>(),
        "total_income": rounded(result.total_income),
        "deductions": rounded(result.deductions),
        "taxable_income": exact(result.taxable_income),
        "shares": exact(result.quotient.shares),
        "is_gain_of_the_children_capped": result.quotient.is_capped,
        "brackets": brackets(simulation),
        "gross_tax": rounded(result.quotient.gross_tax),
        "low_tax_relief": rounded(result.low_tax_relief),
        "marginal_rate": percent(result.marginal_rate()),
        "average_rate": percent(result.average_rate),
        // To the euro, each rounded on its own: a gap of 1 euro is normal.
        "income_tax": exact(result.rounded_net_tax()),
        "social_contributions": whole(result.social_contributions),
        "total": exact(result.rounded_total()),
        "balance": exact(result.rounded_balance()),
        "benefits": benefits.collect::<Vec<_>>(),
        "lost_benefits": sentences(losses(page, simulation, names)),
        "rental": rental(simulation),
        "dividends_and_interest": capital,
        "with_one_more_child": {
            "income_tax": exact(with_child),
            "saving": exact(result.rounded_net_tax() - with_child),
        },
        "alerts": sentences(alerts.into_iter().map(|alert| alert.text)),
    })
}
