//! Two or three saved loans side by side.

use axum::{
    extract::{Query, State},
    response::Response,
};

use rust_decimal::Decimal;

use super::{parameters, simulate_scenario, subject};
use crate::{
    simulators::loan::Simulation,
    state::AppState,
    web::{
        error::AppError,
        form::Fields,
        page::Page,
        simulator::scenarios::{
            self, Best, Cell, Column, Comparison, Notice, Row, Section, best_values,
        },
    },
};

const NOTHING: &str = "\u{2014}";

/// What to know before reading the figures of a scenario.
pub fn notices(page: &Page, simulation: Option<&Simulation>) -> Vec<Notice> {
    let Some(simulation) = simulation else {
        return vec![Notice::mistake(page.t("loan.list.not_calculated"))];
    };
    let missing = |key: &str, message: &str| Notice::warning(page.with(key, "reason", message));
    let mut notices = Vec::new();
    if let Some(Err(message)) = &simulation.prepayment {
        notices.push(missing("loan.list.no_prepayment", message));
    }
    if let Some(Err(message)) = &simulation.debt_ratio {
        notices.push(missing("loan.list.no_debt_ratio", message));
    }
    notices
}

fn apr(page: &Page, simulation: &Simulation) -> String {
    // A loan already running has none.
    let Some(apr) = simulation.loan.apr else {
        return NOTHING.to_owned();
    };
    let rate = page.percent(apr * Decimal::ONE_HUNDRED, 2);
    if simulation.has_insurance_outside_apr() {
        page.with("loan.compare.apr_without_insurance", "rate", rate)
    } else {
        rate
    }
}

fn debt_ratio(page: &Page, simulation: &Simulation) -> String {
    let Some(ratio) = simulation.done_debt_ratio() else {
        return NOTHING.to_owned();
    };
    let share = page.share(ratio.ratio);
    match &ratio.benchmark {
        Some(benchmark) if ratio.is_above_benchmark() => page.lang.text_with(
            "loan.compare.above_benchmark",
            &[
                ("ratio", &share),
                ("benchmark", &page.rate(benchmark.ratio_max)),
            ],
        ),
        _ => share,
    }
}

type Figure = fn(&Page, &Simulation) -> String;

const COST: &str = "loan.compare.total_cost";
const ROWS: [(&str, Figure); 7] = [
    ("loan.compare.principal", |page, simulation| {
        page.money(simulation.loan.principal)
    }),
    ("loan.compare.monthly_payment", |page, simulation| {
        page.money(simulation.loan.total_monthly_payment())
    }),
    ("loan.compare.duration", |page, simulation| {
        page.duration(simulation.loan.months())
    }),
    (COST, |page, simulation| {
        page.money(simulation.loan.total_cost())
    }),
    ("loan.compare.apr", apr),
    ("loan.compare.debt_ratio", debt_ratio),
    ("loan.compare.prepayment_gain", |page, simulation| {
        let done = simulation.done_prepayment();
        done.map_or_else(
            || NOTHING.to_owned(),
            |(_, prepayment)| page.money(prepayment.net_gain()),
        )
    }),
];

pub async fn show(
    State(state): State<AppState>,
    page: Page,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let title = page.t("loan.compare.title");
    let chosen = match scenarios::chosen(&state, &page, &query).await? {
        Ok(chosen) => chosen,
        Err(reason) => return scenarios::cannot_compare(page, title, reason),
    };
    let parameters = parameters(&state).await?;
    let simulations: Vec<_> = chosen
        .iter()
        .map(|scenario| simulate_scenario(&page, scenario, &parameters))
        .collect();
    let mut principals = simulations.iter().flatten().map(|s| s.loan.principal);
    let first = principals.next();
    // The lowest cost says something only between loans of the same amount.
    let are_different = principals.any(|principal| Some(principal) != first);
    let rows = ROWS
        .iter()
        .map(|(key, figure)| {
            let is_cost = *key == COST;
            let costs: Vec<_> = simulations
                .iter()
                .map(|simulation| {
                    let loan = &simulation.as_ref()?.loan;
                    (is_cost && !are_different).then(|| loan.total_cost())
                })
                .collect();
            let cells = simulations.iter().zip(best_values(&costs, Best::Lowest));
            Row {
                label: page.t(key),
                class: if is_cost { "fw-semibold" } else { "" },
                cells: cells
                    .map(|(simulation, is_best)| Cell {
                        text: simulation
                            .as_ref()
                            .map_or_else(|| NOTHING.to_owned(), |done| figure(&page, done)),
                        is_best,
                    })
                    .collect(),
            }
        })
        .collect();
    let columns = chosen
        .into_iter()
        .zip(&simulations)
        .map(|(scenario, simulation)| Column {
            subject: subject(&page, &scenario),
            notices: notices(&page, simulation.as_ref()),
            scenario,
        })
        .collect();
    let mut caution = page.t("loan.compare.caution");
    if !are_different {
        caution = format!("{caution} {}", page.t("loan.compare.lowest_is_marked"));
    }
    let comparison = Comparison {
        title,
        caution,
        emphasis: if are_different {
            page.t("loan.compare.different_amounts")
        } else {
            String::new()
        },
        after_emphasis: String::new(),
        best: page.t("loan.compare.lowest_cost"),
        columns,
        sections: vec![Section {
            title: String::new(),
            rows,
        }],
    };
    scenarios::compare(page, comparison)
}
