//! Results of the income tax simulator, ready for the template.

use std::cmp::Ordering;

use rust_decimal::Decimal;

use super::{
    advice::AdvicePanel,
    missing_parameters,
    steps::{Step, benefit_name, bracket_sentences, losses, say, tax_steps},
};
use crate::{
    domain::income_tax::{
        benefits::BenefitKind,
        brackets::{BracketTable, bracket_table},
    },
    simulators::{
        Failure,
        income_tax::{IncomeTaxForm, Simulation},
    },
    web::{error::AppError, page::Page, simulator::view::Mistakes},
};

/// In the cells of a table, for a rate that does not exist.
pub const NO_VALUE: &str = "\u{2013}";

pub enum Results {
    Wrong(Mistakes),
    /// The parameters of the year are not complete.
    Missing(String),
    Done(Box<Done>),
}

pub struct Alert {
    pub class: &'static str,
    pub text: String,
}

pub fn warning(text: String) -> Alert {
    Alert {
        class: "alert-warning",
        text,
    }
}

/// A line of figures; the class of a saving is green.
pub struct Line {
    pub label: String,
    pub amount: String,
    pub is_strong: bool,
    pub is_gain: bool,
}

pub struct ChildView {
    /// Nothing changes: the only sentence shown.
    pub no_change: String,
    pub lines: Vec<Line>,
    pub cap: String,
    pub is_refund: bool,
    pub childcare: String,
}

pub struct EffectView {
    pub is_saving: bool,
    pub lines: Vec<Line>,
}

pub struct CapitalView {
    pub are_brackets_chosen: bool,
    pub flat: String,
    pub brackets: String,
}

pub struct BracketLine {
    pub rate: String,
    pub is_reached: bool,
    /// From, to, income, tax.
    pub cells: [String; 4],
}

pub struct BracketView {
    pub lines: Vec<BracketLine>,
    pub income: String,
    pub total: String,
    pub sentences: Vec<String>,
}

pub struct SavingLine {
    pub benefit: String,
    pub kept: String,
    /// Empty for a deduction from the income.
    pub calculated: String,
    pub saving: String,
}

pub struct SavingsView {
    pub summary: String,
    pub lines: Vec<SavingLine>,
    pub has_per: bool,
    pub losses: Vec<String>,
}

pub struct Done {
    pub alerts: Vec<Alert>,
    pub main_label: String,
    pub tax: String,
    pub is_refund: bool,
    pub year: String,
    pub is_estimated: bool,
    pub balance_label: String,
    pub balance: String,
    pub is_balance_received: bool,
    pub marginal_rate: String,
    pub next_bracket: String,
    pub average_rate: String,
    /// With a letting: tax, social contributions, total.
    pub total_lines: Vec<Line>,
    pub has_rounding_gap: bool,
    pub child: ChildView,
    pub effect: Option<EffectView>,
    pub capital: Option<CapitalView>,
    pub steps: Vec<Step>,
    pub are_steps_open: bool,
    pub brackets: BracketView,
    pub savings: Option<SavingsView>,
    pub advice: AdvicePanel,
    pub is_advice_open: bool,
}

impl Results {
    pub fn new(
        page: &Page,
        form: &IncomeTaxForm,
        simulation: &Result<Simulation, Failure>,
        are_steps_open: bool,
        is_advice_open: bool,
    ) -> Result<Self, AppError> {
        Ok(match simulation {
            Err(Failure::Mistakes(mistakes)) => {
                Self::Wrong(Mistakes::new(&form.form, mistakes.clone())?)
            }
            Err(Failure::MissingParameters(missing)) => {
                Self::Missing(missing_parameters(page, missing))
            }
            Ok(simulation) => {
                let mut done = done(page, simulation, form.names());
                done.are_steps_open = are_steps_open;
                done.is_advice_open = is_advice_open;
                Self::Done(Box::new(done))
            }
        })
    }
}

fn line(label: String, amount: String) -> Line {
    Line {
        label,
        amount,
        is_strong: false,
        is_gain: false,
    }
}

fn strong(label: String, amount: String, is_gain: bool) -> Line {
    Line {
        is_strong: true,
        is_gain,
        ..line(label, amount)
    }
}

fn done(page: &Page, simulation: &Simulation, names: &[String]) -> Done {
    let result = simulation.result();
    let (tax, balance) = (result.rounded_net_tax(), result.rounded_balance());
    let effect = simulation.rental_effect();
    let table = bracket_table(
        result.taxable_income,
        simulation.household.filers.count(),
        simulation.household.children,
        &simulation.parameters,
    );
    let is_refund = tax < Decimal::ZERO;
    let main_label = if is_refund {
        "income_tax.main.refund"
    } else if effect.is_some() {
        "income_tax.main.income_tax"
    } else {
        "income_tax.main.household_tax"
    };
    let years = [
        ("year", simulation.year.to_string()),
        ("next", (simulation.year + 1).to_string()),
    ];
    let average = result.average_rate.map(|rate| rate * Decimal::ONE_HUNDRED);
    let total_lines = effect.as_ref().map(|effect| {
        let total = page.whole_money(result.rounded_total());
        vec![
            line(page.t("income_tax.main.income_tax"), page.whole_money(tax)),
            line(
                page.t("income_tax.main.social"),
                page.whole_money(effect.social_contributions),
            ),
            strong(page.t("income_tax.main.total"), total, false),
        ]
    });
    Done {
        alerts: alerts(page, simulation, names),
        main_label: page.t(main_label),
        tax: page.whole_money(tax.abs()),
        is_refund,
        year: say(page, "income_tax.main.year", years),
        is_estimated: simulation.is_estimated,
        balance_label: page.t(match balance.cmp(&Decimal::ZERO) {
            Ordering::Greater => "income_tax.main.to_pay",
            Ordering::Less => "income_tax.main.to_receive",
            Ordering::Equal => "income_tax.main.nothing_to_pay",
        }),
        balance: page.whole_money(balance.abs()),
        is_balance_received: balance < Decimal::ZERO,
        marginal_rate: page.percent(result.marginal_rate() * Decimal::ONE_HUNDRED, 0),
        next_bracket: next_bracket(page, &table),
        average_rate: page.percentage(&average),
        total_lines: total_lines.unwrap_or_default(),
        has_rounding_gap: effect
            .as_ref()
            .is_some_and(|effect| effect.has_rounding_gap),
        child: one_more_child(page, simulation),
        effect: effect.map(|effect| {
            let cost = &effect.cost;
            let is_saving = cost.total < Decimal::ZERO;
            let amount = |value| page.whole_money(value);
            EffectView {
                is_saving,
                lines: vec![
                    line(
                        page.t("income_tax.main.income_tax"),
                        amount(cost.income_tax),
                    ),
                    line(
                        page.t("income_tax.main.social"),
                        amount(cost.social_contributions),
                    ),
                    strong(
                        page.t("income_tax.effect.total"),
                        amount(cost.total),
                        is_saving,
                    ),
                ],
            }
        }),
        capital: simulation.tax.capital.as_ref().map(|choice| CapitalView {
            are_brackets_chosen: choice.are_brackets_better(),
            flat: page.whole_money(choice.flat.rounded_net_tax()),
            brackets: page.whole_money(choice.brackets.rounded_net_tax()),
        }),
        steps: tax_steps(page, simulation, names),
        are_steps_open: false,
        brackets: brackets(page, simulation, &table),
        savings: savings(page, simulation, names),
        advice: AdvicePanel::new(page, &simulation.benefits, &simulation.parameters),
        is_advice_open: false,
    }
}

/// What to know before reading the figures: never in a folded section.
pub fn alerts(page: &Page, simulation: &Simulation, names: &[String]) -> Vec<Alert> {
    let mut alerts = Vec::new();
    if let Some(limit) = simulation.exceeded_high_income() {
        let is_flat = !simulation.result().flat_tax.is_zero();
        let key = if is_flat {
            "income_tax.alert.high_income_capital"
        } else {
            "income_tax.alert.high_income"
        };
        alerts.push(warning(page.with(key, "amount", page.whole_money(limit))));
    }
    if !simulation.rental.message.is_empty() {
        alerts.push(Alert {
            class: "alert-info",
            text: simulation.rental.message.clone(),
        });
    }
    alerts.extend(rental_alerts(page, simulation).into_iter().map(warning));
    // One euro of tolerance: the statement of the bank is rounded.
    let rate = simulation.parameters.flat_tax_rate;
    for (name, filer) in names.iter().zip(simulation.household.filers.iter()) {
        let highest = rate * (filer.dividends + filer.interest);
        if filer.capital_tax_withheld > highest + Decimal::ONE {
            let values = [
                ("name", name.clone()),
                ("withheld", page.money(filer.capital_tax_withheld)),
                ("rate", page.rate(rate)),
                ("highest", page.money(highest)),
            ];
            alerts.push(warning(say(
                page,
                "income_tax.alert.capital_withheld",
                values,
            )));
        }
    }
    alerts
}

fn rental_alerts(page: &Page, simulation: &Simulation) -> Vec<String> {
    use crate::domain::rental::Regime;

    let Some(rental) = &simulation.rental.income else {
        return Vec::new();
    };
    let mut alerts = Vec::new();
    if let Some(ceiling) = rental.exceeded_ceiling {
        let values = [
            ("revenue", page.money(rental.revenue)),
            ("ceiling", page.whole_money(ceiling)),
        ];
        alerts.push(say(page, "income_tax.alert.above_ceiling", values));
    }
    if rental.regime == Regime::LmnpReel && simulation.typed_rental_result < Decimal::ZERO {
        alerts.push(page.t("income_tax.alert.lmnp_loss"));
    }
    if !rental.deficit_carried.is_zero() {
        let amount = page.money(rental.deficit_carried);
        alerts.push(page.with("income_tax.alert.deficit_carried", "amount", amount));
    }
    let income = simulation.result().total_income;
    if income < Decimal::ZERO {
        let amount = page.money(-income);
        alerts.push(page.with("income_tax.alert.negative_income", "amount", amount));
    }
    alerts
}

fn next_bracket(page: &Page, table: &BracketTable) -> String {
    let rate = page.rate(table.reached().map_or(Decimal::ZERO, |row| row.rate));
    match table.next().zip(table.room_left()) {
        Some((next, room)) => {
            let values = [
                ("rate", rate),
                ("amount", page.whole_money(room)),
                ("next", page.rate(next.rate)),
            ];
            say(page, "income_tax.main.before_next", values)
        }
        None => page.with("income_tax.main.highest", "rate", rate),
    }
}

fn one_more_child(page: &Page, simulation: &Simulation) -> ChildView {
    let parameters = &simulation.parameters;
    let with = simulation.with_one_more_child();
    let (now, then) = (
        simulation.result().rounded_net_tax(),
        with.rounded_net_tax(),
    );
    let half_share = page.whole_money(parameters.family_quotient_half_share_cap);
    let childcare = [
        (
            "amount",
            page.whole_money(parameters.childcare_rate * parameters.childcare_cap),
        ),
        ("limit", page.whole_money(parameters.tax_breaks_overall_cap)),
    ];
    let no_change = if now != then {
        String::new()
    } else if now <= Decimal::ZERO {
        page.t("income_tax.child.no_tax")
    } else {
        page.t("income_tax.child.no_change")
    };
    ChildView {
        no_change,
        lines: vec![
            line(page.t("income_tax.child.now"), page.whole_money(now)),
            line(page.t("income_tax.child.then"), page.whole_money(then)),
            strong(
                page.t("income_tax.child.saving"),
                page.whole_money(now - then),
                true,
            ),
        ],
        cap: if with.quotient.is_capped {
            page.with("income_tax.child.capped", "amount", half_share)
        } else {
            String::new()
        },
        is_refund: then < Decimal::ZERO,
        childcare: say(page, "income_tax.child.childcare", childcare),
    }
}

fn brackets(page: &Page, simulation: &Simulation, table: &BracketTable) -> BracketView {
    let lines = table.rows.iter().map(|row| BracketLine {
        rate: page.rate(row.rate),
        is_reached: row.is_reached,
        cells: if row.is_skipped() {
            [NO_VALUE; 4].map(ToOwned::to_owned)
        } else {
            let end = row.end.map(|end| page.whole_money(end));
            [
                page.whole_money(row.start),
                end.unwrap_or_else(|| page.t("income_tax.bracket.and_more")),
                page.whole_money(row.income),
                page.money(row.tax),
            ]
        },
    });
    BracketView {
        lines: lines.collect(),
        income: page.whole_money(simulation.result().taxable_income),
        total: page.money(table.total),
        sentences: bracket_sentences(page, simulation, table),
    }
}

fn savings(page: &Page, simulation: &Simulation, names: &[String]) -> Option<SavingsView> {
    let used = &simulation.tax.lines;
    if used.is_empty() {
        return None;
    }
    let losses = losses(page, simulation, names);
    // Next to the title: a loss is seen without opening the section.
    let summary = if losses.is_empty() {
        "income_tax.fold.benefits_summary"
    } else {
        "income_tax.fold.benefits_lost"
    };
    let lines = used.iter().map(|used| SavingLine {
        benefit: benefit_name(page, used, names),
        kept: page.whole_money(used.kept),
        calculated: used
            .benefit
            .map(|benefit| page.whole_money(benefit))
            .unwrap_or_default(),
        saving: page.whole_money(used.saving),
    });
    Some(SavingsView {
        summary: page.count(summary, used.len()),
        lines: lines.collect(),
        has_per: used.iter().any(|used| used.kind == BenefitKind::Per),
        losses,
    })
}
