//! Income tax simulator. The results are asked by POST: the amounts never go in an address, so
//! they are never in a log. A saved scenario keeps only what was typed.

mod advice;
mod compare;
pub(crate) mod results;
pub(crate) mod steps;
mod withholding;

use askama::Template;
use axum::{
    Form,
    extract::{Path, State},
    http::HeaderMap,
    response::Response,
};
use tower_sessions::Session;

use super::{
    error::AppError,
    form::Fields,
    page::{Page, is_htmx, render},
    routes::RouteSet,
    simulator::{
        self,
        scenarios::{self, Head, ListTexts, ListedScenario, Notice, failure_notice},
        view::{FieldView, views},
    },
};
use crate::{
    db::{self, scenarios::Scenario},
    domain::tax_parameters::MissingParameters,
    modules::Module,
    simulators::{
        Failure,
        form::Inputs,
        income_tax::{
            CAPITAL_FIELDS, CHILDCARE_MAX, FILING, INCOME_FIELDS, IncomeTaxForm, Known, NO_RENTAL,
            PARTNER_BENEFIT_FIELDS, PARTNERS, RENTAL_AMOUNTS, RENTAL_COPY, RENTAL_MODE,
            RENTAL_SCENARIO, SCENARIO, Simulation, YEAR, childcare_field, partner_field,
            rental_import::RentalCopy, simulate_form,
        },
        parameter_names,
    },
    state::AppState,
};
use results::Results;

const FORM_ID: &str = "income-tax-form";

pub fn routes() -> RouteSet {
    simulator::routes(Module::IncomeTax)
        .get("/income-tax", show)
        .post("/income-tax/results", results)
        .get("/income-tax/withholding", withholding::show)
        .post("/income-tax/withholding/results", withholding::results)
        .get("/income-tax/scenarios", list)
        .post("/income-tax/scenarios/new", create)
        .get("/income-tax/scenarios/{id}", open)
        .post("/income-tax/scenarios/{id}/save", save)
        .get("/income-tax/compare", compare::show)
}

/// With the rental module off, nothing is read from it.
pub async fn load(state: &AppState, page: &Page) -> Result<Known, AppError> {
    let is_rental_enabled = page.modules.is_enabled(Module::Rental);
    let mut db = state.db.acquire().await?;
    Ok(Known::load(&mut db, page.lang, &page.now, is_rental_enabled).await?)
}

fn posted(page: &Page, fields: &Fields, known: &Known) -> IncomeTaxForm {
    let typed = |name: &str| fields.get(name).to_owned();
    IncomeTaxForm::typed(page.lang, &typed, known)
}

/// What a saved scenario is worth today.
pub fn simulate_scenario(
    page: &Page,
    scenario: &Scenario,
    known: &Known,
) -> Result<Simulation, Failure> {
    simulate_form(
        &IncomeTaxForm::saved(page.lang, &scenario.inputs, known),
        known,
    )
}

fn missing_parameters(page: &Page, missing: &MissingParameters) -> String {
    let names = parameter_names(page.lang, &missing.missing).join(", ");
    page.lang.text_with(
        "income_tax.missing_parameters",
        &[("year", &missing.year.to_string()), ("names", &names)],
    )
}

/// Fields under a small title.
pub struct Group {
    id: String,
    title: String,
    /// Hidden for one person.
    is_for_couple: bool,
    fields: Vec<FieldView>,
}

/// A folded section of the form, open when something is typed or wrong in it.
struct Section {
    groups: Vec<Group>,
    is_open: bool,
}

impl Section {
    fn new(groups: Vec<Group>) -> Self {
        let mut fields = groups.iter().flat_map(|group| &group.fields);
        let is_filled = |field: &FieldView| !matches!(field.value.as_str(), "" | "0" | "flat");
        Self {
            is_open: fields.any(|field| is_filled(field) || !field.error.is_empty()),
            groups,
        }
    }
}

/// Last values read in the rental scenario. Changed with each calculation.
pub struct CopyView {
    /// Hidden field.
    text: String,
    values: Option<CopyValues>,
}

struct CopyValues {
    title: String,
    name: String,
    details: String,
    is_changed: bool,
    lines: [String; 2],
}

impl CopyView {
    fn new(page: &Page, copy: Option<&RentalCopy>, is_changed: bool, is_deleted: bool) -> Self {
        let values = copy.map(|copy| {
            let title = if is_deleted {
                "income_tax.copy.of_deleted"
            } else {
                "income_tax.copy.of"
            };
            let details = [
                ("date", page.day(&copy.read_at)),
                ("time", page.time(&copy.read_at)),
                ("regime", page.regime(copy.regime)),
                ("year", copy.year.to_string()),
            ];
            let (key, amount) = if copy.deficit.is_zero() {
                ("income_tax.copy.base", copy.base)
            } else {
                ("income_tax.copy.deficit", copy.deficit)
            };
            CopyValues {
                title: page.t(title),
                name: copy.name.clone(),
                details: steps::say(page, "income_tax.copy.read_on", details),
                is_changed,
                lines: [
                    page.with(
                        "income_tax.copy.revenue",
                        "amount",
                        page.money(copy.revenue),
                    ),
                    page.with(key, "amount", page.money(amount)),
                ],
            }
        });
        Self {
            text: copy.map(RentalCopy::to_text).unwrap_or_default(),
            values,
        }
    }

    fn of_simulation(page: &Page, simulation: &Simulation) -> Self {
        let import = simulation.rental.import.as_ref();
        Self::new(
            page,
            import.and_then(|import| import.copy.as_ref()),
            import.is_some_and(|import| import.is_changed),
            import.is_some_and(|import| import.is_deleted),
        )
    }

    /// Without a calculation, the copy stays as it is: it would be lost by the next save.
    fn kept(form: &IncomeTaxForm) -> Self {
        Self {
            text: form.form.typed(RENTAL_COPY).to_owned(),
            values: None,
        }
    }
}

struct RentalSection {
    mode: Vec<FieldView>,
    regime: Vec<FieldView>,
    amounts: Vec<FieldView>,
    scenario: Vec<FieldView>,
    /// False when the rental module is off, unless the scenario already uses it.
    is_import_shown: bool,
    is_module_enabled: bool,
    has_scenarios: bool,
    is_open: bool,
    copy: CopyView,
}

impl RentalSection {
    fn new(form: &IncomeTaxForm, known: &Known, copy: CopyView) -> Self {
        let is_module_enabled = known.rental_scenarios.is_some();
        let is_import_shown = is_module_enabled || form.rental_mode() == SCENARIO;
        let mut mode = views(&form.form, [RENTAL_MODE]);
        if !is_import_shown {
            for field in &mut mode {
                field.options.retain(|(value, _)| value != SCENARIO);
            }
        }
        let is_wrong = form.form.mistakes.iter();
        let is_wrong = is_wrong
            .filter(|mistake| mistake.field.starts_with("rental_"))
            .count();
        Self {
            mode,
            regime: views(&form.form, ["rental_regime"]),
            amounts: views(&form.form, RENTAL_AMOUNTS.map(|(name, _)| name)),
            scenario: views(&form.form, [RENTAL_SCENARIO, "rental_scenario_regime"]),
            is_import_shown,
            is_module_enabled,
            has_scenarios: known
                .rental_scenarios
                .as_ref()
                .is_some_and(|scenarios| !scenarios.is_empty()),
            is_open: form.rental_mode() != NO_RENTAL || is_wrong > 0,
            copy,
        }
    }
}

struct FormView {
    filing: Vec<FieldView>,
    partners: Vec<Group>,
    household: Section,
    capital: Section,
    benefits: Section,
    rental: RentalSection,
}

/// One group per partner, with these fields.
fn partner_groups(form: &IncomeTaxForm, id: &str, fields: &[&str]) -> Vec<Group> {
    let owners = form.form.around.owners.iter();
    owners
        .take(PARTNERS.len())
        .enumerate()
        .map(|(rank, name)| Group {
            id: format!("{id}{}", rank + 1),
            title: name.clone(),
            is_for_couple: rank > 0,
            fields: views(
                &form.form,
                fields.iter().map(|field| partner_field(rank, field)),
            ),
        })
        .collect()
}

fn benefit_groups(page: &Page, form: &IncomeTaxForm) -> Vec<Group> {
    let group = |id: &str, title: &str, is_for_couple, fields: &[&str]| Group {
        id: id.to_owned(),
        title: page.t(title),
        is_for_couple,
        fields: views(&form.form, fields),
    };
    let mut childcare = group(
        "childcare",
        "income_tax.section.childcare",
        false,
        &["children_under_6"],
    );
    for child in 1..=CHILDCARE_MAX {
        let names = ["expenses", "subsidies"].map(|name| childcare_field(child, name));
        let fields = views(&form.form, names).into_iter();
        childcare.fields.extend(fields.map(|field| FieldView {
            child: Some(child),
            ..field
        }));
    }
    let mut groups = vec![
        group(
            "home-help",
            "income_tax.section.home_help",
            false,
            &[
                "home_help_expenses",
                "home_help_subsidies",
                "people_over_65",
                "home_help_first_year",
            ],
        ),
        childcare,
        group(
            "donations",
            "income_tax.section.donations",
            false,
            &["donations", "aid_donations"],
        ),
    ];
    groups.extend(partner_groups(form, "benefits", &PARTNER_BENEFIT_FIELDS));
    groups.push(group(
        "per",
        "income_tax.section.couple_per",
        true,
        &["per_shared_cap"],
    ));
    groups.push(group(
        "others",
        "income_tax.section.others",
        false,
        &[
            "adult_child_support",
            "other_deductions",
            "other_reduction",
            "other_reduction_is_capped",
            "other_credit",
            "other_credit_is_capped",
        ],
    ));
    groups
}

/// The year, next to the title: outside the form in the page, but one of its fields.
fn year_field(form: &IncomeTaxForm) -> Option<FieldView> {
    let field = views(&form.form, [YEAR]).pop();
    field.map(|field| FieldView {
        form_id: FORM_ID,
        ..field
    })
}

#[derive(Template)]
#[template(path = "income_tax/income_tax.html")]
struct IncomeTaxPage {
    page: Page,
    head: Head,
    form: FormView,
    results: Results,
    tab: &'static str,
}

#[derive(Template)]
#[template(path = "income_tax/_results.html")]
struct ResultsPart {
    page: Page,
    results: Results,
    /// Sent with the results, for its place in the form.
    copy: Option<CopyView>,
}

fn show_page(
    page: Page,
    form: &IncomeTaxForm,
    known: &Known,
    scenario: Option<Scenario>,
) -> Result<Response, AppError> {
    let simulation = simulate_form(form, known);
    let copy = match &simulation {
        Ok(simulation) => CopyView::of_simulation(&page, simulation),
        Err(_) => CopyView::kept(form),
    };
    let household = Group {
        id: String::new(),
        title: String::new(),
        is_for_couple: false,
        fields: views(
            &form.form,
            ["children", "deductible_csg", "credit_advances"],
        ),
    };
    render(&IncomeTaxPage {
        head: Head {
            title: page.t("income_tax.title"),
            form_id: FORM_ID,
            base: Module::IncomeTax.path(),
            example_name: page.t("income_tax.example_name"),
            has_notes: false,
            scenario,
            field: year_field(form),
        },
        form: FormView {
            filing: views(&form.form, [FILING]),
            partners: partner_groups(form, "partner", &INCOME_FIELDS),
            household: Section::new(vec![household]),
            capital: Section::new(partner_groups(form, "capital", &CAPITAL_FIELDS)),
            benefits: Section::new(benefit_groups(&page, form)),
            rental: RentalSection::new(form, known, copy),
        },
        results: Results::new(&page, form, &simulation, true, false)?,
        tab: "calculation",
        page,
    })
}

async fn show(State(state): State<AppState>, page: Page) -> Result<Response, AppError> {
    let known = load(&state, &page).await?;
    let form = IncomeTaxForm::example(page.lang, &known);
    show_page(page, &form, &known, None)
}

/// The part that changes while someone types; the whole page without JavaScript.
async fn results(
    State(state): State<AppState>,
    page: Page,
    headers: HeaderMap,
    Form(fields): Form<Fields>,
) -> Result<Response, AppError> {
    let known = load(&state, &page).await?;
    let form = posted(&page, &fields, &known);
    if !is_htmx(&headers) {
        return show_page(page, &form, &known, None);
    }
    let simulation = simulate_form(&form, &known);
    let is_import_shown = known.rental_scenarios.is_some() || form.rental_mode() == SCENARIO;
    let copy = simulation.as_ref().ok().filter(|_| is_import_shown);
    let is_open = |name| !fields.get(name).is_empty();
    render(&ResultsPart {
        copy: copy.map(|simulation| CopyView::of_simulation(&page, simulation)),
        results: Results::new(
            &page,
            &form,
            &simulation,
            is_open("open_steps"),
            is_open("open_advice"),
        )?,
        page,
    })
}

async fn open(
    State(state): State<AppState>,
    page: Page,
    Path(id): Path<String>,
) -> Result<Response, AppError> {
    let scenario = scenarios::find(&state, &page, &id).await?;
    let known = load(&state, &page).await?;
    let form = IncomeTaxForm::saved(page.lang, &scenario.inputs, &known);
    show_page(page, &form, &known, Some(scenario))
}

/// Right inputs are saved even when the tax parameters of their year are missing.
async fn to_save(
    state: &AppState,
    page: &Page,
    fields: &Fields,
) -> Result<Result<Inputs, Vec<(String, String)>>, AppError> {
    let known = load(state, page).await?;
    let form = posted(page, fields, &known);
    Ok(if form.form.is_valid() {
        Ok(form.to_inputs(&known))
    } else {
        Err(form.form.labelled_mistakes())
    })
}

async fn create(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    headers: HeaderMap,
    Form(fields): Form<Fields>,
) -> Result<Response, AppError> {
    let inputs = to_save(&state, &page, &fields).await?;
    scenarios::save(&state, page, &session, &headers, &fields, None, inputs).await
}

async fn save(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    headers: HeaderMap,
    Path(id): Path<String>,
    Form(fields): Form<Fields>,
) -> Result<Response, AppError> {
    let inputs = to_save(&state, &page, &fields).await?;
    scenarios::save(&state, page, &session, &headers, &fields, Some(&id), inputs).await
}

/// "2026".
pub fn year_of(scenario: &Scenario) -> &str {
    scenario.inputs.get(YEAR).map_or("?", String::as_str)
}

fn subject(page: &Page, scenario: &Scenario) -> String {
    page.with("income_tax.subject", "year", year_of(scenario))
}

/// What to know before reading the figures of a scenario.
fn notices(page: &Page, simulation: &Result<Simulation, Failure>) -> Vec<Notice> {
    let rental = match simulation {
        Err(failure) => {
            return vec![failure_notice(
                page,
                failure,
                "income_tax.list.to_correct",
                "income_tax.list.missing_parameters",
            )];
        }
        Ok(simulation) => &simulation.rental,
    };
    if !rental.message.is_empty() {
        return vec![Notice::warning(rental.message.clone())];
    }
    let changed = rental.import.as_ref().filter(|import| import.is_changed);
    let copy = changed.and_then(|import| import.copy.as_ref());
    let notice = copy.map(|copy| page.with("income_tax.list.rental_changed", "name", &copy.name));
    notice.map(Notice::warning).into_iter().collect()
}

async fn list(State(state): State<AppState>, page: Page) -> Result<Response, AppError> {
    let known = load(&state, &page).await?;
    let saved = db::scenarios::all(&state.db, Module::IncomeTax).await?;
    let listed = saved
        .into_iter()
        .map(|scenario| {
            let simulation = simulate_scenario(&page, &scenario, &known);
            let amounts = simulation.as_ref().ok().map(|simulation| {
                let result = simulation.result();
                [result.rounded_total(), result.rounded_balance()]
                    .map(|amount| page.whole_money(amount))
            });
            let [total, balance] = amounts.map_or_else(Default::default, |[total, balance]| {
                [
                    page.with("income_tax.list.total", "amount", total),
                    page.with("income_tax.list.balance", "amount", balance),
                ]
            });
            ListedScenario {
                subject: subject(&page, &scenario),
                figure: total,
                figure_class: "",
                details: Some(balance)
                    .filter(|text| !text.is_empty())
                    .into_iter()
                    .collect(),
                notices: notices(&page, &simulation),
                scenario,
            }
        })
        .collect();
    let texts = ListTexts {
        title: "income_tax.list.title",
        empty: "income_tax.list.empty",
        instructions: "income_tax.list.instructions",
    };
    scenarios::list(page, &texts, listed)
}
