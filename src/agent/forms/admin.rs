//! Forms of the administration. Their icons are left out: a picture cannot be judged in a list
//! of values.

use std::marker::PhantomData;

use sqlx::PgConnection;

pub(super) use crate::web::admin::{
    budget::{Categories, RecurringEntries},
    tax_parameters::TaxParameters,
    wealth::{Accounts, Assets},
};

use super::{Outcome, Proposable, Verdict};
use crate::{
    db::{agent::Values, budget::subscriptions::Answer},
    web::{
        admin::editor::{Checked, Context, Input},
        error::AppError,
        form::{Fields, FormReader, FormState},
        page::Page,
    },
};

pub(super) struct Admin<E>(PhantomData<E>);

pub(super) trait Titled: Checked {
    const TITLE: &'static [&'static str] = &["name"];
}

impl Titled for Categories {}
impl Titled for Accounts {}
impl Titled for Assets {}

impl Titled for RecurringEntries {
    const TITLE: &'static [&'static str] = &["category", "amount", "frequency", "member"];
}

impl Titled for TaxParameters {
    const TITLE: &'static [&'static str] = &["parameter", "year"];
}

const ICON_INPUTS: [&str; 5] = [
    "present_icon",
    "icon_choice",
    "logo_file",
    "remove_logo",
    "pictogram",
];

impl<E: Titled> Proposable for Admin<E> {
    const TITLE: &'static [&'static str] = E::TITLE;

    async fn inputs(
        page: &Page,
        db: &mut PgConnection,
        key: Option<&str>,
    ) -> Result<Vec<Input>, AppError> {
        let sections = E::sections(page, db, key).await?.into_iter();
        let inputs = sections.flat_map(|section| section.inputs);
        Ok(inputs
            .filter(|input| !ICON_INPUTS.contains(&input.name))
            .collect())
    }

    async fn find(
        page: &Page,
        db: &mut PgConnection,
        key: &str,
    ) -> Result<Option<FormState>, AppError> {
        Ok(E::load(page, db, key).await?.map(|object| object.form))
    }

    async fn log_name(
        page: &Page,
        db: &mut PgConnection,
        key: &str,
    ) -> Result<Option<String>, AppError> {
        Ok(E::load(page, db, key).await?.map(|object| object.name))
    }

    fn blank(page: &Page, _proposed: &Values) -> FormState {
        E::blank(page, &Fields::default())
    }

    async fn check(
        page: &Page,
        db: &mut PgConnection,
        key: Option<&str>,
        fields: &Fields,
    ) -> Result<Verdict, AppError> {
        let mut form = FormReader::new(page.lang, fields);
        E::read(page, db, key, &mut form).await?;
        Ok(Verdict {
            state: form.state,
            ..Verdict::default()
        })
    }

    async fn save(
        context: &Context<'_>,
        db: &mut PgConnection,
        key: Option<&str>,
        fields: &Fields,
        _answer: &Answer,
    ) -> Result<Outcome, AppError> {
        let mut form = FormReader::new(context.page.lang, fields);
        let saved = E::save(context, db, key, &mut form, None).await?;
        Ok(saved.map_or(Outcome::Gone, |saved| Outcome::Done(saved.key)))
    }
}
