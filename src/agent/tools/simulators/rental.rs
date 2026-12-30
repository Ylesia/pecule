//! Rental: the figures of its page.

use serde_json::{Map, Value, json};

use super::{Calculated, Detail, section, state};
use crate::{
    agent::tools::{
        Call, ToolError,
        json::{percent, rounded},
    },
    db::scenarios::Scenario,
    domain::rental::{
        Letting, Regime,
        projection::{Financing, ProjectedYear, Projection, RegimeYear},
        sale::{Sale, SaleInRegime},
    },
    simulators::rental::{
        COMPONENTS, LOAN_COUNT, LOAN_FIELDS, PROPERTY_MODE, RentalForm, Simulation, loan_field,
        simulate_form,
    },
    web::{
        page::Page,
        rental::{Known, SECTIONS, results::is_shown},
    },
};

pub async fn calculate(
    call: &Call<'_>,
    scenarios: &[Scenario],
    is_detailed: bool,
) -> Result<Vec<Calculated>, ToolError> {
    let page = call.page;
    let known = Known::read(call.db, page.now.year()).await?;
    let calculated = scenarios.iter().map(|scenario| {
        let form = known.saved(page, scenario);
        let simulation = simulate_form(&form, known.parameters());
        let best = simulation.as_ref().ok().and_then(Simulation::best);
        let results = simulation
            .as_ref()
            .ok()
            .map(|simulation| results(page, simulation));
        Calculated {
            state: state(page, simulation.as_ref().err()),
            summary: json!({
                "notes": scenario.notes,
                "tax_year": form.year(),
                "best_regime": best.map(|best| best.regime),
                "monthly_cash_flow_after_tax": rounded(best.map(|best| best.cash_flow_after_tax)),
                "net_yield": rounded(best.and_then(|best| best.net_yield)),
            }),
            detail: is_detailed.then(|| Detail {
                inputs: inputs(page, &form),
                results: results.unwrap_or_default(),
            }),
        }
    });
    Ok(calculated.collect())
}

/// Sections of the chosen situation. A loan left empty is not there.
fn inputs(page: &Page, form: &RentalForm) -> Vec<Value> {
    let form = &form.form;
    let situation = page.t("rental.title");
    let mut sections = vec![section(page, form, &situation, [PROPERTY_MODE])];
    for (name, situation, _, fields) in &SECTIONS {
        if situation.is_some_and(|situation| !form.is(PROPERTY_MODE, situation)) {
            continue;
        }
        let title = page.t(&format!("rental.section.{name}"));
        if *name == "loans" {
            for number in 1..=LOAN_COUNT {
                let names = LOAN_FIELDS.map(|field| loan_field(number, field));
                let mut filled = names.iter().filter(|name| !name.ends_with("_kind"));
                if filled.any(|name| !form.typed(name).is_empty()) {
                    let title = page.with("rental.loans.name", "number", number.to_string());
                    sections.push(section(page, form, &title, names));
                }
            }
            continue;
        }
        let mut names = fields.to_vec();
        if *name == "depreciation" {
            names.extend(
                COMPONENTS
                    .iter()
                    .flat_map(|(_, share, _, years, _)| [*share, *years]),
            );
        }
        let mut shown = section(page, form, &title, names);
        let fields = shown
            .as_mut()
            .and_then(|section| section["fields"].as_array_mut());
        if form.is("agency_fee_mode", "percent")
            && let Some(fee) = fields.and_then(|fields| {
                fields
                    .iter_mut()
                    .find(|field| field["field"] == "agency_fee")
            })
        {
            fee["unit"] = page.t("rental.option.agency_fee.percent").into();
        }
        sections.push(shown);
    }
    sections.into_iter().flatten().collect()
}

fn financing(financing: &Financing, is_owned: bool) -> Value {
    let mut row = json!({
        "total_cost": rounded(financing.total_cost),
        "monthly_payment_without_insurance": rounded(financing.monthly_payment),
        "monthly_insurance": rounded(financing.monthly_insurance),
        "gross_yield": rounded(financing.gross_yield),
    });
    if is_owned {
        row["remaining_capital_at_the_start"] = rounded(financing.capital);
        row["gross_yield_on_purchase_price"] = rounded(financing.gross_yield_on_purchase_price);
        return row;
    }
    row["amount_borrowed"] = rounded(financing.capital);
    row["notary_fee"] = rounded(financing.notary_fee);
    row["agency_fee"] = rounded(financing.agency_fee);
    let years = financing.loan_years.iter().map(|year| {
        json!({
            "year_of_the_loan": year.year,
            "payments": year.payment_count,
            "interest": rounded(year.interest),
            "principal": rounded(year.principal),
            "remaining_capital": rounded(year.remaining_capital),
        })
    });
    row["yearly_schedule"] = years.collect();
    row
}

fn first_year(year: &RegimeYear) -> Value {
    json!({
        "regime": year.regime,
        "is_allowed": year.is_allowed(),
        "exceeded_ceiling": rounded(year.tax.exceeded_ceiling),
        "rents_received": rounded(year.rents),
        "recovered_charges_included": rounded(year.recovered_charges),
        "costs": rounded(year.costs),
        "interest_and_insurance": rounded(year.loan_costs()),
        "taxable_income": rounded(year.tax.base),
        "income_tax_and_social_contributions": rounded(year.gross_tax()),
        "tax_saving_on_other_income": rounded(year.tax_saving()),
        "monthly_cash_flow_before_tax": rounded(year.cash_flow_before_tax),
        "monthly_cash_flow_after_tax": rounded(year.cash_flow_after_tax),
        "monthly_savings_effort": rounded(year.savings_effort),
        "net_yield": rounded(year.net_yield),
        "after_tax_yield": rounded(year.after_tax_yield),
        "deficit_carried": rounded(year.tax.deficit_carried),
        "depreciation_carried": rounded(year.tax.depreciation_stock),
    })
}

/// 20 years by 4 regimes: what is rare is there only when it exists.
fn projected(year: &RegimeYear) -> Value {
    let mut row = json!({
        "rents": rounded(year.rents),
        "costs": rounded(year.costs),
        "interest": rounded(year.interest),
        "tax": rounded(year.total_tax),
        "monthly_cash_flow_after_tax": rounded(year.cash_flow_after_tax),
        "remaining_capital": rounded(year.remaining_capital),
    });
    if !year.is_allowed() {
        row["is_allowed"] = false.into();
    }
    for (name, amount) in [
        ("depreciation_above_cap", year.tax.depreciation_above_cap()),
        ("depreciation_lost", year.tax.depreciation_lost),
    ] {
        if is_shown(amount) {
            row[name] = rounded(amount);
        }
    }
    row
}

fn projection_year(year: &ProjectedYear, has_property_value: bool) -> Value {
    let regimes = year.regimes.values();
    let regimes = regimes.map(|regime| (regime.regime.code().to_owned(), projected(regime)));
    let mut row = json!({
        "year": year.calendar_year,
        "tax_parameters_of": year.parameters_year,
        "best_regime": year.best,
        "regimes": Map::from_iter(regimes),
    });
    if has_property_value {
        row["property_value"] = rounded(year.property_value);
    }
    row
}

fn existing_loans(page: &Page, simulation: &Simulation) -> Value {
    let loans = simulation.projection.loans.iter().map(|loan| {
        json!({
            "name": page.loan_name(loan),
            "monthly_payment_applied": rounded(loan.applied_monthly_payment),
            "monthly_payment_calculated": rounded(loan.computed_monthly_payment),
            // Typed minus calculated, when they are more than 1 euro apart.
            "gap_to_check": rounded(loan.gap),
        })
    });
    let years = simulation.loans_summary(page.now.year().into());
    let years = years.iter().map(|year| {
        json!({
            "year": year.year,
            "interest": rounded(year.interest),
            "principal": rounded(year.principal),
            "insurance": rounded(year.insurance),
            "remaining_capital": rounded(year.remaining_capital),
        })
    });
    json!({"loans": loans.collect::<Vec<_>>(), "by_year": years.collect::<Vec<_>>()})
}

fn sale_in_regime(sale: &SaleInRegime) -> Value {
    json!({
        "regime": sale.regime,
        "is_allowed": sale.is_allowed,
        "purchase_costs_counted": rounded(sale.purchase_price.costs),
        "works_counted": rounded(sale.purchase_price.works),
        "depreciation_added_back": rounded(sale.purchase_price.added_back),
        "gross_gain": rounded(sale.gross_gain),
        "income_tax_allowance": percent(sale.tax.income_tax_allowance),
        "social_contributions_allowance": percent(sale.tax.social_allowance),
        "tax_on_the_gain": rounded(sale.total_tax),
        "total_cash_flow_after_tax": rounded(sale.total_cash_flow),
        "remaining_capital": rounded(sale.remaining_capital),
        "net_gain": rounded(sale.net_gain),
        "invested_at_the_start": rounded(sale.invested),
        "net_enrichment": rounded(sale.net_enrichment),
        "irr": percent(sale.irr),
    })
}

fn sale(sale: &Sale) -> Value {
    let mut row = json!({
        "state": "calculated",
        "year": sale.year,
        "years_held": sale.years_held,
        "price": rounded(sale.price),
        "is_price_typed": sale.is_price_typed,
        "costs": rounded(sale.costs),
        "proceeds": rounded(sale.proceeds),
        "purchase_price": rounded(sale.purchase_price),
        "purchase_date": sale.purchase_date,
    });
    if sale.is_missing_parameters {
        row["state"] = "missing_tax_parameters".into();
        row["year_without_parameters"] = sale.parameters_year.into();
        return row;
    }
    row["best_regime"] = json!(sale.best);
    row["regimes"] = sale.regimes.values().map(sale_in_regime).collect();
    row
}

/// Null: nothing to say, or a check that was not asked for.
fn alerts(simulation: &Simulation) -> Value {
    let lmp = simulation
        .lmp_warning
        .as_ref()
        .map(|warning| json!({"threshold": rounded(warning.threshold), "year": warning.year}));
    let rent = simulation.rent_control.as_ref().map(|control| {
        json!({
            "is_compliant": control.is_compliant(),
            "rent": rounded(control.rent),
            "cap": rounded(control.cap),
            "excess_per_month": rounded(control.excess()),
        })
    });
    let energy = simulation.energy.as_ref().map(|notice| {
        json!({
            "class": notice.class,
            "letting_banned_from": notice.ban_year,
            "is_rent_frozen": notice.is_rent_frozen,
        })
    });
    json!({
        "lmp_threshold_exceeded": lmp,
        "rent_control_of_the_furnished_rent": rent,
        "energy_class": energy,
    })
}

fn alternative(projection: &Projection) -> Option<Value> {
    let first = projection.alternative.as_ref()?.first_year()?;
    let regimes = first.regimes.values().map(|year| {
        json!({
            "regime": year.regime,
            "tax": rounded(year.total_tax),
            "monthly_cash_flow_after_tax": rounded(year.cash_flow_after_tax),
        })
    });
    Some(json!({
        "marginal_tax_rate": percent(projection.alternative_marginal_tax_rate),
        "best_regime": first.best,
        "regimes": regimes.collect::<Vec<_>>(),
    }))
}

fn results(page: &Page, simulation: &Simulation) -> Value {
    let projection = &simulation.projection;
    let is_owned = simulation.is_owned;
    let lettings = projection.financing.iter().map(|(letting, detail)| {
        let name: &Letting = letting;
        (name.code().to_owned(), financing(detail, is_owned))
    });
    // A growth of zero says nothing: the page does not show the value either.
    let has_property_value = !simulation.property_growth.is_zero();
    let first = simulation.first_year();
    let best: Option<Regime> = first.and_then(|first| first.best);
    let regimes = first.iter().flat_map(|first| first.regimes.values());
    let years = projection.years.iter();
    json!({
        "purchase_and_loan": Map::from_iter(lettings),
        "first_year": {
            "year": simulation.year,
            "best_regime": best,
            "regimes": regimes.map(first_year).collect::<Vec<_>>(),
        },
        "projection": years
            .map(|year| projection_year(year, has_property_value))
            .collect::<Vec<_>>(),
        "existing_loans": is_owned.then(|| existing_loans(page, simulation)),
        "sale": projection.sale.as_ref().map(sale),
        "with_the_other_tax_rate": alternative(projection),
        "alerts": alerts(simulation),
    })
}
