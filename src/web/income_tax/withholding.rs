//! Withholding rates page: the rates that the tax office would give, from a few fields and an
//! income tax scenario. Nothing is saved.

use std::cmp::Ordering;

use askama::{Template, filters::Safe};
use axum::{
    Form,
    extract::{Query, State},
    http::HeaderMap,
    response::Response,
};
use rust_decimal::Decimal;

use super::{
    FORM_ID, Group, load, missing_parameters, partner_groups,
    results::{Alert, NO_VALUE},
    steps::{Step, benefit_name, say},
    year_field, year_of,
};
use crate::{
    db::{self, scenarios::Scenario},
    domain::{
        income_tax::{
            benefits::BenefitKind,
            withholding::{
                SingleWithholding, WithholdingChoice, WithholdingComparison, WithholdingRates,
            },
        },
        rental::Letting,
    },
    format::read_number,
    modules::Module,
    simulators::{
        Failure,
        income_tax::{
            FILING, PARTNERS, Simulation,
            withholding::{BOTH, DECLARED_BY, FIELDS, Rates, Withholding, calculate},
        },
    },
    state::AppState,
    web::{
        error::AppError,
        form::Fields,
        page::{Page, is_htmx, render},
        simulator::view::{FieldView, Mistakes, views},
    },
};

/// The rates, at the top of the page. Changed with each calculation.
struct RatesView {
    label: String,
    rate: String,
    /// (label, rate) of each partner. Empty for one person.
    partners: Vec<(String, String)>,
}

/// What a choice of rates takes over a year.
struct ChoiceView {
    id: &'static str,
    title: String,
    partners: Vec<ChoicePartner>,
    total: String,
    balance_label: String,
    balance: String,
    is_refund: bool,
}

struct ChoicePartner {
    rate_label: String,
    rate: String,
    month_label: String,
    month: String,
}

struct Done {
    alerts: Vec<Alert>,
    /// Amounts of the scenario that are not on the page.
    taken: String,
    estimate: String,
    choices: Vec<ChoiceView>,
    about_month: String,
    /// The balance, and what is not in it.
    balance_texts: Vec<String>,
    to_know: Vec<String>,
    steps: Vec<Step>,
}

enum Results {
    Wrong(Mistakes),
    Missing(String),
    Done(Box<Done>),
}

fn rate_text(page: &Page, rate: Option<Decimal>) -> String {
    rate.map_or_else(
        || NO_VALUE.to_owned(),
        |rate| page.percent(rate * Decimal::ONE_HUNDRED, 1),
    )
}

fn rate_of(page: &Page, name: &str) -> String {
    let name = page.lang.of_name(name);
    page.with("withholding.rate_of", "of_name", name)
}

impl RatesView {
    /// `rates`: none when they cannot be calculated.
    fn new(page: &Page, is_single: bool, names: &[String], rates: Option<&Rates>) -> Self {
        let (common, partners) = match rates {
            None => (None, [None, None]),
            Some(Rates::Single(single)) => (single.rate, [None, None]),
            Some(Rates::Couple(couple)) => {
                let rates = &couple.0;
                let [first, second] = &rates.partners;
                (rates.household_rate, [first.rate, second.rate])
            }
        };
        let label = if is_single {
            "withholding.single_rate"
        } else {
            "withholding.common_rate"
        };
        let partners = names.iter().zip(partners);
        Self {
            label: page.t(label),
            rate: rate_text(page, common),
            partners: partners
                .filter(|_| !is_single)
                .map(|(name, rate)| (rate_of(page, name), rate_text(page, rate)))
                .collect(),
        }
    }
}

fn choice_view(
    page: &Page,
    (id, title): (&'static str, &str),
    names: &[String],
    rates: &[Option<Decimal>],
    monthly: &[Option<Decimal>],
    (total, balance): (Decimal, Decimal),
) -> ChoiceView {
    let partners = names.iter().zip(rates).zip(monthly);
    ChoiceView {
        id,
        title: page.t(title),
        partners: partners
            .map(|((name, rate), month)| ChoicePartner {
                rate_label: rate_of(page, name),
                rate: rate_text(page, *rate),
                month_label: page.with("withholding.per_month", "name", name),
                month: month.map_or_else(|| NO_VALUE.to_owned(), |month| page.money(month)),
            })
            .collect(),
        total: page.whole_money(total),
        balance_label: page.t(match balance.cmp(&Decimal::ZERO) {
            Ordering::Greater => "income_tax.main.to_pay",
            Ordering::Less => "withholding.refund",
            Ordering::Equal => "income_tax.main.nothing_to_pay",
        }),
        balance: page.whole_money(balance.abs()),
        is_refund: balance < Decimal::ZERO,
    }
}

fn choices(page: &Page, names: &[String], rates: &Rates) -> Vec<ChoiceView> {
    match rates {
        Rates::Single(single) => vec![choice_view(
            page,
            ("single", "withholding.single"),
            names,
            &[single.rate],
            &[single.monthly],
            (single.total, single.balance),
        )],
        Rates::Couple(couple) => {
            let (rates, comparison) = &**couple;
            let own = [0, 1].map(|rank: usize| rates.partners[rank].rate);
            // Without income of their own, a partner has no rate.
            let same = rates.partners.each_ref().map(|partner| {
                rates
                    .household_rate
                    .filter(|_| !partner.reference.is_zero())
            });
            let view = |texts, rates: &[_; 2], choice: &WithholdingChoice| {
                let amounts = (choice.total, choice.balance);
                choice_view(page, texts, names, rates, &choice.monthly, amounts)
            };
            vec![
                view(
                    ("different", "withholding.different_rates"),
                    &own,
                    &comparison.individual,
                ),
                view(
                    ("same", "withholding.same_rate"),
                    &same,
                    &comparison.same_rate,
                ),
            ]
        }
    }
}

/// What comes from the scenario without being in the fields of the page.
fn taken_from_scenario(page: &Page, simulation: &Simulation, names: &[String]) -> String {
    let household = &simulation.tax.household;
    let with = |key: &str, amount| page.with(key, "amount", page.whole_money(amount));
    let mut taken = Vec::new();
    if let Some(rental) = &simulation.rental.income {
        taken.push(if !rental.deficit_on_income.is_zero() {
            with("withholding.taken_deficit", rental.deficit_on_income)
        } else if rental.regime.letting() == Letting::Furnished {
            with("withholding.taken_furnished", rental.base)
        } else {
            with("withholding.taken_unfurnished", rental.base)
        });
    }
    if !household.capital().is_zero() {
        taken.push(with("withholding.taken_capital", household.capital()));
    }
    for (name, filer) in names.iter().zip(household.filers.iter()) {
        if !filer.overtime.is_zero() {
            let values = [
                ("of_name", page.lang.of_name(name)),
                ("amount", page.whole_money(filer.overtime)),
            ];
            taken.push(say(page, "withholding.taken_overtime", values));
        }
    }
    if !household.deductible_csg.is_zero() {
        taken.push(with("withholding.taken_csg", household.deductible_csg));
    }
    for line in &simulation.tax.lines {
        let name = benefit_name(page, line, names);
        // "home help", but "PER".
        let benefit = if line.kind == BenefitKind::Per {
            name
        } else {
            let mut letters = name.chars();
            let first = letters.next().into_iter().flat_map(char::to_lowercase);
            first.chain(letters).collect()
        };
        let values = [
            ("benefit", benefit),
            ("amount", page.whole_money(line.typed)),
        ];
        taken.push(say(page, "withholding.taken_benefit", values));
    }
    if taken.is_empty() {
        page.t("withholding.nothing_taken")
    } else {
        page.with("withholding.taken", "list", taken.join(", "))
    }
}

fn done(
    page: &Page,
    withholding: &Withholding,
    simulation: &Simulation,
    rates: &Rates,
    has_scenario: bool,
) -> Done {
    let names = withholding.form.names();
    let result = simulation.result();
    let (net_tax, tax, common_income) = match rates {
        Rates::Single(single) => (single.net_tax, single.tax, Decimal::ZERO),
        Rates::Couple(couple) => (couple.1.net_tax, couple.0.tax, couple.0.common_income),
    };
    let is_couple = matches!(rates, Rates::Couple(_));
    let mut alerts = Vec::new();
    if !simulation.rental.message.is_empty() {
        alerts.push(simulation.rental.message.clone());
    }
    if withholding.has_ignored_childcare {
        alerts.push(page.t("withholding.ignored_childcare"));
    }
    let years = [0, 1, 2].map(|more| (simulation.year + more).to_string());
    let has_rental = if is_couple {
        !common_income.is_zero() || withholding.is_furnished
    } else {
        simulation
            .rental
            .income
            .as_ref()
            .is_some_and(|rental| !rental.base.is_zero())
    };
    let net_text = if net_tax < Decimal::ZERO {
        "withholding.net_credit"
    } else {
        "withholding.net_tax"
    };
    let mut balance_texts = vec![page.with(net_text, "amount", page.whole_money(net_tax))];
    let not_in_it = [
        ("withholding.without_social", result.social_contributions),
        ("withholding.without_flat_tax", result.flat_tax),
        (
            "withholding.without_advances",
            simulation.household.credit_advances,
        ),
    ];
    let not_in_it = not_in_it.into_iter().filter(|(_, value)| !value.is_zero());
    balance_texts
        .extend(not_in_it.map(|(key, value)| page.with(key, "amount", page.whole_money(value))));

    let mut to_know = Vec::new();
    if tax.is_zero() {
        to_know.push(page.t("withholding.no_tax"));
    }
    if is_couple {
        to_know.push(page.t("withholding.same_tax"));
    }
    to_know.push(page.t("withholding.official_rule"));
    let [year, next, after] = years.clone();
    to_know.push(say(
        page,
        "withholding.when",
        [("year", year), ("next", next), ("after", after)],
    ));
    if is_couple {
        to_know.push(page.t("withholding.default_rates"));
    }
    Done {
        alerts: alerts
            .into_iter()
            .map(|text| Alert {
                class: "alert-info",
                text,
            })
            .collect(),
        taken: if has_scenario {
            taken_from_scenario(page, simulation, names)
        } else {
            String::new()
        },
        estimate: if simulation.is_estimated {
            page.with("withholding.estimate_text", "year", &years[0])
        } else {
            String::new()
        },
        choices: choices(page, names, rates),
        about_month: page.t(if has_rental {
            "withholding.about_month_rental"
        } else {
            "withholding.about_month"
        }),
        balance_texts,
        to_know,
        steps: match rates {
            Rates::Single(single) => single_steps(page, simulation, single, names),
            Rates::Couple(couple) => couple_steps(page, simulation, couple, names),
        },
    }
}

fn division(page: &Page, part: Decimal, whole: Decimal) -> String {
    let rate = part.checked_div(whole).unwrap_or_default() * Decimal::ONE_HUNDRED;
    let values = [
        ("part", page.money(part)),
        ("whole", page.money(whole)),
        ("rate", page.percent(rate, 3)),
    ];
    say(page, "withholding.step.division", values)
}

/// The tax counted, without what belongs to dividends and interest.
fn tax_step(page: &Page, simulation: &Simulation, tax: Decimal, factor: Decimal) -> Step {
    let result = simulation.result();
    let values = [
        ("income", page.whole_money(result.taxable_income)),
        ("shares", page.quantity(result.quotient.shares)),
    ];
    let mut sentences = vec![
        say(page, "withholding.step.brackets", values),
        page.t("withholding.step.no_credits"),
    ];
    if !result.flat_tax.is_zero() {
        sentences.push(page.t("withholding.step.no_flat_tax"));
    }
    if factor != Decimal::ONE {
        let values = share_of(page, tax, factor);
        sentences.push(say(page, "withholding.step.factor", values));
    }
    Step {
        title: page.t("withholding.step.tax"),
        sentences,
        result: page.money(tax),
    }
}

fn share_of(page: &Page, tax: Decimal, factor: Decimal) -> [(&'static str, String); 2] {
    [
        ("share", page.percent(factor * Decimal::ONE_HUNDRED, 2)),
        ("amount", page.money(tax * factor)),
    ]
}

fn single_steps(
    page: &Page,
    simulation: &Simulation,
    single: &SingleWithholding,
    names: &[String],
) -> Vec<Step> {
    let mut steps = vec![tax_step(page, simulation, single.tax, single.factor)];
    let name = names.first().cloned().unwrap_or_default();
    let values = [("name", name), ("amount", page.money(single.reference))];
    steps.push(Step {
        title: page.t("withholding.step.reference"),
        sentences: vec![
            page.t("withholding.step.before_expenses"),
            say(page, "withholding.step.reference_of", values),
            page.t("withholding.step.not_lowered"),
        ],
        result: page.money(single.reference),
    });
    if single.rate.is_some() {
        let tax = single.tax * single.factor;
        steps.push(Step {
            title: page.t("withholding.single_rate"),
            sentences: vec![division(page, tax, single.reference)],
            result: rate_text(page, single.rate),
        });
    }
    steps
}

fn couple_steps(
    page: &Page,
    simulation: &Simulation,
    (rates, _): &(WithholdingRates, WithholdingComparison),
    names: &[String],
) -> Vec<Step> {
    let amount = |key: &str, amount| page.with(key, "amount", page.money(amount));
    let (first_rank, second_rank) = (rates.lowest, 1 - rates.lowest);
    let (first, second) = (&rates.partners[first_rank], &rates.partners[second_rank]);
    let (first_name, second_name) = (names[first_rank].as_str(), names[second_rank].as_str());
    let of_first = page.lang.of_name(first_name);
    let has_common = !rates.common_income.is_zero();

    let mut steps = vec![tax_step(page, simulation, rates.tax, rates.factor)];
    let mut sentences = vec![page.t("withholding.step.before_expenses")];
    sentences.extend(names.iter().zip(&rates.partners).map(|(name, partner)| {
        let values = [
            ("name", name.clone()),
            ("amount", page.money(partner.reference)),
        ];
        say(page, "withholding.step.reference_of", values)
    }));
    if has_common {
        sentences.push(amount(
            "withholding.step.common_income",
            rates.common_income,
        ));
    }
    sentences.push(page.t("withholding.step.not_lowered"));
    steps.push(Step {
        title: page.t("withholding.step.reference"),
        sentences,
        result: page.money(rates.reference()),
    });
    let Some(common_rate) = rates.household_rate else {
        return steps;
    };

    let tax = rates.tax * rates.factor;
    steps.push(Step {
        title: page.t("withholding.common_rate"),
        sentences: vec![division(page, tax, rates.reference())],
        result: rate_text(page, rates.household_rate),
    });

    let values = [
        ("income", page.whole_money(rates.lowest_income)),
        ("shares", page.quantity(rates.lowest_shares)),
    ];
    let mut sentences = vec![
        page.with("withholding.step.lowest", "name", first_name),
        page.t("withholding.step.alone"),
        say(page, "withholding.step.alone_brackets", values),
    ];
    if rates.lowest_factor != Decimal::ONE {
        let values = share_of(page, rates.lowest_tax, rates.lowest_factor);
        sentences.push(say(page, "withholding.step.alone_factor", values));
    }
    steps.push(Step {
        title: page.with("withholding.step.alone_tax", "of_name", &of_first),
        sentences,
        result: page.money(rates.lowest_tax),
    });

    let mut sentences = Vec::new();
    if first.rate.is_none() {
        sentences.push(page.t("withholding.step.no_income"));
    } else {
        if has_common {
            sentences.push(page.t("withholding.step.divisor"));
        }
        let divisor = first.reference + rates.common_income / Decimal::TWO;
        sentences.push(division(
            page,
            rates.lowest_tax * rates.lowest_factor,
            divisor,
        ));
    }
    steps.push(Step {
        title: rate_of(page, first_name),
        sentences,
        result: rate_text(page, first.rate),
    });

    let mut sentences = Vec::new();
    if second.rate.is_none() {
        sentences.push(page.t("withholding.step.no_income"));
    } else {
        let mut rest = tax;
        sentences.push(amount("withholding.step.start", tax));
        if let Some(rate) = first.rate {
            let share = rate * first.reference;
            rest -= share;
            let values = [("of_name", of_first), ("amount", page.money(share))];
            sentences.push(say(page, "withholding.step.minus_first", values));
        }
        if has_common {
            let share = common_rate * rates.common_income;
            rest -= share;
            sentences.push(amount("withholding.step.minus_common", share));
        }
        sentences.push(division(page, rest, second.reference));
        if rest < Decimal::ZERO {
            sentences.push(page.t("withholding.step.never_negative"));
        }
    }
    steps.push(Step {
        title: rate_of(page, second_name),
        sentences,
        result: rate_text(page, second.rate),
    });
    steps
}

#[derive(Template)]
#[template(path = "income_tax/withholding.html")]
struct WithholdingPage {
    page: Page,
    tab: &'static str,
    form_id: &'static str,
    year: Option<FieldView>,
    is_not_found: bool,
    /// (number, label)
    scenarios: Vec<(String, String)>,
    /// Number of the open one, or nothing.
    chosen: String,
    filing: Vec<FieldView>,
    partners: Vec<Group>,
    children: Vec<FieldView>,
    /// Who declares a furnished letting.
    declared_by: Vec<FieldView>,
    rates: RatesView,
    results: Results,
}

#[derive(Template)]
#[template(path = "income_tax/_withholding_results.html")]
struct ResultsPart {
    page: Page,
    results: Results,
    rates: RatesView,
}

/// Who declares the letting: a list that no scenario keeps, so not a field of the form.
fn declared_by_field(page: &Page, withholding: &Withholding) -> Vec<FieldView> {
    if !withholding.is_furnished || withholding.form.is_single() {
        return Vec::new();
    }
    let names = withholding.form.names().iter().cloned();
    let partners = PARTNERS.iter().map(|partner| (*partner).to_owned());
    let mut options: Vec<_> = partners.zip(names).collect();
    options.push((BOTH.to_owned(), page.t("withholding.both")));
    vec![FieldView {
        name: DECLARED_BY.to_owned(),
        label: page.t("withholding.declared_by"),
        help: page.t("withholding.choice_not_saved"),
        control: "select",
        value: withholding
            .declared_by
            .map_or(BOTH, |rank| PARTNERS[rank])
            .to_owned(),
        options,
        ..FieldView::default()
    }]
}

struct Shown {
    withholding: Withholding,
    results: Results,
    rates: RatesView,
}

/// `asked`: number of a scenario, or nothing. `fields`: what the page sends, None when it opens.
async fn calculated(
    state: &AppState,
    page: &Page,
    scenario: Option<&Scenario>,
    is_not_found: bool,
    fields: Option<&Fields>,
) -> Result<Shown, AppError> {
    let known = load(state, page).await?;
    let typed = fields.map(|fields| |name: &str| fields.get(name).to_owned());
    let typed = typed.as_ref().map(|typed| typed as &dyn Fn(&str) -> String);
    let inputs = scenario.map(|scenario| &scenario.inputs);
    let withholding = calculate(page.lang, inputs, typed, &known);
    let (form, names) = (&withholding.form, withholding.form.names());
    let mut rates = None;
    let results = match &withholding.result {
        // Deleted meanwhile: without its income, the rates would be wrong.
        _ if is_not_found && fields.is_some() => Results::Wrong(Mistakes {
            listed: vec![(String::new(), page.t("income_tax.error.scenario_gone"))],
            by_field: Safe("{}".to_owned()),
        }),
        Err(Failure::Mistakes(mistakes)) => {
            Results::Wrong(Mistakes::new(&form.form, mistakes.clone())?)
        }
        Err(Failure::MissingParameters(missing)) => {
            Results::Missing(missing_parameters(page, missing))
        }
        Ok((simulation, found)) => {
            rates = Some(found);
            Results::Done(Box::new(done(
                page,
                &withholding,
                simulation,
                found,
                scenario.is_some(),
            )))
        }
    };
    Ok(Shown {
        rates: RatesView::new(page, form.is_single(), names, rates),
        results,
        withholding,
    })
}

/// The scenario asked, and whether it does not exist.
async fn asked(state: &AppState, text: &str) -> Result<(Option<Scenario>, bool), AppError> {
    let text = text.trim();
    if text.is_empty() {
        return Ok((None, false));
    }
    let scenario = match read_number(text) {
        Some(id) => db::scenarios::find(&state.db, Module::IncomeTax, id).await?,
        None => None,
    };
    let is_not_found = scenario.is_none();
    Ok((scenario, is_not_found))
}

async fn show_page(
    state: &AppState,
    page: Page,
    fields: &Fields,
    is_posted: bool,
) -> Result<Response, AppError> {
    let (scenario, is_not_found) = asked(state, fields.get("scenario")).await?;
    let typed = is_posted.then_some(fields);
    let shown = calculated(state, &page, scenario.as_ref(), is_not_found, typed).await?;
    let form = &shown.withholding.form;
    let all = db::scenarios::all(&state.db, Module::IncomeTax).await?;
    let label = |scenario: &Scenario| {
        let values = [
            ("name", scenario.name.clone()),
            ("year", year_of(scenario).to_owned()),
        ];
        say(&page, "withholding.scenario", values)
    };
    render(&WithholdingPage {
        tab: "withholding",
        form_id: FORM_ID,
        year: year_field(form),
        is_not_found,
        scenarios: all
            .iter()
            .map(|scenario| (scenario.id.to_string(), label(scenario)))
            .collect(),
        chosen: scenario
            .map(|scenario| scenario.id.to_string())
            .unwrap_or_default(),
        filing: views(&form.form, [FILING]),
        partners: partner_groups(form, "partner", &FIELDS),
        children: views(&form.form, ["children"]),
        declared_by: declared_by_field(&page, &shown.withholding),
        rates: shown.rates,
        results: shown.results,
        page,
    })
}

/// `?scenario=12`: only a number, never an amount.
pub async fn show(
    State(state): State<AppState>,
    page: Page,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    show_page(&state, page, &query, false).await
}

/// The part that changes while someone types; the whole page without JavaScript. The scenario
/// is read again in the database: nothing of it comes from the browser.
pub async fn results(
    State(state): State<AppState>,
    page: Page,
    headers: HeaderMap,
    Form(fields): Form<Fields>,
) -> Result<Response, AppError> {
    if !is_htmx(&headers) {
        return show_page(&state, page, &fields, true).await;
    }
    let (scenario, is_not_found) = asked(&state, fields.get("scenario")).await?;
    let shown = calculated(
        &state,
        &page,
        scenario.as_ref(),
        is_not_found,
        Some(&fields),
    )
    .await?;
    render(&ResultsPart {
        results: shown.results,
        rates: shown.rates,
        page,
    })
}
