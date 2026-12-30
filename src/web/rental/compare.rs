//! Two or three saved scenarios side by side.

use axum::{
    extract::{Query, State},
    response::Response,
};
use rust_decimal::Decimal;

use super::{
    Known,
    results::{NOTHING, tax_rate, yield_rate},
    subject,
};
use crate::{
    domain::rental::{
        Letting, Regime, as_percentage,
        projection::{Financing, Projection, RegimeYear},
        sale::SaleInRegime,
    },
    simulators::rental::Simulation,
    state::AppState,
    web::{
        error::AppError,
        form::Fields,
        page::Page,
        simulator::scenarios::{
            self, Best, Cell, Column, Comparison, Row, Section, best_values, failure_notice,
        },
    },
};

/// Value to compare, and what is written.
type Shown = (Option<Decimal>, String);
type Write = fn(&Page, Decimal) -> String;

const MONEY: Write = |page, value| page.money(value);
const SIGNED: Write = |page, value| page.signed_money(value);
const RATE: Write = |page, value| yield_rate(page, Some(value));

fn text(text: String) -> Shown {
    (None, text)
}

fn number(page: &Page, value: Option<Decimal>, write: Write) -> Shown {
    match value {
        Some(value) => (Some(value), write(page, value)),
        None => text(NOTHING.to_owned()),
    }
}

/// The scenarios being compared. One that cannot be calculated has only dashes.
struct Table<'a> {
    page: &'a Page,
    simulations: Vec<Option<&'a Simulation>>,
}

impl Table<'_> {
    fn row(
        &self,
        label: String,
        class: &'static str,
        best: Option<Best>,
        show: impl Fn(&Simulation) -> Shown,
    ) -> Row {
        let shown: Vec<Shown> = self
            .simulations
            .iter()
            .map(|simulation| simulation.map_or_else(|| text(NOTHING.to_owned()), &show))
            .collect();
        let values: Vec<_> = shown.iter().map(|(value, _)| *value).collect();
        let marks = best.map_or_else(
            || vec![false; values.len()],
            |best| best_values(&values, best),
        );
        let cells = shown.into_iter().zip(marks);
        Row {
            label,
            class,
            cells: cells
                .map(|((_, text), is_best)| Cell { text, is_best })
                .collect(),
        }
    }

    fn label(&self, key: &str) -> String {
        self.page.t(&format!("rental.compare.{key}"))
    }

    fn section(&self, title: &str, rows: Vec<Row>) -> Section {
        Section {
            title: self.label(title),
            rows,
        }
    }

    fn purchase(&self) -> Section {
        let page = self.page;
        let financing =
            |key: &str, letting, best, figure: fn(&Financing) -> Option<Decimal>, write| {
                self.row(self.label(key), "", best, move |simulation| {
                    let financing = simulation.projection.financing.get(&letting);
                    number(page, financing.and_then(figure), write)
                })
            };
        let rents = |key: &str, regime| {
            self.row(
                self.label(key),
                "",
                Some(Best::Highest),
                move |simulation| {
                    let rents = regime_year(&simulation.projection, regime).map(|year| year.rents);
                    number(page, rents, MONEY)
                },
            )
        };
        let (unfurnished, furnished) = (Letting::Unfurnished, Letting::Furnished);
        let cost = |financing: &Financing| Some(financing.total_cost);
        let paid =
            |financing: &Financing| Some(financing.monthly_payment + financing.monthly_insurance);
        let gross_yield = |financing: &Financing| financing.gross_yield;
        let (highest, lowest) = (Some(Best::Highest), Some(Best::Lowest));
        self.section(
            "purchase",
            vec![
                self.row(self.label("situation"), "", None, |simulation| {
                    let code = if simulation.is_owned {
                        "owned"
                    } else {
                        "purchase"
                    };
                    text(page.t(&format!("rental.compare.situation_{code}")))
                }),
                financing("cost_unfurnished", unfurnished, None, cost, MONEY),
                financing("cost_furnished", furnished, None, cost, MONEY),
                // The same for both ways of letting; an owned property has none.
                self.row(self.label("down_payment"), "", None, |simulation| {
                    let financing = simulation.projection.financing.get(&unfurnished);
                    let paid = financing.map(|f| f.total_cost - f.capital);
                    number(page, paid.filter(|_| !simulation.is_owned), MONEY)
                }),
                financing("paid_unfurnished", unfurnished, lowest, paid, MONEY),
                financing("paid_furnished", furnished, lowest, paid, MONEY),
                rents("rents_unfurnished", Regime::MicroFoncier),
                rents("rents_furnished", Regime::MicroBic),
                financing("yield_unfurnished", unfurnished, highest, gross_yield, RATE),
                financing("yield_furnished", furnished, highest, gross_yield, RATE),
            ],
        )
    }

    fn regime(&self, regime: Regime) -> Section {
        let row = |label: &str, class, best, figure: fn(&RegimeYear) -> Option<Decimal>, write| {
            self.row(self.page.t(label), class, Some(best), move |simulation| {
                in_year_1(self.page, &simulation.projection, regime, figure, write)
            })
        };
        let highest = Best::Highest;
        Section {
            title: self.page.with(
                "rental.compare.regime_in_year_1",
                "regime",
                self.page.regime(regime),
            ),
            rows: vec![
                row("rental.row.net_yield", "", highest, |y| y.net_yield, RATE),
                row(
                    "rental.row.after_tax_yield",
                    "",
                    highest,
                    |year| year.after_tax_yield,
                    RATE,
                ),
                row(
                    "rental.row.cash_flow_before_tax",
                    "",
                    highest,
                    |year| Some(year.cash_flow_before_tax),
                    SIGNED,
                ),
                row(
                    "rental.row.cash_flow_after_tax",
                    "fw-semibold",
                    highest,
                    |year| Some(year.cash_flow_after_tax),
                    SIGNED,
                ),
                row(
                    "rental.compare.tax",
                    "",
                    Best::Lowest,
                    |year| Some(year.total_tax),
                    MONEY,
                ),
            ],
        }
    }

    fn summary(&self) -> Section {
        let page = self.page;
        let mut rows: Vec<_> = [1, 5, 10]
            .map(|number| {
                let label = page.with("rental.compare.best_regime", "number", number.to_string());
                self.row(label, "", None, move |simulation| {
                    best_regime(page, &simulation.projection, number)
                })
            })
            .into();
        rows.push(self.row(
            self.label("savings_effort"),
            "",
            Some(Best::Lowest),
            |simulation| {
                let effort = simulation.best().map(|best| best.savings_effort);
                number(page, effort, MONEY)
            },
        ));
        self.section("summary", rows)
    }

    /// Only when a scenario has another marginal tax rate.
    fn alternative(&self) -> Option<Section> {
        let page = self.page;
        let has_one = |simulation: &&Simulation| simulation.projection.alternative.is_some();
        self.simulations.iter().flatten().find(|s| has_one(s))?;
        let with = |show: &dyn Fn(&Projection) -> Shown, simulation: &Simulation| {
            let alternative = simulation.projection.alternative.as_deref();
            alternative.map_or_else(|| text(NOTHING.to_owned()), show)
        };
        let mut rows = vec![
            self.row(self.label("alternative_rate"), "", None, |simulation| {
                let rate = simulation.projection.alternative_marginal_tax_rate;
                text(rate.map_or_else(|| NOTHING.to_owned(), |rate| tax_rate(page, rate)))
            }),
            self.row(
                page.with("rental.compare.best_regime", "number", "1"),
                "",
                None,
                |simulation| with(&|other| best_regime(page, other, 1), simulation),
            ),
        ];
        rows.extend(Regime::ALL.map(|regime| {
            let label = page.with("rental.compare.cash_flow_of", "regime", page.regime(regime));
            self.row(label, "", Some(Best::Highest), move |simulation| {
                let cash_flow = |year: &RegimeYear| Some(year.cash_flow_after_tax);
                with(
                    &|other| in_year_1(page, other, regime, cash_flow, SIGNED),
                    simulation,
                )
            })
        }));
        rows.push(self.row(
            self.label("best_tax"),
            "",
            Some(Best::Lowest),
            |simulation| {
                let tax = |other: &Projection| {
                    let best = other.best_of_first_year();
                    number(page, best.map(|year| year.total_tax), MONEY)
                };
                with(&tax, simulation)
            },
        ));
        Some(self.section("alternative", rows))
    }

    /// Only when a scenario has a sale.
    fn sale(&self) -> Option<Section> {
        let page = self.page;
        let mut simulations = self.simulations.iter().flatten();
        simulations.find(|simulation| simulation.projection.sale.is_some())?;
        let best_sale =
            |key: &str, class, best, figure: fn(&SaleInRegime) -> Option<Decimal>, write| {
                self.row(self.label(key), class, Some(best), move |simulation| {
                    let sale = simulation.projection.sale.as_ref();
                    let best = sale.and_then(|sale| sale.regimes.get(&sale.best?));
                    number(page, best.and_then(figure), write)
                })
            };
        let highest = Best::Highest;
        let rows = vec![
            self.row(self.label("sale_year"), "", None, |simulation| {
                let sale = simulation.projection.sale.as_ref();
                text(sale.map_or_else(|| NOTHING.to_owned(), |sale| sale.year.to_string()))
            }),
            self.row(self.label("best_with_sale"), "", None, |simulation| {
                text(match &simulation.projection.sale {
                    None => NOTHING.to_owned(),
                    Some(sale) if sale.is_missing_parameters => {
                        page.t("rental.sale.missing_parameters")
                    }
                    Some(sale) => regime_or_none(page, sale.best),
                })
            }),
            best_sale(
                "sale_tax",
                "",
                Best::Lowest,
                |sale| Some(sale.total_tax),
                MONEY,
            ),
            best_sale(
                "net_gain",
                "fw-semibold",
                highest,
                |sale| Some(sale.net_gain),
                SIGNED,
            ),
            best_sale(
                "net_enrichment",
                "",
                highest,
                |sale| Some(sale.net_enrichment),
                SIGNED,
            ),
            // Compared as shown: a percentage with two decimals.
            best_sale("irr", "", highest, |sale| sale.irr.map(as_percentage), RATE),
        ];
        Some(self.section("sale", rows))
    }
}

fn regime_year(projection: &Projection, regime: Regime) -> Option<&RegimeYear> {
    projection.first_year()?.regimes.get(&regime)
}

/// A regime above its ceiling has no figure.
fn in_year_1(
    page: &Page,
    projection: &Projection,
    regime: Regime,
    figure: fn(&RegimeYear) -> Option<Decimal>,
    write: Write,
) -> Shown {
    match regime_year(projection, regime) {
        Some(year) if !year.is_allowed() => text(page.t("rental.not_applicable")),
        year => number(page, year.and_then(figure), write),
    }
}

fn regime_or_none(page: &Page, regime: Option<Regime>) -> String {
    regime.map_or_else(
        || page.t("rental.compare.none_applies"),
        |regime| page.regime(regime),
    )
}

fn best_regime(page: &Page, projection: &Projection, number: i32) -> Shown {
    let year = projection.years.iter().find(|year| year.number == number);
    text(year.map_or_else(
        || NOTHING.to_owned(),
        |year| regime_or_none(page, year.best),
    ))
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
    let known = Known::load(&state).await?;
    let simulations: Vec<_> = chosen
        .iter()
        .map(|scenario| known.simulate(&page, scenario))
        .collect();
    let table = Table {
        page: &page,
        simulations: simulations.iter().map(|done| done.as_ref().ok()).collect(),
    };
    let sections = [table.purchase()]
        .into_iter()
        .chain(Regime::ALL.map(|regime| table.regime(regime)))
        .chain([table.summary()])
        .chain(table.alternative())
        .chain(table.sale())
        .collect();
    let columns = chosen
        .into_iter()
        .zip(&simulations)
        .map(|(scenario, simulation)| Column {
            subject: subject(&page, &scenario),
            notices: simulation
                .as_ref()
                .err()
                .map(|failure| {
                    failure_notice(
                        &page,
                        failure,
                        "rental.compare.to_correct",
                        "rental.compare.missing_parameters",
                    )
                })
                .into_iter()
                .collect(),
            scenario,
        })
        .collect();
    let comparison = Comparison {
        title,
        caution: page.t("rental.compare.caution"),
        emphasis: String::new(),
        after_emphasis: String::new(),
        best: page.t("scenario.compare.best_value"),
        columns,
        sections,
    };
    scenarios::compare(page, comparison)
}
