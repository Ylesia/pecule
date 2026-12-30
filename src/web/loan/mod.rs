//! Loan simulator. The results are asked by POST: the amounts never go in an address, so they
//! are never in a log.

mod charts;
mod compare;
pub(crate) mod results;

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
        scenarios::{self, Head, ListTexts, ListedScenario},
        view::{FieldView, views},
    },
};
use crate::{
    db::scenarios::Scenario,
    domain::loan::parameters::LoanParameters,
    i18n::Lang,
    modules::Module,
    simulators::{
        form::{Inputs, Source},
        loan::{self, KINDS, LoanForm, SITUATIONS, Simulation, simulate_form},
    },
    state::AppState,
};
use results::Results;

pub const LOAN_FIELDS: [&str; 11] = [
    "loan_kind",
    "solve_for",
    "current_solve_for",
    "principal",
    "remaining_capital",
    "total_monthly_payment",
    "loan_monthly_payment",
    "duration",
    "remaining_payments",
    "rate",
    "first_payment_on",
];
pub const INSURANCE_FIELDS: [&str; 8] = [
    "insurance_mode",
    "current_insurance_mode",
    "insurance_rate",
    "insurance_amount",
    "insurance_required",
    "arrangement_fee",
    "guarantee_fee",
    "other_fees",
];
pub const PREPAYMENT_FIELDS: [&str; 6] = [
    "prepayment_amount",
    "prepayment_after",
    "prepayment_keeps",
    "prepayment_fee_mode",
    "prepayment_fee_amount",
    "signed_since_threshold",
];
pub const DEBT_RATIO_FIELDS: [&str; 4] = ["income", "other_loans", "rents", "rent_share_counted"];

pub fn routes() -> RouteSet {
    simulator::routes(Module::Loan)
        .get("/loan", show)
        .post("/loan/results", results)
        .get("/loan/scenarios", list)
        .post("/loan/scenarios/new", create)
        .get("/loan/scenarios/{id}", open)
        .post("/loan/scenarios/{id}/save", save)
        .get("/loan/compare", compare::show)
}

pub async fn parameters(state: &AppState) -> Result<LoanParameters, AppError> {
    Ok(loan::load_parameters(&state.db, state.today().year()).await?)
}

fn posted(lang: Lang, fields: &Fields) -> LoanForm {
    let typed = |name: &str| fields.get(name).to_owned();
    LoanForm::read(lang, &Source::Typed(&typed))
}

pub fn from_scenario(lang: Lang, scenario: &Scenario) -> LoanForm {
    LoanForm::read(lang, &Source::Saved(&scenario.inputs))
}

/// The fields of the page, by section.
struct FormView {
    situation: Vec<FieldView>,
    loan: Vec<FieldView>,
    insurance: Vec<FieldView>,
    prepayment: Vec<FieldView>,
    debt_ratio: Vec<FieldView>,
    /// A filled section stays open when the page comes back without JavaScript.
    is_prepayment_open: bool,
    is_debt_ratio_open: bool,
}

impl FormView {
    fn new(form: &LoanForm) -> Self {
        let form = &form.form;
        let is_filled = |names: &[&str]| names.iter().any(|name| !form.typed(name).is_empty());
        let mut loan = views(form, LOAN_FIELDS);
        if let Some(duration) = loan.iter_mut().find(|field| field.name == "duration") {
            duration.attached = views(form, ["duration_unit"]).pop().map(Box::new);
        }
        Self {
            situation: views(form, ["situation"]),
            loan,
            insurance: views(form, INSURANCE_FIELDS),
            prepayment: views(form, PREPAYMENT_FIELDS),
            debt_ratio: views(form, DEBT_RATIO_FIELDS),
            is_prepayment_open: is_filled(&["prepayment_amount", "prepayment_after"]),
            is_debt_ratio_open: is_filled(&["income", "other_loans", "rents"]),
        }
    }
}

#[derive(Template)]
#[template(path = "loan/loan.html")]
struct LoanPage {
    page: Page,
    head: Head,
    form: FormView,
    results: Results,
}

#[derive(Template)]
#[template(path = "loan/_results.html")]
struct ResultsPart {
    page: Page,
    results: Results,
}

async fn show_page(
    state: &AppState,
    page: Page,
    form: &LoanForm,
    scenario: Option<Scenario>,
) -> Result<Response, AppError> {
    let results = Results::new(&page, form, &parameters(state).await?, false)?;
    render(&LoanPage {
        head: Head {
            title: page.t("module.loan"),
            form_id: "loan-form",
            base: Module::Loan.path(),
            example_name: page.t("loan.example_name"),
            has_notes: false,
            scenario,
            field: None,
        },
        form: FormView::new(form),
        results,
        page,
    })
}

async fn show(State(state): State<AppState>, page: Page) -> Result<Response, AppError> {
    let form = LoanForm::read(page.lang, &Source::Example);
    show_page(&state, page, &form, None).await
}

/// The part that changes while someone types; the whole page without JavaScript.
async fn results(
    State(state): State<AppState>,
    page: Page,
    headers: HeaderMap,
    Form(fields): Form<Fields>,
) -> Result<Response, AppError> {
    let form = posted(page.lang, &fields);
    if !is_htmx(&headers) {
        return show_page(&state, page, &form, None).await;
    }
    let is_schedule_open = !fields.get("open_schedule").is_empty();
    let results = Results::new(&page, &form, &parameters(&state).await?, is_schedule_open)?;
    render(&ResultsPart { page, results })
}

async fn open(
    State(state): State<AppState>,
    page: Page,
    Path(id): Path<String>,
) -> Result<Response, AppError> {
    let scenario = scenarios::find(&state, &page, &id).await?;
    let form = from_scenario(page.lang, &scenario);
    show_page(&state, page, &form, Some(scenario)).await
}

/// A loan that cannot be calculated is refused, like a wrong field.
async fn to_save(
    state: &AppState,
    lang: Lang,
    fields: &Fields,
) -> Result<Result<Inputs, Vec<(String, String)>>, AppError> {
    let form = posted(lang, fields);
    let parameters = parameters(state).await?;
    Ok(simulate_form(&form, &parameters).map(|_| form.to_inputs()))
}

async fn create(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    headers: HeaderMap,
    Form(fields): Form<Fields>,
) -> Result<Response, AppError> {
    let inputs = to_save(&state, page.lang, &fields).await?;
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
    let inputs = to_save(&state, page.lang, &fields).await?;
    scenarios::save(&state, page, &session, &headers, &fields, Some(&id), inputs).await
}

/// "Mortgage · new loan", even when the scenario cannot be calculated.
fn subject(page: &Page, scenario: &Scenario) -> String {
    let label = |options: &[(&str, &str)], field: &str| {
        let value = scenario.inputs.get(field);
        let option = options
            .iter()
            .find(|(option, _)| value.is_some_and(|value| value == option));
        option.map_or_else(|| "?".to_owned(), |(_, key)| page.t(key))
    };
    let situation = label(SITUATIONS, "situation").to_lowercase();
    format!("{} · {situation}", label(KINDS, "loan_kind"))
}

/// What a saved loan is worth today.
pub fn simulate_scenario(
    page: &Page,
    scenario: &Scenario,
    parameters: &LoanParameters,
) -> Option<Simulation> {
    simulate_form(&from_scenario(page.lang, scenario), parameters).ok()
}

async fn list(State(state): State<AppState>, page: Page) -> Result<Response, AppError> {
    let parameters = parameters(&state).await?;
    let saved = crate::db::scenarios::all(&state.db, Module::Loan).await?;
    let listed = saved
        .into_iter()
        .map(|scenario| {
            let simulation = simulate_scenario(&page, &scenario, &parameters);
            let loan = simulation.as_ref().map(|simulation| &simulation.loan);
            ListedScenario {
                subject: subject(&page, &scenario),
                figure: loan.map_or_else(String::new, |loan| {
                    let amount = page.money(loan.total_monthly_payment());
                    page.with("loan.list.monthly", "amount", amount)
                }),
                figure_class: "",
                details: loan
                    .map(|loan| {
                        page.with("loan.list.cost", "amount", page.money(loan.total_cost()))
                    })
                    .into_iter()
                    .collect(),
                notices: compare::notices(&page, simulation.as_ref()),
                scenario,
            }
        })
        .collect();
    let texts = ListTexts {
        title: "loan.list.title",
        empty: "loan.list.empty",
        instructions: "loan.list.instructions",
    };
    scenarios::list(page, &texts, listed)
}
