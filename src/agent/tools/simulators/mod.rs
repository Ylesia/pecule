//! The scenarios of the three simulators, calculated again at each call as on their pages: a
//! scenario only keeps its inputs.

mod income_tax;
mod loan;
mod rental;

use serde_json::{Map, Value, json};

use super::{Call, ToolError, json::sentence, refuse};
use crate::{
    db::scenarios::{self, Scenario},
    modules::Module,
    simulators::{Failure, fields::Kind, form::Form, parameter_names},
    web::page::Page,
};

const SCENARIO_SOURCE: &str = "scenarios";

/// What one simulator adds to the common part.
struct Calculated {
    /// Null in it when nothing could be calculated.
    summary: Value,
    state: Value,
    /// Only for one scenario, not for the list.
    detail: Option<Detail>,
}

struct Detail {
    inputs: Vec<Value>,
    results: Value,
}

fn merge(mut into: Map<String, Value>, more: Value) -> Map<String, Value> {
    if let Value::Object(more) = more {
        into.extend(more);
    }
    into
}

fn head(call: &Call<'_>, scenario: &Scenario) -> Value {
    let author = |name: &Option<String>| name.as_ref().map(|name| name.to_lowercase());
    json!({
        "number": scenario.id,
        "name": scenario.name,
        "created_by": author(&scenario.created_by),
        "created_at": call.time(scenario.created_at),
        "updated_by": author(&scenario.updated_by),
        "updated_at": call.time(scenario.updated_at),
    })
}

/// Calculated, or what prevents it.
fn state(page: &Page, failure: Option<&Failure>) -> Value {
    match failure {
        None => json!({"state": "calculated"}),
        Some(Failure::MissingParameters(missing)) => json!({
            "state": "missing_tax_parameters",
            "year_without_parameters": missing.year,
            "missing_parameters": parameter_names(page.lang, &missing.missing),
        }),
        Some(Failure::Mistakes(mistakes)) => {
            let mistake = |(label, message): &(String, String)| {
                json!({
                    "field": super::json::filled(&sentence(label)),
                    "message": sentence(message),
                })
            };
            json!({
                "state": "inputs_to_correct",
                "mistakes": mistakes.iter().map(mistake).collect::<Vec<_>>(),
            })
        }
    }
}

/// One field of the page, with its saved value.
fn input(page: &Page, form: &Form, name: &str) -> Option<Value> {
    let field = form.field(name)?;
    let typed = form.typed(name);
    let value: Value = match field.kind {
        Kind::Flag => (!typed.is_empty()).into(),
        _ if typed.is_empty() => Value::Null,
        // Typed "3,6" in French, always "3.6" here.
        _ if field.is_number() => typed.replace(',', ".").into(),
        _ => typed.into(),
    };
    let mut row = json!({"field": name, "label": sentence(&form.label(field)), "value": value});
    if let Some(unit) = field.unit {
        row["unit"] = sentence(&page.t(unit)).into();
    }
    let mut options = form.options(field).into_iter();
    if let Some((_, label)) = options.find(|(value, _)| value == typed && !typed.is_empty()) {
        row["choice"] = sentence(&label).into();
    }
    Some(row)
}

/// A section of the page. None when the choices made leave nothing in it.
fn section<S: AsRef<str>>(
    page: &Page,
    form: &Form,
    title: &str,
    names: impl IntoIterator<Item = S>,
) -> Option<Value> {
    let is_shown = |name: &S| {
        let field = form.field(name.as_ref());
        field.is_some_and(|field| form.is_shown(field))
    };
    let names = names.into_iter().filter(is_shown);
    let fields = names.filter_map(|name| input(page, form, name.as_ref()));
    let fields: Vec<_> = fields.collect();
    (!fields.is_empty()).then(|| json!({"title": sentence(title), "fields": fields}))
}

fn modules(enabled: &[Module]) -> Value {
    let modules: Vec<_> = enabled.iter().map(|module| module.code()).collect();
    json!({"modules": modules, "help": "Call this tool again with a module."})
}

/// The scenarios, each with its figures. What they share is read once.
async fn calculate(
    call: &Call<'_>,
    module: Module,
    scenarios: &[Scenario],
    is_detailed: bool,
) -> Result<Vec<Calculated>, ToolError> {
    match module {
        Module::Rental => rental::calculate(call, scenarios, is_detailed).await,
        Module::IncomeTax => income_tax::calculate(call, scenarios, is_detailed).await,
        Module::Loan => loan::calculate(call, scenarios, is_detailed).await,
        Module::Wealth | Module::Budget => Ok(Vec::new()),
    }
}

pub async fn list(call: &Call<'_>) -> Result<Value, ToolError> {
    let enabled = call.enabled_simulators();
    let Some(module) = call.arguments.module(&enabled)? else {
        return Ok(modules(&enabled));
    };
    let scenarios = scenarios::without_accounts(call.db, module, None).await?;
    let calculated = calculate(call, module, &scenarios, false).await?;
    let rows = scenarios
        .iter()
        .zip(calculated)
        .map(|(scenario, calculated)| {
            let row = merge(Map::new(), head(call, scenario));
            merge(merge(row, calculated.state), calculated.summary)
        });
    Ok(json!({
        "module": module.code(),
        "currency": "EUR",
        "scenarios": rows.collect::<Vec<_>>(),
    }))
}

pub async fn one(call: &Call<'_>) -> Result<Value, ToolError> {
    let enabled = call.enabled_simulators();
    let Some(module) = call.arguments.module(&enabled)? else {
        return Ok(modules(&enabled));
    };
    let id = call.arguments.number("id", SCENARIO_SOURCE)?;
    let scenarios = scenarios::without_accounts(call.db, module, Some(id)).await?;
    let calculated = calculate(call, module, &scenarios, true).await?;
    let Some((scenario, calculated)) = scenarios.iter().zip(calculated).next() else {
        return refuse(format!(
            "There is no scenario no. {id} in {}. The numbers are in the tool {SCENARIO_SOURCE}.",
            module.code()
        ));
    };
    let row = merge(Map::new(), head(call, scenario));
    let row = merge(merge(row, calculated.state), calculated.summary);
    let detail = calculated.detail.map(|detail| {
        json!({
            "module": module.code(),
            "currency": "EUR",
            "inputs": detail.inputs,
            "results": detail.results,
        })
    });
    Ok(Value::Object(merge(row, detail.unwrap_or_default())))
}
