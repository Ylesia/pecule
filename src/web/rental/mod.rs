//! Rental simulator. The results are asked by POST: the amounts never go in an address, so they
//! are never in a log.

mod compare;
pub mod results;
pub mod sections;

use askama::Template;
use axum::{
    Form,
    extract::{Path, State},
    http::HeaderMap,
    response::Response,
};
use sqlx::PgExecutor;
use tower_sessions::Session;

use super::{
    error::AppError,
    form::Fields,
    page::{Page, is_htmx, render},
    routes::RouteSet,
    simulator::{
        self,
        scenarios::{self, Head, ListTexts, ListedScenario, failure_notice},
        view::{FieldView, views},
    },
};
use crate::{
    db::{self, scenarios::Scenario},
    modules::Module,
    simulators::{
        Failure,
        form::Inputs,
        rental::{
            COMPONENTS, FINANCING_FIELDS, LETTING_FIELDS, LOAN_COUNT, LOAN_FIELDS, OWNED,
            OWNED_FIELDS, PROPERTY_MODE, PURCHASE, PURCHASE_FIELDS, RentalForm, Simulation, YEAR,
            Years, loan_field, simulate_form,
        },
    },
    state::AppState,
};
use results::{Results, Views};

const OPERATION_FIELDS: [&str; 16] = [
    "unfurnished_rent",
    "furnished_rent",
    "vacancy_months",
    "non_recoverable_condo_fees",
    "recoverable_charges",
    "property_tax",
    "landlord_insurance",
    "management_rate",
    "rent_guarantee_rate",
    "maintenance_rate",
    "yearly_maintenance",
    "cfe",
    "cfe_exempt_first_year",
    "accountant_fee",
    "rent_growth",
    "cost_growth",
];
const TAX_FIELDS: [&str; 4] = [
    YEAR,
    "marginal_tax_rate",
    "alternative_marginal_tax_rate",
    "land_share",
];
const DEPRECIATION_FIELDS: [&str; 4] = [
    "depreciation_mode",
    "building_years",
    "furniture_years",
    "works_years",
];
const SALE_FIELDS: [&str; 4] = ["property_growth", "sale_year", "sale_price", "sale_costs"];
const CHECK_FIELDS: [&str; 3] = ["floor_area", "increased_reference_rent", "energy_class"];

pub fn routes() -> RouteSet {
    simulator::routes(Module::Rental)
        .get("/rental", show)
        .post("/rental/results", results)
        .get("/rental/scenarios", list)
        .post("/rental/scenarios/new", create)
        .get("/rental/scenarios/{id}", open)
        .post("/rental/scenarios/{id}/save", save)
        .get("/rental/compare", compare::show)
}

/// The tax parameters and the current year: read once, then used for every scenario of a page.
pub struct Known {
    parameters: Years,
    year: i32,
}

impl Known {
    pub async fn load(state: &AppState) -> Result<Self, AppError> {
        Ok(Self::read(&state.db, state.today().year()).await?)
    }

    pub async fn read(db: impl PgExecutor<'_>, year: i16) -> sqlx::Result<Self> {
        Ok(Self {
            parameters: db::tax_parameters::load(db).await?,
            year: year.into(),
        })
    }

    pub const fn parameters(&self) -> &Years {
        &self.parameters
    }

    pub fn posted(&self, page: &Page, fields: &Fields) -> RentalForm {
        self.typed(page, &|name| fields.get(name).to_owned())
    }

    pub fn typed(&self, page: &Page, get: &dyn Fn(&str) -> String) -> RentalForm {
        RentalForm::typed(page.lang, get, &self.parameters, self.year)
    }

    pub fn saved(&self, page: &Page, scenario: &Scenario) -> RentalForm {
        RentalForm::saved(page.lang, &scenario.inputs, &self.parameters, self.year)
    }

    /// What a saved scenario is worth today.
    pub fn simulate(&self, page: &Page, scenario: &Scenario) -> Result<Simulation, Failure> {
        simulate_form(&self.saved(page, scenario), &self.parameters)
    }
}

/// A folded section of the form.
struct FormSection {
    id: &'static str,
    title: String,
    /// The section is only for this situation, named next to its title without JavaScript.
    situation: Option<(&'static str, String)>,
    is_open: bool,
    fields: Vec<FieldView>,
    loans: Vec<LoanFields>,
    components: Vec<ComponentFields>,
}

struct LoanFields {
    number: usize,
    is_open: bool,
    fields: Vec<FieldView>,
}

struct ComponentFields {
    name: String,
    fields: Vec<FieldView>,
}

/// (name, only for this situation, open at first, fields)
pub type SectionRule = (
    &'static str,
    Option<&'static str>,
    bool,
    &'static [&'static str],
);

/// Open at first: what is filled first in each situation.
pub const SECTIONS: [SectionRule; 10] = [
    ("purchase", Some(PURCHASE), true, &PURCHASE_FIELDS),
    ("financing", Some(PURCHASE), true, &FINANCING_FIELDS),
    ("owned", Some(OWNED), true, &OWNED_FIELDS),
    ("letting", Some(OWNED), true, &LETTING_FIELDS),
    ("loans", Some(OWNED), false, &[]),
    ("operation", None, false, &OPERATION_FIELDS),
    ("tax", None, false, &TAX_FIELDS),
    ("depreciation", None, false, &DEPRECIATION_FIELDS),
    ("sale", None, false, &SALE_FIELDS),
    ("checks", None, false, &CHECK_FIELDS),
];

fn form_sections(page: &Page, form: &RentalForm) -> Vec<FormSection> {
    let form = &form.form;
    let is_wrong = |fields: &[FieldView]| fields.iter().any(|field| !field.error.is_empty());
    let section = |(name, situation, is_open, fields): &SectionRule| {
        let fields = views(form, *fields);
        let loans: Vec<_> = (1..=LOAN_COUNT)
            .filter(|_| *name == "loans")
            .map(|number| {
                let fields = views(form, LOAN_FIELDS.map(|field| loan_field(number, field)));
                LoanFields {
                    number,
                    is_open: number == 1 || is_wrong(&fields),
                    fields,
                }
            })
            .collect();
        let components: Vec<_> = COMPONENTS
            .iter()
            .filter(|_| *name == "depreciation")
            .map(|(component, share, _, years, _)| {
                let mut fields = views(form, [*share, *years]);
                for (field, key) in fields.iter_mut().zip(["share", "years"]) {
                    field.label = page.t(&format!("rental.component.{key}"));
                }
                ComponentFields {
                    name: page.t(&format!("rental.component.{component}")),
                    fields,
                }
            })
            .collect();
        let has_mistake = is_wrong(&fields)
            || loans.iter().any(|loan| is_wrong(&loan.fields))
            || components
                .iter()
                .any(|component| is_wrong(&component.fields));
        FormSection {
            id: name,
            title: page.t(&format!("rental.section.{name}")),
            situation: situation
                .map(|code| (code, page.t(&format!("rental.situation_note.{code}")))),
            is_open: *is_open || has_mistake,
            fields,
            loans,
            components,
        }
    };
    SECTIONS.iter().map(section).collect()
}

#[derive(Template)]
#[template(path = "rental/rental.html")]
struct RentalPage {
    page: Page,
    head: Head,
    situation: Vec<FieldView>,
    sections: Vec<FormSection>,
    results: Results,
}

#[derive(Template)]
#[template(path = "rental/_results.html")]
struct ResultsPart {
    page: Page,
    results: Results,
}

fn show_page(
    known: &Known,
    page: Page,
    form: &RentalForm,
    scenario: Option<Scenario>,
) -> Result<Response, AppError> {
    render(&RentalPage {
        head: Head {
            title: page.t("rental.title"),
            form_id: "rental-form",
            base: Module::Rental.path(),
            example_name: page.t("rental.example_name"),
            has_notes: true,
            scenario,
            field: None,
        },
        situation: views(&form.form, [PROPERTY_MODE]),
        sections: form_sections(&page, form),
        results: Results::new(&page, form, known, &Views::default())?,
        page,
    })
}

async fn show(State(state): State<AppState>, page: Page) -> Result<Response, AppError> {
    let known = Known::load(&state).await?;
    let form = RentalForm::example(page.lang, &known.parameters, known.year);
    show_page(&known, page, &form, None)
}

/// The part that changes while someone types; the whole page without JavaScript.
async fn results(
    State(state): State<AppState>,
    page: Page,
    headers: HeaderMap,
    Form(fields): Form<Fields>,
) -> Result<Response, AppError> {
    let known = Known::load(&state).await?;
    let form = known.posted(&page, &fields);
    if !is_htmx(&headers) {
        return show_page(&known, page, &form, None);
    }
    let results = Results::new(&page, &form, &known, &Views::read(&fields))?;
    render(&ResultsPart { page, results })
}

async fn open(
    State(state): State<AppState>,
    page: Page,
    Path(id): Path<String>,
) -> Result<Response, AppError> {
    let scenario = scenarios::find(&state, &page, &id).await?;
    let known = Known::load(&state).await?;
    let form = known.saved(&page, &scenario);
    show_page(&known, page, &form, Some(scenario))
}

/// Right inputs are saved even when the tax parameters of their year are missing.
async fn to_save(
    state: &AppState,
    page: &Page,
    fields: &Fields,
) -> Result<Result<Inputs, Vec<(String, String)>>, AppError> {
    let form = Known::load(state).await?.posted(page, fields);
    Ok(if form.form.is_valid() {
        Ok(form.to_inputs())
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

/// "Year 2026".
fn subject(page: &Page, scenario: &Scenario) -> String {
    let year = scenario.inputs.get(YEAR).map_or("?", String::as_str);
    page.with("rental.subject", "year", year)
}

async fn list(State(state): State<AppState>, page: Page) -> Result<Response, AppError> {
    let known = Known::load(&state).await?;
    let saved = db::scenarios::all(&state.db, Module::Rental).await?;
    let listed = saved
        .into_iter()
        .map(|scenario| {
            let simulation = known.simulate(&page, &scenario);
            let mut listed = ListedScenario {
                subject: subject(&page, &scenario),
                figure: String::new(),
                figure_class: "",
                details: Vec::new(),
                notices: Vec::new(),
                scenario,
            };
            match &simulation {
                Err(failure) => {
                    listed.notices.push(failure_notice(
                        &page,
                        failure,
                        "rental.list.to_correct",
                        "rental.list.missing_parameters",
                    ));
                }
                Ok(simulation) => match simulation.best() {
                    None => listed.details.push(page.t("rental.list.no_regime")),
                    Some(best) => {
                        let cash_flow = page.signed_money(best.cash_flow_after_tax);
                        listed.figure = page.with("rental.list.monthly", "amount", cash_flow);
                        listed.figure_class = results::gain_class(best.cash_flow_after_tax);
                        let net_yield = results::yield_rate(&page, best.net_yield);
                        listed.details = vec![
                            page.with("rental.list.net_yield", "rate", net_yield),
                            page.regime(best.regime),
                        ];
                    }
                },
            }
            listed
        })
        .collect();
    let texts = ListTexts {
        title: "rental.list.title",
        empty: "rental.list.empty",
        instructions: "rental.list.instructions",
    };
    scenarios::list(page, &texts, listed)
}
