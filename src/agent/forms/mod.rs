//! What an agent can propose: the forms of the application, checked and saved by the functions
//! of their pages. [`review`] checks a proposal without writing anything, when it is made and
//! again when it is approved; [`save`] writes, and only an approval calls it.

mod admin;
mod budget;
mod scenarios;
mod values;
mod wealth;

use std::collections::BTreeSet;

use sqlx::PgConnection;

pub use budget::similar_entries;
pub use values::{normalise, options, read_typed, readable, to_page};

use crate::{
    db::{agent::Values, budget::subscriptions::Answer},
    domain::coded::coded,
    modules::Module,
    web::{
        admin::editor::{Context, Control, Input},
        budget::subscriptions::Question,
        error::AppError,
        form::{Fields, FormState},
        page::Page,
    },
};
use values::to_canonical;

coded!(FormKind {
    Entry = "entry",
    Subscription = "subscription",
    Holding = "holding",
    Balance = "balance",
    RentalScenario = "rental_scenario",
    IncomeTaxScenario = "income_tax_scenario",
    LoanScenario = "loan_scenario",
    RecurringEntry = "recurring_entry",
    Category = "category",
    Account = "account",
    Asset = "asset",
    TaxParameter = "tax_parameter",
});

impl FormKind {
    /// Pages of the administration: the token also needs the right to read it.
    pub const fn is_admin(self) -> bool {
        matches!(
            self,
            Self::RecurringEntry
                | Self::Category
                | Self::Account
                | Self::Asset
                | Self::TaxParameter
        )
    }

    /// A form of a module that is off does not exist.
    pub fn is_available(self, page: &Page) -> bool {
        let module = match self {
            Self::RentalScenario => Module::Rental,
            Self::IncomeTaxScenario => Module::IncomeTax,
            Self::LoanScenario => Module::Loan,
            Self::TaxParameter => {
                let mut modules = page.modules.fields().into_iter();
                return modules.any(|(_, _, is_on)| is_on);
            }
            _ => return true,
        };
        page.modules.is_enabled(module)
    }

    /// Page of the administration, for the log of the changes.
    pub const fn subject(self) -> Option<&'static str> {
        Some(match self {
            Self::RecurringEntry => "recurring_entries",
            Self::Category => "categories",
            Self::Account => "accounts",
            Self::Asset => "assets",
            Self::TaxParameter => "tax_parameters",
            _ => return None,
        })
    }
}

/// What the page says of a complete form.
#[derive(Default)]
struct Verdict {
    state: FormState,
    /// Mistakes that belong to no field.
    others: Vec<String>,
    /// Filled fields that the page would leave out without a word.
    unused: Vec<&'static str>,
}

/// What saving does besides the values themselves.
#[derive(Default)]
struct Effect {
    remark: Option<String>,
    /// Values that an addition replaces.
    replaced: Option<FormState>,
    /// Saving without any change still does something.
    acts_unchanged: bool,
}

pub enum Outcome {
    /// Key of the object.
    Done(String),
    Question(Question),
    /// The household already has the same object.
    Duplicate,
    Gone,
}

/// A form that agents can fill.
trait Proposable {
    /// Fields that name the object in a sentence.
    const TITLE: &'static [&'static str];

    async fn inputs(
        page: &Page,
        db: &mut PgConnection,
        key: Option<&str>,
    ) -> Result<Vec<Input>, AppError>;

    /// The form of an object that exists.
    async fn find(
        page: &Page,
        db: &mut PgConnection,
        key: &str,
    ) -> Result<Option<FormState>, AppError>;

    /// What the page fills by itself for a new object. Never an amount of an example.
    fn blank(page: &Page, proposed: &Values) -> FormState;

    /// For the log of the changes, which holds no amount.
    async fn log_name(
        _page: &Page,
        _db: &mut PgConnection,
        _key: &str,
    ) -> Result<Option<String>, AppError> {
        Ok(None)
    }

    /// Writes nothing.
    async fn check(
        page: &Page,
        db: &mut PgConnection,
        key: Option<&str>,
        fields: &Fields,
    ) -> Result<Verdict, AppError>;

    async fn effect(
        _page: &Page,
        _db: &mut PgConnection,
        _key: Option<&str>,
        _fields: &Fields,
    ) -> Result<Effect, AppError> {
        Ok(Effect::default())
    }

    /// Saves a form that was just checked, in the transaction of the caller.
    async fn save(
        context: &Context<'_>,
        db: &mut PgConnection,
        key: Option<&str>,
        fields: &Fields,
        answer: &Answer,
    ) -> Result<Outcome, AppError>;
}

macro_rules! with_form {
    ($kind:expr, $form:ident => $body:expr) => {
        match $kind {
            FormKind::Entry => {
                type $form = budget::Entry;
                $body
            }
            FormKind::Subscription => {
                type $form = budget::SubscriptionForm;
                $body
            }
            FormKind::Holding => {
                type $form = wealth::HoldingForm;
                $body
            }
            FormKind::Balance => {
                type $form = wealth::BalanceForm;
                $body
            }
            FormKind::RentalScenario => {
                type $form = scenarios::Scenarios<scenarios::Rental>;
                $body
            }
            FormKind::IncomeTaxScenario => {
                type $form = scenarios::Scenarios<scenarios::IncomeTax>;
                $body
            }
            FormKind::LoanScenario => {
                type $form = scenarios::Scenarios<scenarios::Loan>;
                $body
            }
            FormKind::RecurringEntry => {
                type $form = admin::Admin<admin::RecurringEntries>;
                $body
            }
            FormKind::Category => {
                type $form = admin::Admin<admin::Categories>;
                $body
            }
            FormKind::Account => {
                type $form = admin::Admin<admin::Accounts>;
                $body
            }
            FormKind::Asset => {
                type $form = admin::Admin<admin::Assets>;
                $body
            }
            FormKind::TaxParameter => {
                type $form = admin::Admin<admin::TaxParameters>;
                $body
            }
        }
    };
}

/// A key that no page wrote is the key of nothing.
fn found<T>(result: Result<Option<T>, AppError>) -> Result<Option<T>, AppError> {
    match result {
        Err(AppError::NotFound) => Ok(None),
        other => other,
    }
}

/// The fields of a form, and their present values: those of the object, or the usual ones.
pub struct Description {
    pub inputs: Vec<Input>,
    pub values: Values,
    /// Name of the object. Empty for an addition.
    pub title: String,
    /// Fields that the page asks for when they are empty.
    pub required: BTreeSet<&'static str>,
}

/// None when there is no such object.
pub async fn describe(
    kind: FormKind,
    page: &Page,
    db: &mut PgConnection,
    key: Option<&str>,
) -> Result<Option<Description>, AppError> {
    describe_for(kind, page, db, key, &Values::new()).await
}

/// The same, where the usual values follow what is already proposed.
pub async fn describe_for(
    kind: FormKind,
    page: &Page,
    db: &mut PgConnection,
    key: Option<&str>,
    proposed: &Values,
) -> Result<Option<Description>, AppError> {
    with_form!(kind, F => {
        let base = match key {
            Some(key) => match found(F::find(page, db, key).await)? {
                Some(form) => form,
                None => return Ok(None),
            },
            None => F::blank(page, proposed),
        };
        let inputs = F::inputs(page, db, key).await?;
        let values = canonical_values(page, &inputs, &base);
        // Asked to the form itself, left as it is before anything is typed.
        let blank = merge(page, &inputs, &F::blank(page, &Values::new()), &Values::new());
        let verdict = F::check(page, db, None, &blank).await?;
        let title = key.map(|_| title(page, F::TITLE, &inputs, &values)).unwrap_or_default();
        Ok(Some(Description {
            required: verdict.state.errors().map(|(name, _)| name).collect(),
            values,
            title,
            inputs,
        }))
    })
}

/// A proposal that its page would accept.
pub struct Review {
    pub inputs: Vec<Input>,
    /// Without what is already so.
    pub proposed: Values,
    /// The same fields, as they are now. For an addition: what it replaces.
    pub before: Values,
    /// The same as `before`, also for the values that are already so.
    pub now: Values,
    /// For an addition: what the page fills by itself.
    pub defaults: Values,
    /// Name of the object before the change.
    pub title: String,
    pub remark: Option<String>,
    /// The complete form, to save.
    pub fields: Fields,
}

impl Review {
    pub fn input(&self, name: &str) -> Option<&Input> {
        self.inputs.iter().find(|input| input.name == name)
    }
}

pub enum Refusal {
    /// The object to change does not exist, or not any more.
    Gone,
    /// Everything is already so.
    Nothing,
    /// (field, or nothing for the whole form; message)
    Mistakes(Vec<(String, String)>),
}

/// Checks a proposal as its page would, and writes nothing. `is_strict` refuses a value that
/// has no effect; otherwise it is left out, as on the page.
pub async fn review(
    kind: FormKind,
    page: &Page,
    db: &mut PgConnection,
    key: Option<&str>,
    proposed: &Values,
    is_strict: bool,
) -> Result<Result<Review, Refusal>, AppError> {
    if !kind.is_available(page) {
        return Ok(Err(Refusal::Gone));
    }
    with_form!(kind, F => {
        let base = match key {
            Some(key) => match found(F::find(page, db, key).await)? {
                Some(form) => form,
                None => return Ok(Err(Refusal::Gone)),
            },
            None => F::blank(page, proposed),
        };
        let inputs = F::inputs(page, db, key).await?;
        let mut mistakes = wrong_fields(page, &inputs, proposed);
        if !mistakes.is_empty() {
            return Ok(Err(Refusal::Mistakes(mistakes)));
        }
        let fields = merge(page, &inputs, &base, proposed);
        let verdict = F::check(page, db, key, &fields).await?;
        let of_fields = verdict.state.errors();
        mistakes.extend(of_fields.map(|(name, message)| (name.to_owned(), message.to_owned())));
        mistakes.extend(verdict.others.into_iter().map(|message| (String::new(), message)));
        if !mistakes.is_empty() {
            return Ok(Err(Refusal::Mistakes(mistakes)));
        }

        let present = canonical_values(page, &inputs, &base);
        let is_same = |name: &str, value: &str| {
            present.get(name).is_some_and(|present| present == value)
        };
        let mut kept = proposed.clone();
        for name in verdict.unused {
            if kept.get(name).is_some_and(|value| !is_same(name, value)) {
                kept.remove(name);
                mistakes.push((name.to_owned(), page.t("agent.problem.no_effect")));
            }
        }
        if is_strict && !mistakes.is_empty() {
            return Ok(Err(Refusal::Mistakes(mistakes)));
        }
        let effect = F::effect(page, db, key, &fields).await?;
        let all: Vec<String> = kept.keys().cloned().collect();
        let title = if key.is_some() {
            kept.retain(|name, value| !is_same(name, value));
            title(page, F::TITLE, &inputs, &present)
        } else {
            title(page, F::TITLE, &inputs, &canonical_fields(page, &inputs, &fields))
        };
        if key.is_some() && kept.is_empty() && !effect.acts_unchanged {
            return Ok(Err(Refusal::Nothing));
        }
        let (now, defaults) = if key.is_some() {
            let now = all.iter().filter_map(|name| present.get_key_value(name));
            (now.map(|(name, value)| (name.clone(), value.clone())).collect(), Values::new())
        } else {
            let replaced = effect.replaced.as_ref();
            let mut now = replaced.map(|old| canonical_values(page, &inputs, old));
            if let Some((now, old)) = now.as_mut().zip(replaced) {
                now.retain(|name, _| old.values().any(|(known, _)| known == name));
            }
            let mut defaults = present;
            defaults.retain(|name, value| {
                !kept.contains_key(name) && !value.is_empty() && value != "false"
            });
            (now.unwrap_or_default(), defaults)
        };
        let mut before = now.clone();
        before.retain(|name, _| key.is_none() || kept.contains_key(name));
        Ok(Ok(Review {
            inputs,
            proposed: kept,
            before,
            now,
            defaults,
            title,
            remark: effect.remark,
            fields,
        }))
    })
}

/// Writes what [`review`] accepted, in the transaction of the caller.
pub async fn save(
    kind: FormKind,
    context: &Context<'_>,
    db: &mut PgConnection,
    key: Option<&str>,
    fields: &Fields,
    answer: &Answer,
) -> Result<Outcome, AppError> {
    with_form!(kind, F => F::save(context, db, key, fields, answer).await)
}

/// Name of an object of the administration in the log of the changes. None for the others: their
/// changes are not in this log.
pub async fn log_name(
    kind: FormKind,
    page: &Page,
    db: &mut PgConnection,
    key: &str,
) -> Result<Option<String>, AppError> {
    with_form!(kind, F => F::log_name(page, db, key).await)
}

pub const fn is_fixed(input: &Input) -> bool {
    matches!(input.control, Control::Fixed(_))
}

/// Fields that do not exist, that cannot change, or whose stored value was tampered with.
fn wrong_fields(page: &Page, inputs: &[Input], proposed: &Values) -> Vec<(String, String)> {
    let problem = |(name, value): (&String, &String)| {
        let message = match inputs.iter().find(|input| input.name == name) {
            None => page.t("agent.problem.unknown_field"),
            Some(input) if is_fixed(input) => page.t("agent.problem.fixed_field"),
            Some(input) if !values::is_canonical(input, value) => page.t("form.bad_plain_number"),
            Some(_) => return None,
        };
        Some((name.clone(), message))
    };
    proposed.iter().filter_map(problem).collect()
}

/// The complete form, as the page would send it.
fn merge(page: &Page, inputs: &[Input], base: &FormState, proposed: &Values) -> Fields {
    let mut fields: Values = base
        .values()
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
    for input in inputs {
        if let Some(value) = proposed.get(input.name) {
            fields.insert(input.name.to_owned(), to_page(input, value, page.lang));
        }
    }
    Fields::new(fields)
}

fn canonical_values(page: &Page, inputs: &[Input], form: &FormState) -> Values {
    let value = |input: &Input| to_canonical(input, form.value(input.name), page.lang);
    let values = inputs
        .iter()
        .map(|input| (input.name.to_owned(), value(input)));
    values.collect()
}

fn canonical_fields(page: &Page, inputs: &[Input], fields: &Fields) -> Values {
    let value = |input: &Input| to_canonical(input, fields.get(input.name), page.lang);
    let values = inputs
        .iter()
        .map(|input| (input.name.to_owned(), value(input)));
    values.collect()
}

/// "Groceries, 45.90, December 2026, Partner1".
fn title(page: &Page, names: &[&str], inputs: &[Input], values: &Values) -> String {
    let parts = names.iter().filter_map(|name| {
        let input = inputs.iter().find(|input| input.name == *name)?;
        let value = values.get(*name).filter(|value| !value.is_empty())?;
        Some(readable(page, input, value))
    });
    parts.collect::<Vec<_>>().join(", ")
}
