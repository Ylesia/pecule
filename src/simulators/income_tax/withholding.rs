//! Withholding rates: the few fields of the page and a saved scenario, read again, give the
//! rates. Nothing is saved, and the scenario is only read. All goes through the same
//! calculation as the income tax page.

use super::{
    FILING, IncomeTaxForm, Known, PARTNERS, SCENARIO, Simulation, TYPED, YEAR, example,
    partner_field, simulate_form,
};
use crate::{
    domain::{
        income_tax::withholding::{
            NotACouple, SingleWithholding, WithholdingComparison, WithholdingRates,
            compare_withholding, single_withholding, withholding_rates,
        },
        rental::{Letting, Regime},
    },
    i18n::Lang,
    simulators::{Failure, form::Inputs},
};

pub const DECLARED_BY: &str = "declared_by";
pub const BOTH: &str = "both";
/// Of each partner.
pub const FIELDS: [&str; 4] = [
    "taxable_salary",
    "work_expenses_mode",
    "actual_work_expenses",
    "other_income",
];

/// The only fields taken from the browser. All the others come from the scenario.
fn is_of_the_page(name: &str) -> bool {
    let is_of_partner = |rank| {
        FIELDS
            .iter()
            .any(|field| name == partner_field(rank, field))
    };
    [YEAR, FILING, "children"].contains(&name) || (0..PARTNERS.len()).any(is_of_partner)
}

pub enum Rates {
    Couple(Box<(WithholdingRates, WithholdingComparison)>),
    Single(SingleWithholding),
}

pub struct Withholding {
    pub form: IncomeTaxForm,
    /// A furnished letting: the page asks who declares it.
    pub is_furnished: bool,
    /// Place of a partner. None: half each.
    pub declared_by: Option<usize>,
    /// The scenario has more children under 6 than there are children on the page.
    pub has_ignored_childcare: bool,
    pub result: Result<(Simulation, Rates), Failure>,
}

/// This year when it has brackets, otherwise the latest year that has some. Without any, the
/// page says what is missing.
fn year_shown(known: &Known) -> i32 {
    let current = known.current_year();
    let latest = known.years.iter().map(|(year, _)| *year).max();
    latest
        .filter(|_| !known.has_year(current))
        .unwrap_or(current)
}

fn is_furnished(inputs: &Inputs) -> bool {
    let input = |name: &str| inputs.get(name).map_or("", String::as_str);
    let regime = match input("rental_mode") {
        TYPED => input("rental_regime"),
        SCENARIO => input("rental_scenario_regime"),
        _ => "",
    };
    Regime::from_code(regime).is_some_and(|regime| regime.letting() == Letting::Furnished)
}

/// A small number, 0 for anything else: the form says what is wrong with it.
fn small_number(text: &str) -> u32 {
    let is_small = text.len() < 5 && text.bytes().all(|byte| byte.is_ascii_digit());
    is_small.then(|| text.parse().ok()).flatten().unwrap_or(0)
}

/// `typed`: fields sent by the page. None when it opens.
pub fn calculate(
    lang: Lang,
    scenario: Option<&Inputs>,
    typed: Option<&dyn Fn(&str) -> String>,
    known: &Known,
) -> Withholding {
    let mut inputs = scenario
        .cloned()
        .unwrap_or_else(|| example(year_shown(known)));
    // Fewer children on the page than children cared for in the scenario: that field is not
    // here, so its mistake could not be corrected.
    let children = match typed {
        Some(typed) => typed("children"),
        None => inputs.get("children").cloned().unwrap_or_default(),
    };
    let children = small_number(&children);
    let young = inputs.get("children_under_6").map_or("", String::as_str);
    let has_ignored_childcare = small_number(young) > children;
    if has_ignored_childcare {
        inputs.insert("children_under_6".to_owned(), children.to_string());
    }
    let (form, declared_by) = match typed {
        None => (IncomeTaxForm::saved(lang, &inputs, known), None),
        Some(typed) => {
            let get = |name: &str| {
                if is_of_the_page(name) {
                    typed(name)
                } else {
                    inputs.get(name).cloned().unwrap_or_default()
                }
            };
            let declared_by = typed(DECLARED_BY);
            (
                IncomeTaxForm::typed(lang, &get, known),
                PARTNERS.iter().position(|partner| *partner == declared_by),
            )
        }
    };
    let result = simulate_form(&form, known).map(|simulation| {
        let rental = simulation.rental.income.as_ref();
        let (result, parameters) = (simulation.result(), &simulation.parameters);
        let rates = match withholding_rates(result, rental, declared_by, parameters) {
            Ok(rates) => {
                let comparison = compare_withholding(&rates, result);
                Rates::Couple(Box::new((rates, comparison)))
            }
            Err(NotACouple) => Rates::Single(single_withholding(result, rental)),
        };
        (simulation, rates)
    });
    Withholding {
        is_furnished: is_furnished(&inputs),
        form,
        declared_by,
        has_ignored_childcare,
        result,
    }
}
