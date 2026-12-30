//! Results of the rental simulator, ready for the template.

use std::cmp::Reverse;

use rust_decimal::Decimal;

use super::{
    Known,
    sections::{ExistingLoansView, ProjectionTab, RepaymentTab, SaleView},
};
use crate::{
    domain::{
        money::to_cents,
        rental::{
            Letting, Regime,
            checks::RentControl,
            existing_loans::ComputedLoan,
            projection::{
                Financing, ParametersSpan, ProjectedYear, RegimeYear, parameters_summary,
            },
        },
        tax_parameters::MissingParameters,
    },
    simulators::{
        Failure, parameter_names,
        rental::{EnergyNotice, RentalForm, Simulation, simulate_form},
    },
    web::{
        error::AppError,
        form::Fields,
        page::Page,
        simulator::view::{FigureTable, Mistakes, RowRule, figure_rows},
    },
};

pub const NOTHING: &str = "\u{2014}";

/// Panels chosen on a phone, sent back with each calculation.
#[derive(Default)]
pub struct Views {
    regime: Option<Regime>,
    letting: Option<Letting>,
}

impl Views {
    pub fn read(fields: &Fields) -> Self {
        Self {
            regime: Regime::from_code(fields.get("regime_view")),
            letting: Letting::from_code(fields.get("letting_view")),
        }
    }
}

pub enum Results {
    Wrong(Mistakes),
    /// The parameters of the year are not complete.
    Missing(String),
    Done(Box<Done>),
}

/// What to know before reading the figures.
pub struct Alert {
    pub id: &'static str,
    pub class: &'static str,
    pub role: &'static str,
    pub text: String,
    /// In bold, then the end of the sentence.
    pub emphasis: String,
    pub after: String,
}

impl Alert {
    fn warning(text: String) -> Self {
        Self {
            id: "",
            class: "alert-warning",
            role: "alert",
            text,
            emphasis: String::new(),
            after: String::new(),
        }
    }
}

/// The main figure, and what goes with it.
pub struct Best {
    pub cash_flow: String,
    pub class: &'static str,
    pub regime: String,
    pub net_yield: String,
    pub total_cost: String,
    pub capital: String,
    pub monthly_payment: String,
    pub gross_yield: String,
}

/// A regime alone, on a phone.
pub struct RegimeCard {
    pub code: &'static str,
    pub name: String,
    pub is_best: bool,
    pub is_chosen: bool,
    /// "Best regime in year 1, 5."
    pub best_years: String,
    /// Why it cannot be used.
    pub refusal: String,
}

/// A regime in the short table.
pub struct RankedRegime {
    pub name: String,
    pub is_best: bool,
    pub best_years: Vec<i32>,
    pub is_allowed: bool,
    pub cash_flow: String,
    pub tax: String,
    pub net_yield: String,
    pub after_tax_yield: String,
}

/// The same projection with another marginal tax rate.
pub struct Alternative {
    pub rate: String,
    pub regimes: Vec<RankedRegime>,
    pub best: String,
}

pub struct LettingCard {
    pub code: &'static str,
    pub name: String,
    pub is_chosen: bool,
}

pub struct Done {
    pub is_owned: bool,
    /// Year 1.
    pub year: i32,
    pub alerts: Vec<Alert>,
    pub best: Option<Best>,
    pub regimes: Vec<RegimeCard>,
    pub ranked_regimes: Vec<RankedRegime>,
    pub regime_table: FigureTable,
    pub alternative: Option<Alternative>,
    pub has_tax_saving: bool,
    pub lettings: Vec<LettingCard>,
    pub letting_table: FigureTable,
    pub projection: Vec<ProjectionTab>,
    pub household_cap: String,
    pub has_property_value: bool,
    pub parameters_text: String,
    pub energy_class: String,
    /// Of a purchase.
    pub repayment: Vec<RepaymentTab>,
    pub repayment_summary: String,
    pub existing_loans: Option<ExistingLoansView>,
    pub sale: Option<SaleView>,
    /// The rent is under the limit. Above it, there is an alert.
    pub rent_control: String,
}

impl Page {
    pub fn regime(&self, regime: Regime) -> String {
        self.t(&format!("rental.regime.{}", regime.code()))
    }

    pub fn letting(&self, letting: Letting) -> String {
        self.t(&format!("rental.letting.{}", letting.code()))
    }
}

/// "5,23 %", or a dash.
pub fn yield_rate(page: &Page, percentage: Option<Decimal>) -> String {
    percentage.map_or_else(|| NOTHING.to_owned(), |rate| page.percent(rate, 2))
}

pub fn money_or_dash(page: &Page, amount: Decimal) -> String {
    if amount.is_zero() {
        NOTHING.to_owned()
    } else {
        page.money(amount)
    }
}

pub fn gain_class(amount: Decimal) -> &'static str {
    if amount < Decimal::ZERO {
        "down-text"
    } else {
        "text-success"
    }
}

/// "30 %".
pub fn tax_rate(page: &Page, fraction: Decimal) -> String {
    page.percent(fraction * Decimal::ONE_HUNDRED, 0)
}

const RECOVERED_CHARGES: &str = "rental.row.recovered_charges";
const TAX_SAVING: &str = "rental.row.tax_saving";

type RegimeRule = RowRule<RegimeYear>;
const REGIME_ROWS: [RegimeRule; 14] = [
    RegimeRule {
        label: "rental.row.rents",
        class: "",
        show: |page, year| page.money(year.rents),
    },
    RegimeRule {
        label: RECOVERED_CHARGES,
        class: "detail-line",
        show: |page, year| money_or_dash(page, year.recovered_charges),
    },
    RegimeRule {
        label: "rental.row.costs",
        class: "",
        show: |page, year| page.money(year.costs),
    },
    RegimeRule {
        label: "rental.row.loan_costs",
        class: "",
        show: |page, year| page.money(year.loan_costs()),
    },
    RegimeRule {
        label: "rental.row.taxable_income",
        class: "",
        show: |page, year| page.money(year.tax.base),
    },
    RegimeRule {
        label: "rental.row.gross_tax",
        class: "",
        show: |page, year| page.money(year.gross_tax()),
    },
    RegimeRule {
        label: TAX_SAVING,
        class: "saving-line",
        show: |page, year| money_or_dash(page, -year.tax_saving()),
    },
    RegimeRule {
        label: "rental.row.cash_flow_before_tax",
        class: "",
        show: |page, year| page.signed_money(year.cash_flow_before_tax),
    },
    RegimeRule {
        label: "rental.row.cash_flow_after_tax",
        class: "fw-semibold",
        show: |page, year| page.signed_money(year.cash_flow_after_tax),
    },
    RegimeRule {
        label: "rental.row.savings_effort",
        class: "",
        show: |page, year| page.money(year.savings_effort),
    },
    RegimeRule {
        label: "rental.row.net_yield",
        class: "",
        show: |page, year| yield_rate(page, year.net_yield),
    },
    RegimeRule {
        label: "rental.row.after_tax_yield",
        class: "",
        show: |page, year| yield_rate(page, year.after_tax_yield),
    },
    RegimeRule {
        label: "rental.row.deficit_carried",
        class: "",
        show: |page, year| money_or_dash(page, year.tax.deficit_carried),
    },
    RegimeRule {
        label: "rental.row.depreciation_carried",
        class: "",
        show: |page, year| money_or_dash(page, year.tax.depreciation_stock),
    },
];

type FinancingRule = RowRule<Financing>;
const PURCHASE_ROWS: [FinancingRule; 7] = [
    FinancingRule {
        label: "rental.row.total_cost",
        class: "",
        show: |page, financing| page.money(financing.total_cost),
    },
    FinancingRule {
        label: "rental.row.notary_fee",
        class: "detail-line",
        show: |page, financing| page.money(financing.notary_fee),
    },
    FinancingRule {
        label: "rental.row.agency_fee",
        class: "detail-line",
        show: |page, financing| page.money(financing.agency_fee),
    },
    FinancingRule {
        label: "rental.row.capital",
        class: "",
        show: |page, financing| page.money(financing.capital),
    },
    FinancingRule {
        label: "rental.row.monthly_payment",
        class: "",
        show: |page, financing| page.money(financing.monthly_payment),
    },
    FinancingRule {
        label: "rental.row.monthly_insurance",
        class: "",
        show: |page, financing| page.money(financing.monthly_insurance),
    },
    FinancingRule {
        label: "rental.row.gross_yield",
        class: "",
        show: |page, financing| yield_rate(page, financing.gross_yield),
    },
];
/// Neither agency, nor notary, nor calculated loan.
const OWNED_ROWS: [FinancingRule; 6] = [
    FinancingRule {
        label: "rental.row.owned_cost",
        class: "",
        show: |page, financing| page.money(financing.total_cost),
    },
    FinancingRule {
        label: "rental.row.owned_capital",
        class: "",
        show: |page, financing| page.money(financing.capital),
    },
    FinancingRule {
        label: "rental.row.owned_monthly_payment",
        class: "",
        show: |page, financing| page.money(financing.monthly_payment),
    },
    FinancingRule {
        label: "rental.row.monthly_insurance",
        class: "",
        show: |page, financing| page.money(financing.monthly_insurance),
    },
    FinancingRule {
        label: "rental.row.owned_gross_yield",
        class: "",
        show: |page, financing| yield_rate(page, financing.gross_yield),
    },
    FinancingRule {
        label: "rental.row.gross_yield_on_purchase_price",
        class: "detail-line",
        show: |page, financing| yield_rate(page, financing.gross_yield_on_purchase_price),
    },
];

impl Results {
    pub(super) fn new(
        page: &Page,
        form: &RentalForm,
        known: &Known,
        views: &Views,
    ) -> Result<Self, AppError> {
        Ok(match simulate_form(form, &known.parameters) {
            Err(Failure::Mistakes(mistakes)) => Self::Wrong(Mistakes::new(&form.form, mistakes)?),
            Err(Failure::MissingParameters(missing)) => {
                Self::Missing(missing_parameters(page, &missing))
            }
            Ok(simulation) => {
                let year = simulation.first_year().ok_or(AppError::NotFound)?;
                Self::Done(Box::new(done(page, &simulation, year, views, known.year)))
            }
        })
    }
}

fn missing_parameters(page: &Page, missing: &MissingParameters) -> String {
    let names = parameter_names(page.lang, &missing.missing).join(", ");
    page.lang.text_with(
        "rental.missing_parameters",
        &[("year", &missing.year.to_string()), ("names", &names)],
    )
}

fn done(
    page: &Page,
    simulation: &Simulation,
    first: &ProjectedYear,
    views: &Views,
    current_year: i32,
) -> Done {
    let projection = &simulation.projection;
    let regimes: Vec<&RegimeYear> = first.regimes.values().collect();
    let best_years = |regime: Regime| -> Vec<i32> {
        let found = projection.best_regimes().into_iter();
        found
            .filter(|(_, best)| *best == Some(regime))
            .map(|(number, _)| number)
            .collect()
    };
    let has_tax_saving = regimes
        .iter()
        .any(|year| year.tax.tax_saving > Decimal::ZERO);
    let has_recovered_charges = regimes.iter().any(|year| !year.recovered_charges.is_zero());
    let rules: Vec<_> = REGIME_ROWS
        .iter()
        .filter(|rule| match rule.label {
            TAX_SAVING => has_tax_saving,
            RECOVERED_CHARGES => has_recovered_charges,
            _ => true,
        })
        .collect();
    let chosen_regime = views.regime.or(first.best).unwrap_or(Regime::MicroFoncier);
    let projection_tabs = ProjectionTab::all(page, simulation);
    let financings: Vec<_> = projection.financing.values().collect();
    let financing_rules: Vec<_> = if simulation.is_owned {
        OWNED_ROWS.iter().collect()
    } else {
        PURCHASE_ROWS.iter().collect()
    };
    let chosen_letting = views.letting.unwrap_or(Letting::Unfurnished);
    let energy = simulation.energy.as_ref();
    let payment_count = financings.iter().map(|f| f.payments.len()).max();
    let rent_control = simulation.rent_control.as_ref();
    Done {
        is_owned: simulation.is_owned,
        year: simulation.year,
        alerts: alerts(page, simulation, &regimes, &projection_tabs),
        best: best(page, simulation),
        regimes: regimes
            .iter()
            .map(|year| RegimeCard {
                code: year.regime.code(),
                name: page.regime(year.regime),
                is_best: first.best == Some(year.regime),
                is_chosen: year.regime == chosen_regime,
                best_years: join(&best_years(year.regime)),
                refusal: year
                    .tax
                    .exceeded_ceiling
                    .map_or_else(String::new, |ceiling| {
                        above_ceiling(page, "rental.regimes.above_ceiling", year, ceiling)
                    }),
            })
            .collect(),
        ranked_regimes: {
            let mut ranked = regimes.clone();
            ranked.sort_by_key(|year| (!year.is_allowed(), Reverse(year.cash_flow_after_tax)));
            let ranked = ranked.into_iter();
            ranked
                .map(|year| ranked_regime(page, year, first.best, best_years(year.regime)))
                .collect()
        },
        regime_table: FigureTable {
            name: page.t("rental.regimes.details"),
            columns: regimes
                .iter()
                .map(|year| page.regime(year.regime))
                .collect(),
            rows: figure_rows(page, &rules, &regimes),
            best: regimes
                .iter()
                .position(|year| Some(year.regime) == first.best),
        },
        alternative: alternative(page, simulation),
        has_tax_saving,
        lettings: Letting::ALL
            .into_iter()
            .map(|letting| LettingCard {
                code: letting.code(),
                name: page.letting(letting),
                is_chosen: letting == chosen_letting,
            })
            .collect(),
        letting_table: FigureTable {
            name: page.t("rental.lettings"),
            columns: financings.iter().map(|f| page.letting(f.letting)).collect(),
            rows: figure_rows(page, &financing_rules, &financings),
            best: None,
        },
        household_cap: simulation
            .household_cap
            .map(|cap| page.money(cap))
            .unwrap_or_default(),
        projection: projection_tabs,
        has_property_value: simulation.property_growth > Decimal::ZERO,
        parameters_text: parameters_text(page, &parameters_summary(&projection.years)),
        energy_class: energy
            .map(|notice| notice.class.clone())
            .unwrap_or_default(),
        repayment: if simulation.is_owned {
            Vec::new()
        } else {
            financings
                .iter()
                .map(|financing| RepaymentTab::new(page, financing, simulation.year))
                .collect()
        },
        repayment_summary: match payment_count {
            None | Some(0) => page.t("rental.repayment.no_loan"),
            Some(count) => page.count("rental.repayment.payments", count),
        },
        existing_loans: simulation
            .is_owned
            .then(|| ExistingLoansView::new(page, simulation, current_year)),
        sale: projection
            .sale
            .as_ref()
            .map(|sale| SaleView::new(page, sale)),
        rent_control: rent_control
            .filter(|control| control.is_compliant())
            .map(|control| rent_control_text(page, "rental.checks.under_the_cap", control))
            .unwrap_or_default(),
    }
}

fn join(numbers: &[i32]) -> String {
    let numbers: Vec<_> = numbers.iter().map(i32::to_string).collect();
    numbers.join(", ")
}

/// Under the main figure: the way of letting of the best regime.
fn best(page: &Page, simulation: &Simulation) -> Option<Best> {
    let best = simulation.best()?;
    let financing = simulation
        .projection
        .financing
        .get(&best.regime.letting())?;
    Some(Best {
        cash_flow: page.signed_money(best.cash_flow_after_tax),
        class: gain_class(best.cash_flow_after_tax),
        regime: page.regime(best.regime),
        net_yield: yield_rate(page, best.net_yield),
        total_cost: page.money(financing.total_cost),
        capital: page.money(financing.capital),
        monthly_payment: page.money(financing.monthly_payment),
        gross_yield: yield_rate(page, financing.gross_yield),
    })
}

fn ranked_regime(
    page: &Page,
    year: &RegimeYear,
    best: Option<Regime>,
    best_years: Vec<i32>,
) -> RankedRegime {
    RankedRegime {
        name: page.regime(year.regime),
        is_best: best == Some(year.regime),
        best_years,
        is_allowed: year.is_allowed(),
        cash_flow: page.signed_money(year.cash_flow_after_tax),
        tax: page.money(year.total_tax),
        net_yield: yield_rate(page, year.net_yield),
        after_tax_yield: yield_rate(page, year.after_tax_yield),
    }
}

fn alternative(page: &Page, simulation: &Simulation) -> Option<Alternative> {
    let projection = &simulation.projection;
    let first = projection.alternative.as_ref()?.first_year()?;
    let rate = projection.alternative_marginal_tax_rate?;
    let regimes = first.regimes.values();
    Some(Alternative {
        rate: tax_rate(page, rate),
        regimes: regimes
            .map(|year| ranked_regime(page, year, first.best, Vec::new()))
            .collect(),
        best: first.best.map_or_else(
            || page.t("rental.no_regime_applies"),
            |best| page.regime(best),
        ),
    })
}

fn above_ceiling(page: &Page, key: &str, year: &RegimeYear, ceiling: Decimal) -> String {
    page.lang.text_with(
        key,
        &[
            ("regime", &page.regime(year.regime)),
            ("rents", &page.money(year.rents)),
            ("ceiling", &page.money(ceiling)),
        ],
    )
}

fn alerts(
    page: &Page,
    simulation: &Simulation,
    regimes: &[&RegimeYear],
    projection: &[ProjectionTab],
) -> Vec<Alert> {
    let mut alerts = Vec::new();
    if let Some(control) = &simulation.rent_control
        && !control.is_compliant()
    {
        let excess = page.money(control.excess());
        alerts.push(Alert {
            id: "rent-control",
            emphasis: page.with("rental.checks.excess", "amount", excess),
            after: page.t("rental.checks.after_excess"),
            ..Alert::warning(rent_control_text(
                page,
                "rental.checks.above_the_cap",
                control,
            ))
        });
    }
    if let Some(notice) = &simulation.energy {
        alerts.push(Alert {
            id: "energy-class",
            class: if notice.banned_years.is_empty() {
                "alert-info"
            } else {
                "alert-warning"
            },
            ..Alert::warning(energy_text(page, notice))
        });
    }
    if let Some(warning) = &simulation.lmp_warning {
        let key = if warning.is_from_start {
            "rental.alert.lmp"
        } else {
            "rental.alert.lmp_later"
        };
        let (threshold, year) = (page.money(warning.threshold), warning.year.to_string());
        let values = [("threshold", threshold.as_str()), ("year", year.as_str())];
        alerts.push(Alert::warning(page.lang.text_with(key, &values)));
    }
    alerts.extend(regimes.iter().filter_map(|year| {
        let ceiling = year.tax.exceeded_ceiling?;
        let text = above_ceiling(page, "rental.alert.above_ceiling", year, ceiling);
        Some(Alert::warning(text))
    }));
    let loans = simulation.projection.loans.iter();
    alerts.extend(
        loans
            .filter_map(|loan| odd_payment(page, loan))
            .map(Alert::warning),
    );
    let is_limited = projection.iter().any(|tab| tab.has_depreciation_above_cap);
    if let Some(cap) = simulation.household_cap.filter(|_| is_limited) {
        alerts.push(Alert {
            class: "alert-info",
            role: "note",
            ..Alert::warning(page.with("rental.alert.depreciation_cap", "cap", page.money(cap)))
        });
    }
    alerts
}

/// The payment typed for an existing loan is far from the one that its offer gives.
fn odd_payment(page: &Page, loan: &ComputedLoan) -> Option<String> {
    let gap = loan.gap?;
    Some(page.lang.text_with(
        "rental.alert.odd_payment",
        &[
            ("loan", &page.loan_name(loan)),
            ("typed", &page.money(loan.applied_monthly_payment)),
            ("gap", &page.signed_money(gap)),
            ("calculated", &page.money(loan.computed_monthly_payment)),
        ],
    ))
}

fn rent_control_text(page: &Page, key: &str, control: &RentControl) -> String {
    page.lang.text_with(
        key,
        &[
            ("rent", &page.money(control.rent)),
            ("cap", &page.money(control.cap)),
            ("area", &page.quantity(control.floor_area)),
            ("reference", &page.money(control.reference_rent)),
        ],
    )
}

fn energy_text(page: &Page, notice: &EnergyNotice) -> String {
    let mut sentences = Vec::new();
    if let Some(year) = notice.ban_year {
        let key = match notice.ban_number {
            Some(_) if notice.is_banned_from_start => "rental.energy.banned",
            Some(_) => "rental.energy.banned_during",
            None => "rental.energy.banned_after",
        };
        let number = notice.ban_number.unwrap_or_default().to_string();
        let values = [
            ("class", notice.class.as_str()),
            ("year", &year.to_string()),
            ("number", &number),
        ];
        sentences.push(page.lang.text_with(key, &values));
    }
    if notice.is_rent_frozen {
        sentences.push(page.t("rental.energy.frozen"));
        if notice.rent_growth > Decimal::ZERO {
            let rate = page.percent(notice.rent_growth * Decimal::ONE_HUNDRED, 1);
            sentences.push(page.with("rental.energy.growth_does_not_apply", "rate", rate));
        }
    }
    sentences.join(" ")
}

/// Which parameters were used: "Parameters of 2026 for 2026; parameters of 2027 for 2027, then
/// applied from 2028 to 2045 (future parameters unknown)."
fn parameters_text(page: &Page, spans: &[ParametersSpan]) -> String {
    let mut is_guess = false;
    let parts: Vec<_> = spans
        .iter()
        .map(|span| {
            let (own, first, last) = (span.parameters_year, span.first_year, span.last_year);
            let is_own_year = first == own;
            // The years that borrow the parameters of an earlier one.
            let from = if is_own_year { own + 1 } else { first };
            let key = if is_own_year && last == own {
                "rental.parameters.own_year"
            } else {
                is_guess = true;
                match (is_own_year, from == last) {
                    (true, true) => "rental.parameters.own_year_then_one",
                    (true, false) => "rental.parameters.own_year_then_more",
                    (false, true) => "rental.parameters.applied_one",
                    (false, false) => "rental.parameters.applied_more",
                }
            };
            let [own, from, last] = [own, from, last].map(|year| year.to_string());
            let values = [("year", own.as_str()), ("from", &from), ("to", &last)];
            page.lang.text_with(key, &values)
        })
        .collect();
    let text = parts.join(&page.t("rental.parameters.separator"));
    let key = if is_guess {
        "rental.parameters.sentence_with_guess"
    } else {
        "rental.parameters.sentence"
    };
    let mut letters = text.chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    let text: String = first.chain(letters).collect();
    page.with(key, "text", text)
}

/// Rounds to the cent before looking: a sum under half a cent is not shown.
pub fn is_shown(amount: Decimal) -> bool {
    !to_cents(amount).is_zero()
}
