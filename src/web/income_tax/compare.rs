//! Two or three income tax scenarios side by side.

use axum::{
    extract::{Query, State},
    response::Response,
};
use rust_decimal::Decimal;

use super::{
    load, notices, simulate_scenario,
    steps::{benefit_name, say},
    subject, year_of,
};
use crate::{
    domain::income_tax::{
        benefits::{BenefitLine, TaxWithBenefits},
        tax::IncomeTax,
        to_euro,
    },
    state::AppState,
    web::{
        error::AppError,
        form::Fields,
        page::Page,
        simulator::scenarios::{self, Best, Cell, Column, Comparison, Row, Section, best_values},
    },
};

const NOTHING: &str = "\u{2014}";

type Figure = fn(&Page, &IncomeTax) -> String;

const TOTAL: &str = "income_tax.main.total";
const INCOME_TAX: &str = "income_tax.compare.income_tax";
const ROWS: [(&str, Figure); 7] = [
    ("income_tax.compare.taxable_income", |page, result| {
        page.whole_money(result.taxable_income)
    }),
    ("income_tax.compare.shares", |page, result| {
        page.quantity(result.quotient.shares)
    }),
    (INCOME_TAX, |page, result| {
        page.whole_money(result.rounded_net_tax())
    }),
    ("income_tax.main.social", |page, result| {
        page.whole_money(to_euro(result.social_contributions))
    }),
    (TOTAL, |page, result| {
        page.whole_money(result.rounded_total())
    }),
    ("income_tax.compare.balance", balance),
    ("income_tax.main.marginal", |page, result| {
        page.percent(result.marginal_rate() * Decimal::ONE_HUNDRED, 0)
    }),
];

fn balance(page: &Page, result: &IncomeTax) -> String {
    let balance = result.rounded_balance();
    if balance.is_zero() {
        return page.t("income_tax.main.nothing_to_pay");
    }
    let key = if balance > Decimal::ZERO {
        "income_tax.compare.balance_to_pay"
    } else {
        "income_tax.compare.balance_to_receive"
    };
    say(page, key, [("amount", page.whole_money(balance.abs()))])
}

fn plain(text: Option<String>) -> Cell {
    Cell {
        text: text.unwrap_or_else(|| NOTHING.to_owned()),
        is_best: false,
    }
}

/// A scenario that cannot be calculated has only dashes, and is never the best one.
fn household_section(page: &Page, taxes: &[Option<&TaxWithBenefits>]) -> Section {
    let mut rows = Vec::new();
    for (key, figure) in ROWS {
        let is_total = key == TOTAL;
        let cells = taxes
            .iter()
            .map(|tax| plain(tax.map(|tax| figure(page, &tax.result))));
        let totals = taxes.iter().map(|tax| {
            tax.filter(|_| is_total)
                .map(|tax| tax.result.rounded_total())
        });
        let marks = best_values(&totals.collect::<Vec<_>>(), Best::Lowest);
        rows.push(Row {
            label: page.t(key),
            class: if is_total { "fw-semibold" } else { "" },
            cells: cells
                .zip(marks)
                .map(|(cell, is_best)| Cell { is_best, ..cell })
                .collect(),
        });
        // How dividends and interest are taxed, when there are some.
        if key == INCOME_TAX && taxes.iter().flatten().any(|tax| tax.capital.is_some()) {
            let option = |tax: &TaxWithBenefits| {
                let choice = tax.capital.as_ref()?;
                Some(page.t(if choice.are_brackets_better() {
                    "income_tax.compare.under_brackets"
                } else {
                    "income_tax.compare.under_flat_tax"
                }))
            };
            rows.push(Row {
                label: page.t("income_tax.compare.capital"),
                class: "",
                cells: taxes
                    .iter()
                    .map(|tax| plain(tax.and_then(option)))
                    .collect(),
            });
        }
    }
    Section {
        title: page.t("income_tax.compare.household_tax"),
        rows,
    }
}

/// One row per benefit used in at least one scenario.
fn savings_section(
    page: &Page,
    taxes: &[Option<&TaxWithBenefits>],
    names: &[String],
) -> Option<Section> {
    let key = |line: &BenefitLine| (line.kind, line.filer);
    let mut used: Vec<&BenefitLine> = Vec::new();
    for line in taxes.iter().flatten().flat_map(|tax| &tax.lines) {
        if !used.iter().any(|known| key(known) == key(line)) {
            used.push(line);
        }
    }
    let rows: Vec<_> = used
        .into_iter()
        .map(|line| {
            let saving = |tax: &TaxWithBenefits| {
                let mut lines = tax.lines.iter();
                let same = lines.find(|other| key(other) == key(line))?;
                Some(page.whole_money(same.saving))
            };
            Row {
                label: benefit_name(page, line, names),
                class: "",
                cells: taxes
                    .iter()
                    .map(|tax| plain(tax.and_then(saving)))
                    .collect(),
            }
        })
        .collect();
    (!rows.is_empty()).then(|| Section {
        title: page.t("income_tax.compare.savings"),
        rows,
    })
}

pub async fn show(
    State(state): State<AppState>,
    page: Page,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let title = page.t("scenario.compare.title");
    let chosen = match scenarios::chosen(&state, &page, &query).await? {
        Ok(chosen) => chosen,
        Err(reason) => return scenarios::cannot_compare(page, title, reason),
    };
    let known = load(&state, &page).await?;
    let simulations: Vec<_> = chosen
        .iter()
        .map(|scenario| simulate_scenario(&page, scenario, &known))
        .collect();
    let taxes = simulations.iter().map(|simulation| {
        let simulation = simulation.as_ref().ok();
        simulation.map(|simulation| &simulation.tax)
    });
    let taxes: Vec<_> = taxes.collect();
    let sections = std::iter::once(household_section(&page, &taxes))
        .chain(savings_section(&page, &taxes, &known.names))
        .collect();
    let mut years = chosen.iter().map(year_of);
    let first = years.next();
    let are_different = years.any(|year| Some(year) != first);
    let only_then = |key| {
        if are_different {
            page.t(key)
        } else {
            String::new()
        }
    };
    let columns = chosen.iter().zip(&simulations);
    let comparison = Comparison {
        title,
        caution: page.t("income_tax.compare.caution"),
        emphasis: only_then("income_tax.compare.different_years"),
        after_emphasis: only_then("income_tax.compare.because_of_brackets"),
        best: page.t("scenario.compare.best_value"),
        columns: columns
            .map(|(scenario, simulation)| Column {
                subject: subject(&page, scenario),
                notices: notices(&page, simulation),
                scenario: scenario.clone(),
            })
            .collect(),
        sections,
    };
    scenarios::compare(page, comparison)
}
