//! Adding, changing and deleting an object: the same steps for all of them. Each kind of object
//! says how it is read, checked and written; the change log, the messages and the page are here.

use std::future::Future;

use askama::{Template, filters::Safe};
use axum::{
    extract::{Path, Query, State},
    response::Response,
};
use sqlx::PgConnection;
use tower_sessions::Session;

use super::list::{self, List};
use crate::{
    db::admin::changes::{self, Action, NewChange},
    state::AppState,
    web::{
        error::AppError,
        flash::{self, Message},
        form::{Fields, FormReader, FormState, Submission},
        page::{Page, go_to, render},
        routes::RouteSet,
    },
};

/// Addresses of a kind of object, made by `paths!`.
pub struct Paths {
    pub list: &'static str,
    pub new: &'static str,
    pub object: &'static str,
    pub delete: &'static str,
}

macro_rules! paths {
    ($list:literal) => {
        $crate::web::admin::editor::Paths {
            list: $list,
            new: concat!($list, "/new"),
            object: concat!($list, "/{key}"),
            delete: concat!($list, "/{key}/delete"),
        }
    };
}
pub(super) use paths;

impl Paths {
    pub fn object(&self, key: impl std::fmt::Display) -> String {
        format!("{}/{key}", self.list)
    }

    pub fn delete(&self, key: impl std::fmt::Display) -> String {
        format!("{}/{key}/delete", self.list)
    }
}

/// Who asks, and in which language.
pub struct Context<'a> {
    pub state: &'a AppState,
    pub page: &'a Page,
}

impl Context<'_> {
    pub fn user_id(&self) -> Result<i64, AppError> {
        self.page.user_id()
    }
}

/// An object as stored.
pub struct Object {
    pub name: String,
    pub form: FormState,
}

/// What was written.
pub struct Saved {
    /// The end of its address.
    pub key: String,
    /// Fields changed that the form cannot show, such as a password.
    pub hidden_changes: Vec<&'static str>,
    /// Said once more after "saved".
    pub warning: Option<String>,
    /// A secret that exists only now: the answer shows it, and nothing keeps it.
    pub shown_once: Option<String>,
}

impl Saved {
    pub fn new(key: impl ToString) -> Self {
        Self {
            key: key.to_string(),
            hidden_changes: Vec::new(),
            warning: None,
            shown_once: None,
        }
    }
}

pub enum Deletion {
    Done,
    /// Why not, as a sentence.
    Refused(String),
}

/// The rights: what the pages of a kind of object allow.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Abilities {
    pub add: bool,
    pub change: bool,
    pub delete: bool,
}

impl Abilities {
    pub const ALL: Self = Self {
        add: true,
        change: true,
        delete: true,
    };
    pub const CHANGE: Self = Self {
        add: false,
        change: true,
        delete: false,
    };
    pub const DELETE: Self = Self {
        add: false,
        change: false,
        delete: true,
    };
}

pub trait Editor: 'static {
    const PATHS: Paths;
    /// In the change log and in the names of the texts.
    const SUBJECT: &'static str;
    const ABILITIES: Abilities = Abilities::ALL;
    /// Field that shows "already exists".
    const UNIQUE_FIELD: &'static str = "name";
    /// The form can carry a picture.
    const HAS_FILE: bool = false;

    fn list(
        context: &Context<'_>,
        db: &mut PgConnection,
        query: &Fields,
    ) -> impl Future<Output = Result<List, AppError>> + Send;

    /// None when there is no such object.
    fn load(
        page: &Page,
        db: &mut PgConnection,
        key: &str,
    ) -> impl Future<Output = Result<Option<Object>, AppError>> + Send;

    /// Form of a new object. `query` is the end of the address.
    fn blank(_page: &Page, _query: &Fields) -> FormState {
        FormState::default()
    }

    /// Fields of the page. `key` is None for a new object.
    fn sections(
        _page: &Page,
        _db: &mut PgConnection,
        _key: Option<&str>,
    ) -> impl Future<Output = Result<Vec<Section>, AppError>> + Send {
        async { Ok(Vec::new()) }
    }

    /// Reads and checks the form, then writes. None when a field is wrong: the form says which.
    fn save(
        _context: &Context<'_>,
        _db: &mut PgConnection,
        _key: Option<&str>,
        _form: &mut FormReader<'_>,
        _file: Option<Vec<u8>>,
    ) -> impl Future<Output = Result<Option<Saved>, AppError>> + Send {
        async { Err(AppError::NotFound) }
    }

    fn delete(
        _context: &Context<'_>,
        _db: &mut PgConnection,
        _key: &str,
    ) -> impl Future<Output = Result<Deletion, AppError>> + Send {
        async { Err(AppError::NotFound) }
    }
}

/// An object whose form can be checked without writing anything, as for a proposal of an agent.
pub trait Checked: Editor {
    type Input: Send;

    /// None when a field is wrong: the form says which.
    fn read(
        page: &Page,
        db: &mut PgConnection,
        key: Option<&str>,
        form: &mut FormReader<'_>,
    ) -> impl Future<Output = Result<Option<Self::Input>, AppError>> + Send;
}

// ----- Form -----

pub struct Section {
    pub title: String,
    pub text: String,
    pub inputs: Vec<Input>,
}

impl Section {
    /// Without a title.
    pub const fn new(inputs: Vec<Input>) -> Self {
        Self {
            title: String::new(),
            text: String::new(),
            inputs,
        }
    }

    pub const fn titled(title: String, inputs: Vec<Input>) -> Self {
        Self {
            title,
            text: String::new(),
            inputs,
        }
    }
}

pub struct Choice {
    pub value: String,
    pub label: String,
    /// A drawing shown before the label.
    pub drawing: Option<Safe<&'static str>>,
}

impl Choice {
    pub fn new(value: impl ToString, label: String) -> Self {
        Self {
            value: value.to_string(),
            label,
            drawing: None,
        }
    }
}

pub enum Control {
    Text {
        max: usize,
    },
    /// An amount, a price, a rate.
    Decimal,
    Whole,
    Password,
    Date,
    Month,
    Color,
    Checkbox,
    Select(Vec<Choice>),
    /// The same, all visible.
    Radio(Vec<Choice>),
    Picture,
    /// Shown, not changed.
    Fixed(String),
    /// Made by our own code, never something typed.
    Drawing(Safe<String>),
}

pub struct Input {
    pub name: &'static str,
    pub label: String,
    pub help: String,
    pub control: Control,
    /// Its label is bold: an agent filled it.
    pub is_marked: bool,
}

impl Input {
    /// The label is the text `admin.field.<name>`.
    pub fn new(page: &Page, name: &'static str, control: Control) -> Self {
        Self::labelled(name, page.field_name(name), control)
    }

    pub const fn labelled(name: &'static str, label: String, control: Control) -> Self {
        Self {
            name,
            label,
            help: String::new(),
            control,
            is_marked: false,
        }
    }

    #[must_use]
    pub fn help(mut self, text: String) -> Self {
        self.help = text;
        self
    }
}

/// A list to choose from: codes, and the names that `name` gives them.
pub fn choices<T: Copy>(
    values: &[T],
    code: impl Fn(T) -> &'static str,
    name: impl Fn(T) -> String,
) -> Vec<Choice> {
    let choice = |value: &T| Choice::new(code(*value), name(*value));
    values.iter().map(choice).collect()
}

#[derive(Template)]
#[template(path = "admin/form.html")]
struct FormPage {
    page: Page,
    subject: &'static str,
    list_address: &'static str,
    /// None for a new object.
    name: Option<String>,
    delete_address: Option<String>,
    sections: Vec<Section>,
    form: FormState,
    has_file: bool,
}

#[derive(Template)]
#[template(path = "admin/delete.html")]
struct DeletePage {
    page: Page,
    subject: &'static str,
    list_address: &'static str,
    name: String,
}

#[derive(Template)]
#[template(path = "admin/shown_once.html")]
struct SecretPage {
    page: Page,
    subject: &'static str,
    list_address: &'static str,
    name: String,
    secret: String,
}

// ----- Handlers -----

pub fn add_routes<E: Editor>(mut routes: RouteSet) -> RouteSet {
    let paths = &E::PATHS;
    routes = routes.get(paths.list, show_list::<E>);
    if E::ABILITIES.add {
        routes = routes
            .get(paths.new, show_new::<E>)
            .post(paths.new, create::<E>);
    }
    if E::ABILITIES.change {
        routes = routes
            .get(paths.object, show_object::<E>)
            .post(paths.object, update::<E>);
    }
    if E::ABILITIES.delete {
        routes = routes
            .get(paths.delete, ask_delete::<E>)
            .post(paths.delete, delete::<E>);
    }
    routes
}

async fn show_list<E: Editor>(
    State(state): State<AppState>,
    page: Page,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let context = Context {
        state: &state,
        page: &page,
    };
    let mut db = state.db.acquire().await?;
    let mut list = E::list(&context, &mut db, &query).await?;
    if E::ABILITIES.add {
        list.new_address = Some(E::PATHS.new.to_owned());
    }
    list::show(page, list)
}

async fn show_new<E: Editor>(
    State(state): State<AppState>,
    page: Page,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let form = E::blank(&page, &query);
    show_form::<E>(&state, page, None, form).await
}

async fn create<E: Editor>(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    submission: Submission,
) -> Result<Response, AppError> {
    save::<E>(&state, page, &session, None, submission).await
}

async fn show_object<E: Editor>(
    State(state): State<AppState>,
    page: Page,
    Path(key): Path<String>,
) -> Result<Response, AppError> {
    let object = find::<E>(&state, &page, &key).await?;
    show_form::<E>(&state, page, Some((key, object.name)), object.form).await
}

async fn update<E: Editor>(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Path(key): Path<String>,
    submission: Submission,
) -> Result<Response, AppError> {
    save::<E>(&state, page, &session, Some(key), submission).await
}

async fn find<E: Editor>(state: &AppState, page: &Page, key: &str) -> Result<Object, AppError> {
    let mut db = state.db.acquire().await?;
    let object = E::load(page, &mut db, key).await?;
    object.ok_or(AppError::NotFound)
}

/// `known` is the key and the name of the object, None for a new one.
async fn show_form<E: Editor>(
    state: &AppState,
    page: Page,
    known: Option<(String, String)>,
    form: FormState,
) -> Result<Response, AppError> {
    let key = known.as_ref().map(|(key, _)| key.as_str());
    let mut db = state.db.acquire().await?;
    let sections = E::sections(&page, &mut db, key).await?;
    drop(db);
    render(&FormPage {
        subject: E::SUBJECT,
        list_address: E::PATHS.list,
        delete_address: key
            .filter(|_| E::ABILITIES.delete)
            .map(|key| E::PATHS.delete(key)),
        name: known.map(|(_, name)| name),
        sections,
        form,
        has_file: E::HAS_FILE,
        page,
    })
}

async fn save<E: Editor>(
    state: &AppState,
    page: Page,
    session: &Session,
    key: Option<String>,
    submission: Submission,
) -> Result<Response, AppError> {
    let context = Context { state, page: &page };
    let mut tx = state.db.begin().await?;
    let before = match &key {
        Some(key) => {
            let object = E::load(&page, &mut tx, key).await?;
            Some(object.ok_or(AppError::NotFound)?)
        }
        None => None,
    };
    let mut form = FormReader::new(page.lang, &submission.fields);
    let saved = E::save(
        &context,
        &mut tx,
        key.as_deref(),
        &mut form,
        submission.file,
    )
    .await;
    match saved {
        Ok(Some(saved)) if form.state.is_valid() => {
            let after = E::load(&page, &mut tx, &saved.key).await?;
            let after = after.ok_or(AppError::NotFound)?;
            let mut changed = after.form.changed_from(
                before
                    .as_ref()
                    .map_or(&FormState::default(), |old| &old.form),
            );
            changed.extend(&saved.hidden_changes);
            if before.is_none() || !changed.is_empty() {
                let action = if before.is_none() {
                    Action::Created
                } else {
                    Action::Changed
                };
                let change = NewChange {
                    fields: changed.into_iter().map(str::to_owned).collect(),
                    ..NewChange::new(action, E::SUBJECT, &after.name)
                };
                changes::record(&mut tx, context.user_id()?, &change).await?;
            }
            tx.commit().await?;
            if let Some(secret) = saved.shown_once {
                // No redirection: a message for the next page would be stored in the session.
                return render(&SecretPage {
                    page,
                    subject: E::SUBJECT,
                    list_address: E::PATHS.list,
                    name: after.name,
                    secret,
                });
            }
            let text = page.with("admin.saved_object", "name", &after.name);
            flash::add(session, Message::success(text)).await?;
            if let Some(warning) = saved.warning {
                flash::add(session, Message::error(warning)).await?;
            }
            return Ok(go_to(E::PATHS.list));
        }
        Ok(_) => {}
        Err(error) if is_violation(&error, sqlx::error::ErrorKind::UniqueViolation) => {
            form.refuse(E::UNIQUE_FIELD, page.t("admin.problem.duplicate"));
        }
        // Chosen in a list, then deleted by someone else a moment ago.
        Err(error) if is_violation(&error, sqlx::error::ErrorKind::ForeignKeyViolation) => {
            form.refuse(E::UNIQUE_FIELD, page.t("admin.problem.gone"));
        }
        Err(error) => return Err(error),
    }
    drop(tx);
    let known = key.zip(before.map(|object| object.name));
    show_form::<E>(state, page, known, form.state).await
}

pub(crate) fn is_violation(error: &AppError, kind: sqlx::error::ErrorKind) -> bool {
    let AppError::Internal(error) = error else {
        return false;
    };
    let error = error.downcast_ref::<sqlx::Error>();
    let error = error.and_then(sqlx::Error::as_database_error);
    error.is_some_and(|error| error.kind() == kind)
}

async fn ask_delete<E: Editor>(
    State(state): State<AppState>,
    page: Page,
    Path(key): Path<String>,
) -> Result<Response, AppError> {
    let object = find::<E>(&state, &page, &key).await?;
    render(&DeletePage {
        page,
        subject: E::SUBJECT,
        list_address: E::PATHS.list,
        name: object.name,
    })
}

async fn delete<E: Editor>(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Path(key): Path<String>,
) -> Result<Response, AppError> {
    let context = Context {
        state: &state,
        page: &page,
    };
    let mut tx = state.db.begin().await?;
    let object = E::load(&page, &mut tx, &key).await?;
    let object = object.ok_or(AppError::NotFound)?;
    let deletion = match E::delete(&context, &mut tx, &key).await {
        Err(error) if is_violation(&error, sqlx::error::ErrorKind::ForeignKeyViolation) => {
            Deletion::Refused(page.with("admin.problem.still_used", "name", &object.name))
        }
        other => other?,
    };
    let message = match deletion {
        Deletion::Done => {
            let change = NewChange::new(Action::Deleted, E::SUBJECT, &object.name);
            changes::record(&mut tx, context.user_id()?, &change).await?;
            tx.commit().await?;
            Message::success(page.with("admin.deleted_object", "name", &object.name))
        }
        Deletion::Refused(reason) => Message::error(reason),
    };
    flash::add(&session, message).await?;
    Ok(go_to(E::PATHS.list))
}
