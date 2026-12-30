//! Entry page: a form, then the entries of the month, expected ones first.

use askama::Template;
use axum::{
    Form, RequestExt,
    extract::{FromRequest, Path, Query, Request, State},
    http::{HeaderValue, StatusCode},
    response::{IntoResponse, Response},
};
use jiff::civil::Date;
use rust_decimal::Decimal;
use tower_sessions::Session;

use super::{Tab, by_group, delete_question, entry_address, go_to, is_htmx, month, month_address};
use crate::{
    db::{
        budget::{
            categories::{self, CategoryChoice, GroupColors},
            entries::{self, BudgetEntry, EntryInput, EntryRef},
        },
        members::{self, Member},
    },
    domain::dates::{next_month, previous_month},
    i18n::Lang,
    state::AppState,
    web::{
        error::AppError,
        flash::{self, Message},
        form::{Fields, FormReader, FormState, read_amount},
        page::{Page, month_code, render},
    },
};

pub const NOTE_LENGTH: usize = 200;

struct EntryForm {
    state: FormState,
    groups: Vec<(String, Vec<CategoryChoice>)>,
    members: Vec<Member>,
    /// Address of the entry being changed. None for a new one.
    editing: Option<String>,
    is_month_locked: bool,
    was_expected: bool,
    /// Month page to go back to.
    return_month: Option<Date>,
    cancel_address: String,
    /// Not on a form put in the page afterwards: the page would jump to it.
    takes_focus: bool,
}

/// An amount refused by "Adjust".
struct RefusedAmount {
    entry: EntryRef,
    typed: String,
    error: String,
}

struct EntryList {
    month: Date,
    previous: Date,
    next: Date,
    editing: Option<EntryRef>,
    colors: GroupColors,
    expected: Vec<BudgetEntry>,
    actual: Vec<BudgetEntry>,
    refused: Option<RefusedAmount>,
}

impl EntryList {
    fn is_editing(&self, entry: &BudgetEntry) -> bool {
        self.editing.is_some_and(|editing| entry.is(&editing))
    }

    fn refusal(&self, entry: &BudgetEntry) -> Option<&RefusedAmount> {
        self.refused
            .as_ref()
            .filter(|refused| entry.is(&refused.entry))
    }
}

#[derive(Template)]
#[template(path = "budget/entry.html")]
struct EntryPage {
    page: Page,
    list: EntryList,
    form: EntryForm,
}

/// Part of the page that HTMX replaces.
#[derive(Template)]
#[template(path = "budget/entry_part.html")]
struct EntryPart {
    page: Page,
    list: EntryList,
    /// Set when the form of the page must change too.
    form: Option<EntryForm>,
    with_month_choice: bool,
}

#[derive(Template)]
#[template(path = "budget/entry_delete.html")]
struct DeletePage {
    page: Page,
    entry: BudgetEntry,
    return_month: Option<Date>,
    cancel_address: String,
}

fn read_entry(text: &str) -> Result<EntryRef, AppError> {
    text.parse().map_err(|_| AppError::NotFound)
}

async fn load_list(
    state: &AppState,
    month: Date,
    editing: Option<EntryRef>,
) -> Result<EntryList, AppError> {
    let mut db = state.db.acquire().await?;
    let entries = entries::of_month(&mut db, month, state.today()).await?;
    drop(db);
    let (expected, mut actual): (Vec<_>, Vec<_>) =
        entries.into_iter().partition(BudgetEntry::is_expected);
    actual.sort_by_key(|entry| entry.recency);
    Ok(EntryList {
        month,
        previous: previous_month(month),
        next: next_month(month),
        editing,
        colors: categories::group_colors(&state.db).await?,
        expected,
        actual,
        refused: None,
    })
}

async fn new_form(
    state: &AppState,
    values: FormState,
    choices: Vec<CategoryChoice>,
) -> Result<EntryForm, AppError> {
    Ok(EntryForm {
        state: values,
        groups: by_group(choices),
        members: members::all(&state.db).await?,
        editing: None,
        is_month_locked: false,
        was_expected: false,
        return_month: None,
        cancel_address: String::new(),
        takes_focus: true,
    })
}

/// Empty form. The month and the member are the ones of the previous entry, or else the current
/// month and the member of the user.
async fn empty_form(
    state: &AppState,
    page: &Page,
    month: Date,
    member: Option<i64>,
) -> Result<EntryForm, AppError> {
    let members = members::all(&state.db).await?;
    let member = match member.filter(|id| members.iter().any(|member| member.id == *id)) {
        Some(member) => Some(member),
        None => members::of_user(&state.db, page.user_id()?).await?,
    };
    let values = FormState::new([
        ("month", month_code(month)),
        (
            "member",
            member.map(|id| id.to_string()).unwrap_or_default(),
        ),
    ]);
    let choices = categories::choices(&state.db, None, false).await?;
    new_form(state, values, choices).await
}

/// The form of an entry that exists.
pub fn values(lang: Lang, entry: &BudgetEntry) -> FormState {
    FormState::new([
        ("amount", lang.typed_amount(entry.amount)),
        ("category", entry.category_id.to_string()),
        ("member", entry.member_id.to_string()),
        ("month", month_code(entry.month)),
        ("note", entry.note.clone()),
    ])
}

/// What was typed. None when a field is wrong: the state then says why.
pub fn read_form(
    lang: Lang,
    fields: &Fields,
    choices: &[CategoryChoice],
    members: &[Member],
    locked_month: Option<Date>,
) -> (FormState, Option<EntryInput>) {
    let mut form = FormReader::new(lang, fields);
    let amount = form.amount("amount");
    if amount == Some(Decimal::ZERO) {
        form.refuse("amount", lang.text("form.amount_is_zero"));
    }
    let category_id = form.choice_or("category", "form.pick_active_category", |typed| {
        let found = choices.iter().find(|c| c.id.to_string() == typed);
        found.map(|category| category.id)
    });
    let member_id = form.choice("member", |typed| {
        let found = members.iter().find(|m| m.id.to_string() == typed);
        found.map(|member| member.id)
    });
    let month = match locked_month {
        // A disabled field is not sent.
        Some(locked) if fields.get("month").is_empty() => {
            form.state.set("month", month_code(locked));
            Some(locked)
        }
        _ => form.month("month"),
    };
    if locked_month.is_some() && month.is_some() && month != locked_month {
        form.refuse("month", lang.text("budget.entry.month_is_locked"));
    }
    let note = form.text("note", NOTE_LENGTH);
    let state = form.state;
    if !state.is_valid() {
        return (state, None);
    }
    let input = amount.zip(category_id).zip(member_id).zip(month).map(
        |(((amount, category_id), member_id), month)| EntryInput {
            amount,
            category_id,
            member_id,
            month,
            note,
        },
    );
    (state, input)
}

/// Moved to another month, the entry would come back: the recurring entry would add it again.
pub fn locked_month(entry: &BudgetEntry) -> Option<Date> {
    entry.recurring_entry_id.map(|_| entry.month)
}

fn category_name(choices: &[CategoryChoice], id: i64) -> &str {
    let found = choices.iter().find(|choice| choice.id == id);
    found.map_or("", |choice| &choice.name)
}

/// "Entry saved: Groceries, 600.00 (December 2026)."
fn entry_message(lang: Lang, key: &str, input: &EntryInput, category: &str) -> Message {
    Message::success(lang.text_with(
        key,
        &[
            ("category", category),
            ("amount", &lang.money(input.amount)),
            ("month", &lang.month_year(input.month)),
        ],
    ))
}

pub async fn show(
    State(state): State<AppState>,
    page: Page,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let month = query.month("month");
    let month = month.unwrap_or_else(|| state.today().first_of_month());
    render(&EntryPage {
        form: empty_form(&state, &page, month, query.number("member")).await?,
        list: load_list(&state, month, None).await?,
        page,
    })
}

pub async fn add(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Form(fields): Form<Fields>,
) -> Result<Response, AppError> {
    let choices = categories::choices(&state.db, None, false).await?;
    let members = members::all(&state.db).await?;
    let (values, input) = read_form(page.lang, &fields, &choices, &members, None);
    let Some(input) = input else {
        let month = fields.month("month");
        let month = month.unwrap_or_else(|| state.today().first_of_month());
        return render(&EntryPage {
            form: new_form(&state, values, choices).await?,
            list: load_list(&state, month, None).await?,
            page,
        });
    };
    entries::add(&state.db, &input, page.user_id()?).await?;
    let category = category_name(&choices, input.category_id);
    let message = entry_message(page.lang, "budget.entry.saved", &input, category);
    flash::add(&session, message).await?;
    // Another page after the form: reloading it does not add the entry again. The month and the
    // member stay, to type several entries in a row.
    Ok(go_to(&format!(
        "/budget?month={}&member={}",
        month_code(input.month),
        input.member_id
    )))
}

/// The list alone, when the month of the form changes. An incomplete month changes nothing.
pub async fn list(
    State(state): State<AppState>,
    page: Page,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let Some(month) = query.month("month") else {
        return Ok(StatusCode::NO_CONTENT.into_response());
    };
    let editing = query.get("editing").parse().ok();
    render(&EntryPart {
        list: load_list(&state, month, editing).await?,
        page,
        form: None,
        with_month_choice: true,
    })
}

/// Deleted meanwhile, by the other person or in another tab.
async fn entry_is_gone(
    page: &Page,
    session: &Session,
    return_month: Option<Date>,
) -> Result<Response, AppError> {
    let message = Message::error(page.t("budget.entry.gone"));
    flash::add(session, message).await?;
    Ok(go_to(
        &return_month.map_or_else(|| "/budget".to_owned(), month_address),
    ))
}

fn cancel_address(return_month: Option<Date>, month: Date, today: Date) -> String {
    return_month.map_or_else(|| entry_address(month, today), month_address)
}

pub async fn edit(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Path(entry): Path<String>,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let reference = read_entry(&entry)?;
    let return_month = query.month("return_month");
    let mut db = state.db.acquire().await?;
    let Some(known) = entries::find(&mut db, reference, state.today()).await? else {
        return entry_is_gone(&page, &session, return_month).await;
    };
    drop(db);
    let values = values(page.lang, &known);
    let choices = categories::choices(&state.db, Some(known.category_id), false).await?;
    let form = new_form(&state, values, choices).await?;
    render(&EntryPage {
        form: edit_form(form, reference, &known, return_month, state.today()),
        list: load_list(&state, known.month, Some(reference)).await?,
        page,
    })
}

fn edit_form(
    form: EntryForm,
    reference: EntryRef,
    known: &BudgetEntry,
    return_month: Option<Date>,
    today: Date,
) -> EntryForm {
    EntryForm {
        editing: Some(reference.to_string()),
        is_month_locked: known.recurring_entry_id.is_some(),
        was_expected: known.is_expected(),
        return_month,
        cancel_address: cancel_address(return_month, known.month, today),
        ..form
    }
}

/// Saves the changes. An expected entry becomes an actual one, as with "Confirm".
pub async fn update(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Path(entry): Path<String>,
    Form(fields): Form<Fields>,
) -> Result<Response, AppError> {
    let reference = read_entry(&entry)?;
    let return_month = fields.month("return_month");
    let today = state.today();
    let members = members::all(&state.db).await?;
    let mut tx = state.db.begin().await?;
    let Some((id, known)) = entries::lock(&mut tx, reference, today).await? else {
        return entry_is_gone(&page, &session, return_month).await;
    };
    let choices = categories::choices(&mut *tx, Some(known.category_id), false).await?;
    let locked_month = locked_month(&known);
    let (values, input) = read_form(page.lang, &fields, &choices, &members, locked_month);
    let Some(input) = input else {
        tx.rollback().await?;
        let typed_month = fields.month("month").filter(|_| locked_month.is_none());
        let form = new_form(&state, values, choices).await?;
        return render(&EntryPage {
            form: edit_form(form, reference, &known, return_month, today),
            list: load_list(&state, typed_month.unwrap_or(known.month), Some(reference)).await?,
            page,
        });
    };
    entries::update(&mut tx, id, &input, page.user_id()?).await?;
    tx.commit().await?;
    let key = if input.month != known.month {
        "budget.entry.moved"
    } else if known.is_expected() {
        "budget.entry.confirmed"
    } else {
        "budget.entry.changed"
    };
    let category = category_name(&choices, input.category_id);
    flash::add(&session, entry_message(page.lang, key, &input, category)).await?;
    Ok(go_to(&cancel_address(return_month, input.month, today)))
}

/// A button of the list: who sent what, and how.
pub struct Action {
    page: Page,
    session: Session,
    is_htmx: bool,
    fields: Fields,
}

impl FromRequest<AppState> for Action {
    type Rejection = Response;

    async fn from_request(mut request: Request, state: &AppState) -> Result<Self, Response> {
        let page = request.extract_parts::<Page>().await;
        let session = request.extract_parts::<Session>().await;
        let is_htmx = is_htmx(request.headers());
        let Form(fields) = Form::from_request(request, state)
            .await
            .map_err(IntoResponse::into_response)?;
        Ok(Self {
            page: page.map_err(IntoResponse::into_response)?,
            session: session.map_err(IntoResponse::into_response)?,
            is_htmx,
            fields,
        })
    }
}

impl Action {
    fn is_editing(&self, reference: EntryRef, known: Option<&BudgetEntry>) -> bool {
        self.fields.get("editing").parse().is_ok_and(|editing| {
            editing == reference || known.is_some_and(|known| known.is(&editing))
        })
    }

    /// With HTMX, only the entries of the month are sent; otherwise the whole page is opened
    /// again.
    async fn answer(
        mut self,
        state: &AppState,
        month: Date,
        outcome: Outcome,
    ) -> Result<Response, AppError> {
        let today = state.today();
        if !self.is_htmx {
            if let Some(message) = outcome.message {
                flash::add(&self.session, message).await?;
            }
            return Ok(go_to(&entry_address(month, today)));
        }
        let editing = self.fields.get("editing").parse().ok();
        let mut list = load_list(state, month, editing.filter(|_| !outcome.resets_form)).await?;
        list.refused = outcome.refused;
        self.page.messages = outcome.message.into_iter().collect();
        if !outcome.resets_form {
            return render(&EntryPart {
                page: self.page,
                list,
                form: None,
                with_month_choice: false,
            });
        }
        let form = empty_form(state, &self.page, month, None).await?;
        let mut response = render(&EntryPart {
            page: self.page,
            list,
            form: Some(EntryForm {
                takes_focus: false,
                ..form
            }),
            with_month_choice: true,
        })?;
        // The address of the entry that is gone must not stay in the address bar.
        let address = HeaderValue::from_str(&entry_address(month, today))
            .map_err(|error| AppError::Internal(error.into()))?;
        response.headers_mut().insert("hx-replace-url", address);
        Ok(response)
    }
}

#[derive(Default)]
struct Outcome {
    /// The entry being edited is gone: its form becomes the one of a new entry.
    resets_form: bool,
    message: Option<Message>,
    refused: Option<RefusedAmount>,
}

/// Only an entry still expected can be confirmed, adjusted or skipped.
async fn lock_expected(
    db: &mut sqlx::PgConnection,
    reference: EntryRef,
    today: Date,
) -> Result<(i64, BudgetEntry), AppError> {
    let found = entries::lock(db, reference, today).await?;
    found
        .filter(|(_, known)| known.is_expected())
        .ok_or(AppError::NotFound)
}

pub async fn confirm(
    State(state): State<AppState>,
    Path(entry): Path<String>,
    action: Action,
) -> Result<Response, AppError> {
    let mut tx = state.db.begin().await?;
    let (id, known) = lock_expected(&mut tx, read_entry(&entry)?, state.today()).await?;
    entries::confirm(&mut tx, id, known.amount, action.page.user_id()?).await?;
    tx.commit().await?;
    action.answer(&state, known.month, Outcome::default()).await
}

/// Another amount than the expected one, then confirmed.
pub async fn adjust(
    State(state): State<AppState>,
    Path(entry): Path<String>,
    action: Action,
) -> Result<Response, AppError> {
    let reference = read_entry(&entry)?;
    let page = &action.page;
    let mut tx = state.db.begin().await?;
    let (id, known) = lock_expected(&mut tx, reference, state.today()).await?;
    let typed = action.fields.get("amount");
    let error = match read_amount(page.lang, typed) {
        Ok(amount) if !amount.is_zero() => {
            entries::confirm(&mut tx, id, amount, page.user_id()?).await?;
            tx.commit().await?;
            return action.answer(&state, known.month, Outcome::default()).await;
        }
        Ok(_) => page.t("form.amount_is_zero"),
        Err(error) => error,
    };
    tx.rollback().await?;
    // With HTMX, the error is under the field.
    let message = (!action.is_htmx).then(|| {
        let values = [
            ("category", known.category_name.as_str()),
            ("error", error.as_str()),
        ];
        Message::error(page.lang.text_with("budget.entry.not_adjusted", &values))
    });
    let outcome = Outcome {
        refused: Some(RefusedAmount {
            entry: reference,
            typed: typed.to_owned(),
            error,
        }),
        message,
        resets_form: false,
    };
    action.answer(&state, known.month, outcome).await
}

/// "Not this month".
pub async fn skip(
    State(state): State<AppState>,
    Path(entry): Path<String>,
    action: Action,
) -> Result<Response, AppError> {
    let reference = read_entry(&entry)?;
    let mut tx = state.db.begin().await?;
    let (id, known) = lock_expected(&mut tx, reference, state.today()).await?;
    entries::skip(&mut tx, id).await?;
    tx.commit().await?;
    let outcome = Outcome {
        resets_form: action.is_editing(reference, Some(&known)),
        ..Outcome::default()
    };
    action.answer(&state, known.month, outcome).await
}

/// Confirmation page, for a browser without JavaScript.
pub async fn ask_delete(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Path(entry): Path<String>,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let reference = read_entry(&entry)?;
    let return_month = query.month("return_month");
    let mut db = state.db.acquire().await?;
    let Some(entry) = entries::find(&mut db, reference, state.today()).await? else {
        return entry_is_gone(&page, &session, return_month).await;
    };
    render(&DeletePage {
        cancel_address: cancel_address(return_month, entry.month, state.today()),
        page,
        entry,
        return_month,
    })
}

/// Deletes an entry, or skips it when it comes from a recurring entry: deleted, it would come
/// back. From the month page, the answer is the panel of the month, calculated again.
pub async fn delete(
    State(state): State<AppState>,
    Path(entry): Path<String>,
    mut action: Action,
) -> Result<Response, AppError> {
    let reference = read_entry(&entry)?;
    let today = state.today();
    let mut tx = state.db.begin().await?;
    let found = entries::lock(&mut tx, reference, today).await?;
    let (month, message) = match &found {
        None => {
            let month = action.fields.month("shown_month");
            let message = Message::error(action.page.t("budget.entry.gone"));
            (month.unwrap_or_else(|| today.first_of_month()), message)
        }
        Some((id, known)) => {
            entries::remove(&mut tx, *id, known).await?;
            let key = if known.is_expected() {
                "budget.entry.skipped"
            } else {
                "budget.entry.deleted"
            };
            (known.month, Message::success(action.page.t(key)))
        }
    };
    tx.commit().await?;
    let Some(return_month) = action.fields.month("return_month") else {
        let known = found.as_ref().map(|(_, known)| known);
        let outcome = Outcome {
            resets_form: action.is_editing(reference, known),
            message: Some(message),
            refused: None,
        };
        return action.answer(&state, month, outcome).await;
    };
    if !action.is_htmx {
        flash::add(&action.session, message).await?;
        return Ok(go_to(&month_address(return_month)));
    }
    action.page.messages = vec![message];
    month::render_panel(&state, action.page, return_month, &action.fields).await
}
