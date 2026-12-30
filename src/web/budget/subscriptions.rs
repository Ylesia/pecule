//! Subscriptions: list, form, follow a recurring entry, detail, cancel, delete.

use askama::Template;
use axum::{
    Form,
    extract::{Path, Query, State},
    response::Response,
};
use jiff::civil::Date;
use rust_decimal::Decimal;
use sqlx::{PgConnection, PgPool};
use tower_sessions::Session;

use super::{Tab, by_group, go_to};
use crate::{
    db::{
        budget::{
            categories::{self, CategoryChoice, GroupColors},
            subscriptions::{
                self, Answer, Details, RecurringEntry, Saved, SimilarEntry, Subscription,
                SubscriptionInput,
            },
        },
        members::{self, Member},
    },
    domain::{
        dates::previous_month,
        subscriptions::{
            self as calculations, Frequency, Schedule, SubscriptionTotals, is_deadline_near,
            new_amount_paid, subscription_totals,
        },
    },
    i18n::Lang,
    state::AppState,
    web::{
        error::AppError,
        flash::{self, Message},
        form::{Fields, FormReader, FormState},
        page::{Page, read_id, render},
    },
};

pub const NAME_LENGTH: usize = 80;
pub const NOTE_LENGTH: usize = 200;
pub const REMINDER_DAYS: [i16; 5] = [0, 3, 7, 15, 30];

const fn period_key(frequency: Frequency) -> &'static str {
    match frequency {
        Frequency::Monthly => "budget.period.monthly",
        Frequency::Quarterly => "budget.period.quarterly",
        Frequency::HalfYearly => "budget.period.half_yearly",
        Frequency::Yearly => "budget.period.yearly",
    }
}

pub const fn frequency_key(frequency: Frequency) -> &'static str {
    match frequency {
        Frequency::Monthly => "budget.frequency.monthly",
        Frequency::Quarterly => "budget.frequency.quarterly",
        Frequency::HalfYearly => "budget.frequency.half_yearly",
        Frequency::Yearly => "budget.frequency.yearly",
    }
}

impl Page {
    /// "per month".
    pub fn period(&self, frequency: &Frequency) -> String {
        self.t(period_key(*frequency))
    }

    pub fn reminder(&self, days: &i16) -> String {
        if *days == 0 {
            return self.t("budget.reminder.none");
        }
        self.with("budget.reminder.before", "days", days.to_string())
    }
}

/// Member whose subscriptions show. None for everybody: no filter, or one that means nothing.
struct Filter {
    member: Option<Member>,
}

impl Filter {
    async fn read(state: &AppState, fields: &Fields) -> Result<Self, AppError> {
        let member = match fields.number("filter") {
            Some(id) => {
                let members = members::all(&state.db).await?;
                members.into_iter().find(|member| member.id == id)
            }
            None => None,
        };
        Ok(Self { member })
    }

    fn id(&self) -> Option<i64> {
        self.member.as_ref().map(|member| member.id)
    }

    fn is(&self, member: &Member) -> bool {
        self.id() == Some(member.id)
    }

    /// The address with the filter, so that it stays from one page to the next.
    fn address(&self, path: &str) -> String {
        match self.id() {
            Some(id) => format!("/budget/subscriptions{path}?filter={id}"),
            None => format!("/budget/subscriptions{path}"),
        }
    }

    fn item(&self, id: &i64, action: &str) -> String {
        self.address(&format!("/{id}{action}"))
    }

    fn back_to_list(&self) -> Response {
        go_to(&self.address(""))
    }
}

/// A subscription ready to show.
pub struct Card {
    pub subscription: Subscription,
    pub state: calculations::State,
    pub next: Option<Date>,
    pub monthly_cost: Decimal,
    is_deadline_near: bool,
    /// Latest amount paid, only when it differs from the expected one.
    pub amount_paid: Option<Decimal>,
    is_hidden: bool,
}

impl Card {
    fn new(subscription: Subscription, last_paid: Option<Decimal>, today: Date) -> Self {
        let schedule = subscription.schedule();
        let state = schedule.state(today);
        let is_alive = !matches!(
            state,
            calculations::State::Cancelled | calculations::State::Paused
        );
        Self {
            state,
            next: schedule.next_payment(today).filter(|_| is_alive),
            monthly_cost: calculations::monthly_cost(schedule.amount, schedule.step_months),
            is_deadline_near: is_alive && is_deadline_near(subscription.decision_deadline, today),
            amount_paid: new_amount_paid(schedule.amount, last_paid).filter(|_| is_alive),
            is_hidden: false,
            subscription,
        }
    }

    /// Whether it is in the totals.
    fn counts(&self) -> bool {
        matches!(
            self.state,
            calculations::State::Active | calculations::State::Ending
        )
    }

    fn is_ending(&self) -> bool {
        self.state == calculations::State::Ending
    }

    fn is_upcoming(&self) -> bool {
        self.state == calculations::State::Upcoming
    }

    fn is_paused(&self) -> bool {
        self.state == calculations::State::Paused
    }

    fn is_cancelled(&self) -> bool {
        self.state == calculations::State::Cancelled
    }

    fn is_monthly(&self) -> bool {
        self.subscription.recurring.frequency == Frequency::Monthly
    }
}

struct Panel {
    active: Vec<Card>,
    totals: SubscriptionTotals,
    /// Of all of them: hiding is not cancelling.
    active_count: u32,
    /// Yearly cost of the hidden ones.
    saving: Decimal,
    hidden_count: usize,
    is_monthly_changed: bool,
    is_yearly_changed: bool,
    is_soon_changed: bool,
    colors: GroupColors,
}

struct Section {
    title_key: &'static str,
    cards: Vec<Card>,
}

#[derive(Template)]
#[template(path = "budget/subscriptions.html")]
struct ListPage {
    page: Page,
    filter: Filter,
    members: Vec<Member>,
    panel: Panel,
    sections: Vec<Section>,
    trackable: Vec<RecurringEntry>,
}

#[derive(Template)]
#[template(path = "budget/_subscription_panel.html")]
struct PanelPart {
    page: Page,
    filter: Filter,
    panel: Panel,
}

/// "Already typed this month?"
pub struct Question {
    pub entries: Vec<SimilarEntry>,
    pub proposed: String,
    /// The only one with the same amount is already chosen.
    chosen: Option<i64>,
    /// Asked before, without a usable answer.
    pub is_unanswered: bool,
}

impl Question {
    pub fn new(entries: Vec<SimilarEntry>, amount: Decimal, answer: &Answer) -> Self {
        let mut same_amount = entries.iter().filter(|entry| entry.amount == amount);
        Self {
            proposed: subscriptions::numbers(&entries),
            chosen: match (same_amount.next(), same_amount.next()) {
                (Some(only), None) => Some(only.id),
                _ => None,
            },
            is_unanswered: !answer.proposed.is_empty(),
            entries,
        }
    }

    pub fn is_chosen(&self, id: &i64) -> bool {
        self.chosen == Some(*id)
    }
}

#[derive(Template)]
#[template(path = "budget/subscription_form.html")]
struct FormPage {
    page: Page,
    filter: Filter,
    id: Option<i64>,
    form: FormState,
    groups: Vec<(String, Vec<CategoryChoice>)>,
    members: Vec<Member>,
    question: Option<Question>,
    /// Only on a new form: afterwards the chosen reminder is not touched.
    suggests_reminder: bool,
}

impl FormPage {
    fn frequencies(&self) -> [Frequency; 4] {
        Frequency::ALL
    }

    fn frequency_name(&self, frequency: &Frequency) -> String {
        self.page.t(frequency_key(*frequency))
    }

    fn reminder_days(&self) -> [i16; 5] {
        REMINDER_DAYS
    }
}

#[derive(Template)]
#[template(path = "budget/subscription_track.html")]
struct TrackPage {
    page: Page,
    filter: Filter,
    recurring: RecurringEntry,
    form: FormState,
}

impl TrackPage {
    fn reminder_days(&self) -> [i16; 5] {
        REMINDER_DAYS
    }
}

#[derive(Template)]
#[template(path = "budget/subscription.html")]
struct DetailPage {
    page: Page,
    filter: Filter,
    card: Card,
    colors: GroupColors,
    payments: Vec<(Date, Decimal)>,
    year: i16,
    paid_this_year: Decimal,
}

#[derive(Template)]
#[template(path = "budget/subscription_cancel.html")]
struct CancelPage {
    page: Page,
    filter: Filter,
    subscription: Subscription,
    last_month: Date,
    error: String,
}

#[derive(Template)]
#[template(path = "budget/subscription_delete.html")]
struct DeletePage {
    page: Page,
    filter: Filter,
    subscription: Subscription,
}

/// By next payment, then by name.
pub async fn load_cards(
    db: &PgPool,
    member_id: Option<i64>,
    today: Date,
) -> sqlx::Result<Vec<Card>> {
    let last_paid = subscriptions::last_paid(db).await?;
    let mut cards: Vec<_> = subscriptions::of_member(db, member_id)
        .await?
        .into_iter()
        .map(|subscription| {
            let last_paid = last_paid.get(&subscription.recurring.id).copied();
            Card::new(subscription, last_paid, today)
        })
        .collect();
    cards.sort_by_cached_key(|card| {
        let name = card.subscription.name.to_lowercase();
        (card.next.unwrap_or(Date::MAX), name)
    });
    Ok(cards)
}

/// Totals and active subscriptions, and the others. Hiding is temporary: nothing is saved.
async fn load_panel(
    state: &AppState,
    filter: &Filter,
    fields: &Fields,
) -> Result<(Panel, Vec<Card>), AppError> {
    let today = state.today();
    let mut cards = load_cards(&state.db, filter.id(), today).await?;
    for card in &mut cards {
        let id = card.subscription.id.to_string();
        card.is_hidden = card.counts() && fields.all("hidden").any(|hidden| hidden == id);
    }
    let schedules = |with_hidden: bool| -> Vec<Schedule> {
        cards
            .iter()
            .filter(|card| with_hidden || !card.is_hidden)
            .map(|card| card.subscription.schedule())
            .collect()
    };
    let full = subscription_totals(&schedules(true), today);
    let totals = subscription_totals(&schedules(false), today);
    let hidden_count = cards.iter().filter(|card| card.is_hidden).count();
    let (active, others) = cards.into_iter().partition(Card::counts);
    let panel = Panel {
        active,
        active_count: full.active_count,
        saving: full.per_year - totals.per_year,
        hidden_count,
        is_monthly_changed: full.per_month != totals.per_month,
        is_yearly_changed: full.per_year != totals.per_year,
        is_soon_changed: full.within_30_days != totals.within_30_days,
        colors: categories::group_colors(&state.db).await?,
        totals,
    };
    Ok((panel, others))
}

pub async fn list(
    State(state): State<AppState>,
    page: Page,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let filter = Filter::read(&state, &query).await?;
    let (panel, others) = load_panel(&state, &filter, &Fields::default()).await?;
    let mut sections = [
        (
            "budget.subscription.upcoming",
            calculations::State::Upcoming,
        ),
        ("budget.subscription.paused", calculations::State::Paused),
        (
            "budget.subscription.cancelled",
            calculations::State::Cancelled,
        ),
    ]
    .map(|(title_key, state)| {
        (
            state,
            Section {
                title_key,
                cards: Vec::new(),
            },
        )
    });
    for card in others {
        if let Some((_, section)) = sections.iter_mut().find(|(state, _)| *state == card.state) {
            section.cards.push(card);
        }
    }
    let trackable = subscriptions::trackable(&state.db, None, filter.id(), state.today()).await?;
    render(&ListPage {
        page,
        filter,
        members: members::all(&state.db).await?,
        panel,
        sections: sections
            .into_iter()
            .map(|(_, section)| section)
            .filter(|section| !section.cards.is_empty())
            .collect(),
        trackable,
    })
}

pub async fn panel(
    State(state): State<AppState>,
    page: Page,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let filter = Filter::read(&state, &query).await?;
    let (panel, _) = load_panel(&state, &filter, &query).await?;
    render(&PanelPart {
        page,
        filter,
        panel,
    })
}

/// Deleted meanwhile.
async fn is_gone(page: &Page, session: &Session, filter: &Filter) -> Result<Response, AppError> {
    let message = Message::error(page.t("budget.subscription.gone"));
    flash::add(session, message).await?;
    Ok(filter.back_to_list())
}

async fn say(session: &Session, text: String) -> Result<(), AppError> {
    flash::add(session, Message::success(text)).await
}

async fn show_form(
    state: &AppState,
    page: Page,
    filter: Filter,
    known: Option<&Subscription>,
    form: FormState,
    question: Option<Question>,
    suggests_reminder: bool,
) -> Result<Response, AppError> {
    let keep = known.map(|known| known.recurring.category_id);
    let choices = categories::choices(&state.db, keep, true).await?;
    render(&FormPage {
        page,
        filter,
        id: known.map(|known| known.id),
        form,
        groups: by_group(choices),
        members: members::all(&state.db).await?,
        question,
        suggests_reminder,
    })
}

pub async fn new(
    State(state): State<AppState>,
    page: Page,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let filter = Filter::read(&state, &query).await?;
    let user_id = page.user_id()?;
    let member = match filter.id() {
        Some(member) => Some(member),
        None => members::of_user(&state.db, user_id).await?,
    };
    let form = FormState::new([
        ("frequency", Frequency::Monthly.code().to_owned()),
        (
            "member",
            member.map(|id| id.to_string()).unwrap_or_default(),
        ),
        ("reminder_days", "0".to_owned()),
    ]);
    show_form(&state, page, filter, None, form, None, true).await
}

pub async fn edit(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Path(id): Path<String>,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let filter = Filter::read(&state, &query).await?;
    let Some(known) = subscriptions::find(&state.db, read_id(&id)?).await? else {
        return is_gone(&page, &session, &filter).await;
    };
    let form = values(page.lang, &known);
    show_form(&state, page, filter, Some(&known), form, None, false).await
}

/// The form of a subscription that exists.
pub fn values(lang: Lang, known: &Subscription) -> FormState {
    let recurring = &known.recurring;
    let deadline = known.decision_deadline.map(|date| date.to_string());
    FormState::new([
        ("name", known.name.clone()),
        ("amount", lang.typed_amount(recurring.amount)),
        ("frequency", recurring.frequency.code().to_owned()),
        ("category", recurring.category_id.to_string()),
        ("member", recurring.member_id.to_string()),
        (
            "first_payment_on",
            known.schedule().first_payment().to_string(),
        ),
        ("decision_deadline", deadline.unwrap_or_default()),
        ("reminder_days", known.reminder_days.to_string()),
        ("note", known.note.clone()),
    ])
}

/// Reads the fields common to "new", "edit" and "follow". The day comes from elsewhere.
fn read_details(form: &mut FormReader<'_>) -> Option<Details> {
    let name = form.required_text("name", NAME_LENGTH);
    let decision_deadline = form.optional_date("decision_deadline");
    let reminder_days = form.choice("reminder_days", |typed| {
        REMINDER_DAYS
            .into_iter()
            .find(|days| days.to_string() == typed)
    })?;
    Some(Details {
        name,
        day_of_month: 1,
        decision_deadline,
        reminder_days,
        note: form.text("note", NOTE_LENGTH),
    })
}

/// What was typed. None when a field is wrong: the state then says why.
pub async fn read_form(
    db: &mut PgConnection,
    page: &Page,
    fields: &Fields,
    known: Option<&Subscription>,
) -> Result<(FormState, Option<SubscriptionInput>), AppError> {
    let lang = page.lang;
    let keep = known.map(|known| known.recurring.category_id);
    let choices = categories::choices(&mut *db, keep, true).await?;
    let members = members::all(db).await?;
    let mut form = FormReader::new(lang, fields);
    let details = read_details(&mut form);
    let amount = form.amount("amount");
    if amount.is_some_and(|amount| amount <= Decimal::ZERO) {
        form.refuse("amount", lang.text("form.amount_not_positive"));
    }
    let frequency = form.choice("frequency", Frequency::from_code);
    let category_id = form.choice_or("category", "form.pick_active_expense", |typed| {
        let found = choices.iter().find(|c| c.id.to_string() == typed);
        found.map(|category| category.id)
    });
    let member_id = form.choice("member", |typed| {
        let found = members.iter().find(|m| m.id.to_string() == typed);
        found.map(|member| member.id)
    });
    let first_payment = form.date("first_payment_on");
    let end_month = known.and_then(|known| known.recurring.end_month);
    if let Some((first, end)) = first_payment.zip(end_month)
        && first.first_of_month() > end
    {
        let text = page.with(
            "budget.subscription.starts_after_end",
            "month",
            lang.month_year(end),
        );
        form.refuse("first_payment_on", text);
    }
    let state = form.state;
    let (Some(mut details), Some(amount), Some(frequency), Some(category_id)) =
        (details, amount, frequency, category_id)
    else {
        return Ok((state, None));
    };
    let (true, Some(member_id), Some(first)) = (state.is_valid(), member_id, first_payment) else {
        return Ok((state, None));
    };
    // A subscription of the 31st that started in February shows the 28th: saved without
    // touching the date, it stays on the 31st.
    let shown = known.filter(|known| known.schedule().first_payment() == first);
    details.day_of_month = shown.map_or(first.day().into(), |known| known.day_of_month);
    let input = SubscriptionInput {
        details,
        amount,
        frequency,
        category_id,
        member_id,
        start_month: first.first_of_month(),
    };
    Ok((state, Some(input)))
}

pub async fn create(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Form(fields): Form<Fields>,
) -> Result<Response, AppError> {
    save(&state, page, &session, &fields, None).await
}

pub async fn update(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Path(id): Path<String>,
    Form(fields): Form<Fields>,
) -> Result<Response, AppError> {
    let Some(known) = subscriptions::find(&state.db, read_id(&id)?).await? else {
        let filter = Filter::read(&state, &fields).await?;
        return is_gone(&page, &session, &filter).await;
    };
    save(&state, page, &session, &fields, Some(known)).await
}

async fn save(
    state: &AppState,
    page: Page,
    session: &Session,
    fields: &Fields,
    known: Option<Subscription>,
) -> Result<Response, AppError> {
    let filter = Filter::read(state, fields).await?;
    let mut db = state.db.acquire().await?;
    let (form, input) = read_form(&mut db, &page, fields, known.as_ref()).await?;
    drop(db);
    let Some(input) = input else {
        return show_form(state, page, filter, known.as_ref(), form, None, false).await;
    };
    let answer = Answer {
        same_entry: fields.get("same_entry").to_owned(),
        proposed: fields.get("proposed_entries").to_owned(),
    };
    let id = known.as_ref().map(|known| known.id);
    let mut tx = state.db.begin().await?;
    match subscriptions::save(&mut tx, id, &input, &answer, state.today()).await? {
        Saved::Gone => is_gone(&page, session, &filter).await,
        Saved::Question(entries) => {
            let question = Question::new(entries, input.amount, &answer);
            let known = known.as_ref();
            show_form(state, page, filter, known, form, Some(question), false).await
        }
        Saved::Done(saved) => {
            tx.commit().await?;
            let key = if known.is_some() {
                "budget.subscription.changed"
            } else {
                "budget.subscription.added"
            };
            let values = [
                ("name", saved.name.as_str()),
                ("amount", &page.money(saved.recurring.amount)),
                ("period", &page.period(&saved.recurring.frequency)),
            ];
            say(session, page.lang.text_with(key, &values)).await?;
            Ok(filter.back_to_list())
        }
    }
}

async fn find_trackable(state: &AppState, id: &str) -> Result<Option<RecurringEntry>, AppError> {
    let id = Some(read_id(id)?);
    let found = subscriptions::trackable(&state.db, id, None, state.today()).await?;
    Ok(found.into_iter().next())
}

async fn is_not_trackable(
    page: &Page,
    session: &Session,
    filter: &Filter,
) -> Result<Response, AppError> {
    let message = Message::error(page.t("budget.subscription.not_trackable"));
    flash::add(session, message).await?;
    Ok(filter.back_to_list())
}

pub async fn ask_track(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Path(id): Path<String>,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let filter = Filter::read(&state, &query).await?;
    let Some(recurring) = find_trackable(&state, &id).await? else {
        return is_not_trackable(&page, &session, &filter).await;
    };
    let name = if recurring.note.is_empty() {
        &recurring.category_name
    } else {
        &recurring.note
    };
    let reminder_days = recurring.frequency.suggested_reminder_days();
    let form = FormState::new([
        ("name", name.chars().take(NAME_LENGTH).collect()),
        ("reminder_days", reminder_days.to_string()),
    ]);
    render(&TrackPage {
        page,
        filter,
        recurring,
        form,
    })
}

/// Adds the follow-up to a recurring entry, which does not change.
pub async fn track(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Path(id): Path<String>,
    Form(fields): Form<Fields>,
) -> Result<Response, AppError> {
    let filter = Filter::read(&state, &fields).await?;
    let Some(recurring) = find_trackable(&state, &id).await? else {
        return is_not_trackable(&page, &session, &filter).await;
    };
    let mut form = FormReader::new(page.lang, &fields);
    let details = read_details(&mut form);
    let day = form.day_of_month("day_of_month");
    let form = form.state;
    let (true, Some(mut details), Some(day)) = (form.is_valid(), details, day) else {
        return render(&TrackPage {
            page,
            filter,
            recurring,
            form,
        });
    };
    details.day_of_month = day;
    if !subscriptions::track(&state.db, recurring.id, &details, state.today()).await? {
        return is_not_trackable(&page, &session, &filter).await;
    }
    let text = page.with("budget.subscription.tracked", "name", &details.name);
    say(&session, text).await?;
    Ok(filter.back_to_list())
}

pub async fn detail(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Path(id): Path<String>,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let filter = Filter::read(&state, &query).await?;
    let Some(subscription) = subscriptions::find(&state.db, read_id(&id)?).await? else {
        return is_gone(&page, &session, &filter).await;
    };
    let payments = subscriptions::payments(&state.db, subscription.recurring.id).await?;
    let today = state.today();
    let last_paid = payments.first().map(|(_, amount)| *amount);
    render(&DetailPage {
        page,
        filter,
        card: Card::new(subscription, last_paid, today),
        colors: categories::group_colors(&state.db).await?,
        year: today.year(),
        paid_this_year: payments
            .iter()
            .filter(|(month, _)| month.year() == today.year())
            .map(|(_, amount)| *amount)
            .sum(),
        payments,
    })
}

/// "Latest amount paid... Update?"
pub async fn amount(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Path(id): Path<String>,
    Form(fields): Form<Fields>,
) -> Result<Response, AppError> {
    let filter = Filter::read(&state, &fields).await?;
    let adopted = subscriptions::adopt_amount_paid(&state.db, read_id(&id)?, state.today());
    let Some((subscription, is_changed)) = adopted.await? else {
        return is_gone(&page, &session, &filter).await;
    };
    if is_changed {
        let values = [
            ("name", subscription.name.as_str()),
            ("amount", &page.money(subscription.recurring.amount)),
            ("period", &page.period(&subscription.recurring.frequency)),
        ];
        let text = page
            .lang
            .text_with("budget.subscription.amount_updated", &values);
        say(&session, text).await?;
    }
    Ok(filter.back_to_list())
}

/// Month of the latest payment, past or confirmed. Without any: the month before the first
/// one, which cancels everything.
async fn suggested_last_month(
    state: &AppState,
    subscription: &Subscription,
) -> Result<Date, AppError> {
    let recurring = &subscription.recurring;
    let past = subscription.schedule().last_payment(state.today());
    let payments = subscriptions::payments(&state.db, recurring.id).await?;
    let confirmed = payments.first().map(|(month, _)| *month);
    Ok(past
        .map(Date::first_of_month)
        .max(confirmed)
        .unwrap_or_else(|| previous_month(recurring.start_month)))
}

async fn show_cancel(
    state: &AppState,
    page: Page,
    session: &Session,
    id: i64,
    fields: &Fields,
    error: String,
) -> Result<Response, AppError> {
    let filter = Filter::read(state, fields).await?;
    let Some(subscription) = subscriptions::find(&state.db, id).await? else {
        return is_gone(&page, session, &filter).await;
    };
    render(&CancelPage {
        last_month: suggested_last_month(state, &subscription).await?,
        page,
        filter,
        subscription,
        error,
    })
}

pub async fn ask_cancel(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Path(id): Path<String>,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    show_cancel(&state, page, &session, read_id(&id)?, &query, String::new()).await
}

pub async fn cancel(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Path(id): Path<String>,
    Form(fields): Form<Fields>,
) -> Result<Response, AppError> {
    let id = read_id(&id)?;
    let Some(last_month) = fields.month("last_month") else {
        let error = page.t("form.bad_month");
        return show_cancel(&state, page, &session, id, &fields, error).await;
    };
    let filter = Filter::read(&state, &fields).await?;
    let cancelled = subscriptions::cancel(&state.db, id, last_month, state.today()).await?;
    let Some(subscription) = cancelled else {
        return is_gone(&page, &session, &filter).await;
    };
    let text = if last_month < subscription.recurring.start_month {
        page.with(
            "budget.subscription.stopped_before_start",
            "name",
            &subscription.name,
        )
    } else {
        let values = [
            ("name", subscription.name.as_str()),
            ("month", &page.month_year(last_month)),
        ];
        page.lang.text_with("budget.subscription.stopped", &values)
    };
    say(&session, text).await?;
    Ok(filter.back_to_list())
}

pub async fn resume(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Path(id): Path<String>,
    Form(fields): Form<Fields>,
) -> Result<Response, AppError> {
    let filter = Filter::read(&state, &fields).await?;
    let id = read_id(&id)?;
    let Some(subscription) = subscriptions::resume(&state.db, id, state.today()).await? else {
        return is_gone(&page, &session, &filter).await;
    };
    let text = page.with("budget.subscription.resumed", "name", &subscription.name);
    say(&session, text).await?;
    Ok(go_to(&filter.item(&id, "")))
}

pub async fn ask_delete(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Path(id): Path<String>,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let filter = Filter::read(&state, &query).await?;
    let Some(subscription) = subscriptions::find(&state.db, read_id(&id)?).await? else {
        return is_gone(&page, &session, &filter).await;
    };
    render(&DeletePage {
        page,
        filter,
        subscription,
    })
}

/// Two choices: stop following, or delete the recurring entry too.
pub async fn delete(
    state: State<AppState>,
    page: Page,
    session: Session,
    path: Path<String>,
    Form(fields): Form<Fields>,
) -> Result<Response, AppError> {
    let id = read_id(&path)?;
    let (name, key) = match fields.get("choice") {
        "tracking" => (
            subscriptions::stop_tracking(&state.db, id).await?,
            "budget.subscription.tracking_stopped",
        ),
        "recurring" => (
            subscriptions::delete_all(&state.db, id, state.today()).await?,
            "budget.subscription.all_deleted",
        ),
        // The question again.
        _ => return ask_delete(state, page, session, path, Query(fields)).await,
    };
    let filter = Filter::read(&state, &fields).await?;
    let Some(name) = name else {
        return is_gone(&page, &session, &filter).await;
    };
    say(&session, page.with(key, "name", &name)).await?;
    Ok(filter.back_to_list())
}
