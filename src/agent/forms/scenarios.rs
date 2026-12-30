//! Scenarios of the three simulators.

use std::marker::PhantomData;

use sqlx::PgConnection;

use super::{Outcome, Proposable, Verdict};
use crate::{
    db::{
        agent::Values,
        budget::subscriptions::Answer,
        scenarios::{self, Scenario, ScenarioInput},
    },
    domain::loan::parameters::LoanParameters,
    modules::Module,
    simulators::{
        fields::{Field, Kind},
        form::{Form, Inputs, Source},
        income_tax::{self, IncomeTaxForm},
        loan::{self, LoanForm, load_parameters},
        rental,
    },
    web::{
        admin::editor::{Choice, Context, Control, Input},
        error::AppError,
        form::{Fields, FormState},
        page::{Page, read_id},
        rental::Known as RentalKnown,
        simulator::scenarios::{NAME_LENGTH, NOTES_LENGTH, read_infos},
    },
};

type Get<'a> = &'a dyn Fn(&str) -> String;

/// A form, as its simulator reads it.
pub(super) struct Reading {
    form: Form,
    /// What a scenario keeps of it.
    inputs: Inputs,
    /// The simulator cannot use it, although every field is right.
    problems: Vec<String>,
}

pub(super) trait Simulator {
    const MODULE: Module;
    const HAS_NOTES: bool = true;
    /// Fields of the page alone: an agent neither sees nor fills them.
    const INTERNAL: &'static [&'static str] = &[];
    type Known;

    fn fields() -> &'static [Field];
    async fn known(page: &Page, db: &mut PgConnection) -> Result<Self::Known, AppError>;
    fn read(page: &Page, get: Get<'_>, known: &Self::Known) -> Reading;
    /// Usual value of a field left alone. Never an amount of the invented example.
    fn neutral(field: &Field) -> &'static str;
    /// When the field is of use, if it depends on other choices.
    fn condition(page: &Page, field: &Field) -> Option<String>;
}

pub(super) struct Rental;

impl Simulator for Rental {
    const MODULE: Module = Module::Rental;
    type Known = RentalKnown;

    fn fields() -> &'static [Field] {
        &rental::FIELDS
    }

    async fn known(page: &Page, db: &mut PgConnection) -> Result<RentalKnown, AppError> {
        Ok(RentalKnown::read(db, page.now.year()).await?)
    }

    fn read(page: &Page, get: Get<'_>, known: &RentalKnown) -> Reading {
        let form = known.typed(page, get);
        Reading {
            inputs: form.to_inputs(),
            form: form.form,
            problems: Vec::new(),
        }
    }

    /// The choices, and the usual shares and durations of the depreciation.
    fn neutral(field: &Field) -> &'static str {
        let name = field.name.as_str();
        let is_component = |(_, share, _, years, _): &(&str, &str, &str, &str, &str)| {
            [*share, *years].contains(&name)
        };
        let is_usual = [
            rental::PROPERTY_MODE,
            "agency_fee_mode",
            "land_share",
            "depreciation_mode",
            "building_years",
            "furniture_years",
            "works_years",
        ]
        .contains(&name)
            || rental::COMPONENTS.iter().any(is_component)
            || (name.starts_with("loan") && name.ends_with("_kind"));
        if is_usual { field.example } else { "" }
    }

    fn condition(page: &Page, field: &Field) -> Option<String> {
        let name = field.name.as_str();
        let of_purchase = [&rental::PURCHASE_FIELDS[..], &rental::FINANCING_FIELDS].concat();
        let of_owned = [&rental::OWNED_FIELDS[..], &rental::LETTING_FIELDS].concat();
        let is_of_loan = || {
            (1..=rental::LOAN_COUNT).any(|number| {
                let mut names = rental::LOAN_FIELDS.iter();
                names.any(|of_loan| rental::loan_field(number, of_loan) == name)
            })
        };
        let mode = if of_purchase.contains(&name) {
            rental::PURCHASE
        } else if of_owned.contains(&name) || is_of_loan() {
            rental::OWNED
        } else {
            return None;
        };
        let (_, label) = rental::PROPERTY_MODES
            .iter()
            .find(|(code, _)| *code == mode)?;
        Some(page.with("agent.only_with", "choice", page.t(label)))
    }
}

pub(super) struct IncomeTax;

impl Simulator for IncomeTax {
    const MODULE: Module = Module::IncomeTax;
    const INTERNAL: &'static [&'static str] = &[income_tax::RENTAL_COPY];
    type Known = income_tax::Known;

    fn fields() -> &'static [Field] {
        &income_tax::FIELDS
    }

    async fn known(page: &Page, db: &mut PgConnection) -> Result<Self::Known, AppError> {
        let is_rental_enabled = page.modules.is_enabled(Module::Rental);
        let known = income_tax::Known::load(db, page.lang, &page.now, is_rental_enabled);
        Ok(known.await?)
    }

    fn read(page: &Page, get: Get<'_>, known: &Self::Known) -> Reading {
        let form = IncomeTaxForm::typed(page.lang, get, known);
        let inputs = if form.form.is_valid() {
            form.to_inputs(known)
        } else {
            Inputs::new()
        };
        Reading {
            form: form.form,
            inputs,
            problems: Vec::new(),
        }
    }

    fn neutral(field: &Field) -> &'static str {
        if field.name == income_tax::RENTAL_MODE {
            income_tax::NO_RENTAL
        } else if field.name.ends_with("_work_expenses_mode") {
            "flat"
        } else {
            ""
        }
    }

    fn condition(_page: &Page, _field: &Field) -> Option<String> {
        None
    }
}

pub(super) struct Loan;

impl Simulator for Loan {
    const MODULE: Module = Module::Loan;
    const HAS_NOTES: bool = false;
    const INTERNAL: &'static [&'static str] = &[loan::SCHEDULE_VIEW];
    type Known = LoanParameters;

    fn fields() -> &'static [Field] {
        &loan::FIELDS
    }

    async fn known(page: &Page, db: &mut PgConnection) -> Result<Self::Known, AppError> {
        Ok(load_parameters(db, page.now.year()).await?)
    }

    fn read(page: &Page, get: Get<'_>, known: &Self::Known) -> Reading {
        let form = LoanForm::read(page.lang, &Source::Typed(get));
        let problems = if form.form.is_valid() {
            let failure = loan::simulate_form(&form, known).err().unwrap_or_default();
            failure.into_iter().map(|(_, message)| message).collect()
        } else {
            Vec::new()
        };
        Reading {
            inputs: form.to_inputs(),
            form: form.form,
            problems,
        }
    }

    /// The share of the rents is a habit of the banks, not a figure of the example.
    fn neutral(field: &Field) -> &'static str {
        match field.kind {
            Kind::Choice(_) | Kind::Flag => field.example,
            _ if field.name == "rent_share_counted" => field.example,
            _ => "",
        }
    }

    fn condition(page: &Page, field: &Field) -> Option<String> {
        field.without_js.map(|key| page.t(key))
    }
}

pub(super) struct Scenarios<S>(PhantomData<S>);

impl<S: Simulator> Scenarios<S> {
    async fn known(db: &mut PgConnection, key: Option<&str>) -> Result<Option<Scenario>, AppError> {
        let Some(key) = key else {
            return Ok(None);
        };
        let mut found = scenarios::without_accounts(db, S::MODULE, Some(read_id(key)?)).await?;
        Ok(found.pop())
    }

    fn values(page: &Page, scenario: Option<&Scenario>) -> FormState {
        let mut form = FormState::default();
        if let Some(scenario) = scenario {
            form.set("name", scenario.name.clone());
            form.set("notes", scenario.notes.clone());
        }
        for field in S::fields() {
            let saved = scenario.and_then(|scenario| scenario.inputs.get(&field.name));
            let saved = saved.map(String::as_str);
            // A choice of the other situation is saved empty, and would be refused there.
            let is_choice = matches!(field.kind, Kind::Choice(_));
            let saved = saved.filter(|saved| !(is_choice && saved.is_empty()));
            let value = saved.unwrap_or_else(|| S::neutral(field));
            form.set(&field.name, field.as_typed(value, page.lang));
        }
        form
    }

    fn is_open(field: &Field) -> bool {
        !matches!(field.kind, Kind::Hidden) && !S::INTERNAL.contains(&field.name.as_str())
    }

    fn input(page: &Page, form: &Form, field: &'static Field) -> Input {
        let control = match field.kind {
            Kind::Number { .. } => Control::Decimal,
            Kind::Whole { .. } => Control::Whole,
            Kind::Date => Control::Date,
            Kind::Flag => Control::Checkbox,
            Kind::Text(max) => Control::Text { max },
            Kind::Hidden => Control::Text { max: 0 },
            Kind::Choice(_) | Kind::List => {
                let options = form.options(field).into_iter();
                let options = options.map(|(value, label)| Choice::new(value, label));
                Control::Select(options.collect())
            }
        };
        let label = form.label(field);
        let label = match field.unit {
            Some(unit) => format!("{label} ({})", page.t(unit)),
            None => label,
        };
        let help = field.help.as_ref().or(field.info.as_ref());
        let help = help.map(|key| page.t(key));
        let help: Vec<_> = help.into_iter().chain(S::condition(page, field)).collect();
        Input::labelled(&field.name, label, control).help(help.join(" "))
    }
}

impl<S: Simulator> Proposable for Scenarios<S> {
    const TITLE: &'static [&'static str] = &["name"];

    async fn inputs(
        page: &Page,
        db: &mut PgConnection,
        key: Option<&str>,
    ) -> Result<Vec<Input>, AppError> {
        let scenario = Self::known(db, key).await?;
        let known = S::known(page, db).await?;
        // The lists hold the saved options, even those that do not exist any more.
        let values = Self::values(page, scenario.as_ref());
        let form = S::read(page, &|name| values.value(name).to_owned(), &known).form;
        let info = |name, max| {
            let label = page.t(&format!("scenario.{name}"));
            Input::labelled(name, label, Control::Text { max })
        };
        let mut inputs = vec![info("name", NAME_LENGTH)];
        if S::HAS_NOTES {
            inputs.push(info("notes", NOTES_LENGTH));
        }
        let fields = S::fields().iter().filter(|field| Self::is_open(field));
        inputs.extend(fields.map(|field| Self::input(page, &form, field)));
        Ok(inputs)
    }

    async fn find(
        page: &Page,
        db: &mut PgConnection,
        key: &str,
    ) -> Result<Option<FormState>, AppError> {
        let scenario = Self::known(db, Some(key)).await?;
        Ok(scenario.map(|scenario| Self::values(page, Some(&scenario))))
    }

    fn blank(page: &Page, _proposed: &Values) -> FormState {
        Self::values(page, None)
    }

    async fn check(
        page: &Page,
        db: &mut PgConnection,
        _key: Option<&str>,
        fields: &Fields,
    ) -> Result<Verdict, AppError> {
        let known = S::known(page, db).await?;
        let (mut state, ..) = read_infos(page.lang, S::MODULE, fields);
        let reading = S::read(page, &|name| fields.get(name).to_owned(), &known);
        let mut others = reading.problems;
        for mistake in reading.form.mistakes {
            let field = S::fields().iter().find(|field| field.name == mistake.field);
            match field {
                Some(field) => state.refuse(&field.name, mistake.message),
                None => others.push(mistake.message),
            }
        }
        let is_unused = |field: &&'static Field| {
            let kept = reading
                .inputs
                .get(&field.name)
                .is_some_and(|kept| !kept.is_empty());
            !kept && !fields.get(&field.name).is_empty()
        };
        let unused = S::fields().iter().filter(is_unused);
        Ok(Verdict {
            unused: unused.map(|field| field.name.as_str()).collect(),
            state,
            others,
        })
    }

    async fn save(
        context: &Context<'_>,
        db: &mut PgConnection,
        key: Option<&str>,
        fields: &Fields,
        _answer: &Answer,
    ) -> Result<Outcome, AppError> {
        let page = context.page;
        let known = S::known(page, db).await?;
        let (_, name, notes) = read_infos(page.lang, S::MODULE, fields);
        let reading = S::read(page, &|name| fields.get(name).to_owned(), &known);
        let input = ScenarioInput {
            name,
            notes,
            inputs: reading.inputs,
        };
        let user_id = context.user_id()?;
        let Some(key) = key else {
            let id = scenarios::add(db, S::MODULE, &input, user_id).await?;
            return Ok(Outcome::Done(id.to_string()));
        };
        let is_updated = scenarios::update(db, S::MODULE, read_id(key)?, &input, user_id).await?;
        Ok(if is_updated {
            Outcome::Done(key.to_owned())
        } else {
            Outcome::Gone
        })
    }
}
