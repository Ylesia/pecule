//! Lists to read only, and the budget entries, where a skipped one can be expected again.

use askama::Template;
use axum::{
    extract::{Path, Query, State},
    response::Response,
};
use tower_sessions::Session;

use super::{
    history::{account_filter, asset_filter},
    list::{self, Cell, Filter, List, Paging, Row, RowAction},
    wealth::price_source_name,
};
use crate::{
    db::{
        admin::{
            budget,
            changes::{self, Action, NewChange},
            lists::{self, AccountLine, EntryFilter, RunLine},
            logins::{self, LoginOutcome},
            people,
        },
        members,
    },
    domain::{
        budget::Status,
        wealth::kinds::{StartedBy, UpdateCategory},
    },
    modules::Module,
    prices::update::{Line, News, Outcome},
    state::AppState,
    web::{
        error::AppError,
        flash::{self, Message},
        form::Fields,
        login::account_key,
        page::{Page, go_to, read_id, render},
    },
};

const ENTRY_SOURCES: [&str; 3] = ["manual", "recurring", "import"];

fn status_name(page: &Page, status: Status) -> String {
    page.t(&format!("budget.status.{}", status.code()))
}

pub fn entry_source_name(page: &Page, source: &str) -> String {
    page.t(&format!("budget.source.{source}"))
}

pub async fn budget_entries(
    State(state): State<AppState>,
    page: Page,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let mut db = state.db.acquire().await?;
    let categories = budget::categories(&mut db, None).await?.into_iter();
    let categories = categories.map(|category| (category.id.to_string(), category.name));
    let members = members::all(&mut *db).await?.into_iter();
    let members = members.map(|member| (member.id.to_string(), page.member(&member.name)));
    drop(db);
    let statuses = Status::ALL.iter();
    let statuses = statuses.map(|status| (status.code().to_owned(), status_name(&page, *status)));
    let sources = ENTRY_SOURCES.map(|source| (source.to_owned(), entry_source_name(&page, source)));
    let filters = vec![
        Filter::search(&query),
        Filter::select(&page, &query, "category", categories),
        Filter::select(&page, &query, "member", members),
        Filter::select(&page, &query, "status", statuses),
        Filter::select(&page, &query, "source", sources),
    ];
    let paging = Paging::read(&query);
    let filter = EntryFilter {
        month: query.month("month"),
        category_id: query.number("category"),
        member_id: query.number("member"),
        status: query.get("status"),
        source: query.get("source"),
        search: query.get("search"),
    };
    let rows = lists::budget_entries(&state.db, &filter, paging.part()).await?;
    let rows = rows.into_iter().map(|entry| {
        let mut row = Row::new(vec![
            Cell::Text(page.month_year(entry.month)),
            Cell::Text(entry.category_name),
            Cell::Number(page.money(entry.amount)),
            Cell::Text(page.member(&entry.member_name)),
            Cell::Text(status_name(&page, entry.status)),
            Cell::Text(entry_source_name(&page, &entry.source)),
            Cell::Text(entry.note),
            Cell::Text(entry.created_by.unwrap_or_default()),
        ]);
        row.action = (entry.status == Status::Skipped).then(|| RowAction::Post {
            address: format!("/admin/budget-entries/{}/restore", entry.id),
            text: page.t("admin.entry.restore"),
        });
        row
    });
    let columns = [
        "month",
        "category",
        "amount",
        "member",
        "status",
        "source",
        "note",
        "created_by",
    ];
    let list = List::new("budget_entries", &columns, rows.collect())
        .with_filters(filters)
        .with_paging(&page, &query, paging);
    list::show(page, list)
}

/// Undoes "not this month": the entry waits for a confirmation again.
pub async fn restore_entry(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Path(id): Path<String>,
) -> Result<Response, AppError> {
    let mut tx = state.db.begin().await?;
    let category = lists::restore_entry(&mut tx, read_id(&id)?).await?;
    let category = category.ok_or(AppError::NotFound)?;
    let change = NewChange::new(Action::Restored, "budget_entries", &category);
    changes::record(&mut tx, page.user_id()?, &change).await?;
    tx.commit().await?;
    let text = page.with("admin.entry.restored", "name", &category);
    flash::add(&session, Message::success(text)).await?;
    Ok(go_to("/admin/budget-entries?status=skipped"))
}

async fn filter_by_account(
    state: &AppState,
    page: &Page,
    query: &Fields,
) -> Result<Vec<Filter>, AppError> {
    let mut db = state.db.acquire().await?;
    Ok(vec![account_filter(page, &mut db, query).await?])
}

fn account_address(id: i64) -> String {
    format!("/wealth/accounts/{id}")
}

pub async fn holdings(
    State(state): State<AppState>,
    page: Page,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let paging = Paging::read(&query);
    let rows = lists::holdings(&state.db, query.number("account"), paging.part()).await?;
    let rows = rows.into_iter().map(|line| {
        Row::linked(
            account_address(line.account_id),
            vec![
                Cell::Text(line.account_name),
                Cell::Text(line.asset_name),
                Cell::Number(page.quantity(line.quantity)),
                Cell::Number(page.price_in(line.average_cost, &line.currency)),
                Cell::Text(page.date_time(&line.updated_at)),
            ],
        )
    });
    let columns = ["account", "asset", "quantity", "average_cost", "updated_at"];
    let list = List::new("holdings", &columns, rows.collect())
        .with_filters(filter_by_account(&state, &page, &query).await?)
        .with_paging(&page, &query, paging);
    list::show(page, list)
}

fn account_row(page: &Page, line: AccountLine) -> Row {
    let kind = line
        .kind
        .map(|kind| Cell::Text(page.contribution_kind(&kind)));
    let mut cells = vec![
        Cell::Text(line.account_name),
        Cell::Text(page.date(line.date)),
    ];
    cells.extend(kind);
    cells.extend([
        Cell::Number(page.money_in(line.amount, &line.currency)),
        Cell::Text(line.note),
        Cell::Text(line.created_by.unwrap_or_default()),
    ]);
    Row::linked(account_address(line.account_id), cells)
}

pub async fn balances(
    State(state): State<AppState>,
    page: Page,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let paging = Paging::read(&query);
    let rows = lists::balances(&state.db, query.number("account"), paging.part()).await?;
    let rows = rows.into_iter().map(|line| account_row(&page, line));
    let columns = ["account", "date", "value", "note", "created_by"];
    let list = List::new("balances", &columns, rows.collect())
        .with_filters(filter_by_account(&state, &page, &query).await?)
        .with_paging(&page, &query, paging);
    list::show(page, list)
}

pub async fn contributions(
    State(state): State<AppState>,
    page: Page,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let paging = Paging::read(&query);
    let rows = lists::contributions(&state.db, query.number("account"), paging.part()).await?;
    let rows = rows.into_iter().map(|line| account_row(&page, line));
    let columns = ["account", "date", "kind", "amount", "label", "created_by"];
    let list = List::new("contributions", &columns, rows.collect())
        .with_filters(filter_by_account(&state, &page, &query).await?)
        .with_paging(&page, &query, paging);
    list::show(page, list)
}

pub async fn prices(
    State(state): State<AppState>,
    page: Page,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let paging = Paging::read(&query);
    let rows = lists::prices(&state.db, query.number("asset"), paging.part()).await?;
    let rows = rows.into_iter().map(|line| {
        Row::new(vec![
            Cell::Text(line.asset_name),
            Cell::Number(page.price_in(line.price, &line.currency)),
            Cell::Text(page.date_time(&line.priced_at)),
            Cell::Text(price_source_name(&page, line.source)),
            Cell::Text(page.date_time(&line.created_at)),
        ])
    });
    let mut db = state.db.acquire().await?;
    let filters = vec![asset_filter(&page, &mut db, &query).await?];
    drop(db);
    let columns = ["asset", "price", "priced_at", "source", "received_at"];
    let list = List::new("prices", &columns, rows.collect())
        .with_filters(filters)
        .with_paging(&page, &query, paging);
    list::show(page, list)
}

pub fn update_category_name(page: &Page, category: UpdateCategory) -> String {
    page.t(&format!("price_category.{}", category.code()))
}

fn started_by_name(page: &Page, started_by: StartedBy) -> String {
    page.t(match started_by {
        StartedBy::Schedule => "admin.started_by.schedule",
        StartedBy::Button => "admin.started_by.button",
        StartedBy::Command => "admin.started_by.command",
    })
}

pub async fn price_updates(
    State(state): State<AppState>,
    page: Page,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let paging = Paging::read(&query);
    let runs = lists::price_updates(&state.db, query.get("update_category"), paging.part()).await?;
    let rows = runs.into_iter().map(|run| {
        let finished = run.finished_at.map(|time| page.date_time(&time));
        Row::linked(
            format!("/admin/price-updates/{}", run.id),
            vec![
                Cell::Text(page.date_time(&run.started_at)),
                Cell::Text(update_category_name(&page, run.category)),
                Cell::Text(started_by_name(&page, run.started_by)),
                Cell::Number(run.updated.to_string()),
                Cell::Number(run.skipped.to_string()),
                Cell::Number(run.errors.to_string()),
                Cell::Text(finished.unwrap_or_default()),
            ],
        )
    });
    let categories = UpdateCategory::ALL.iter();
    let categories = categories.map(|category| {
        (
            category.code().to_owned(),
            update_category_name(&page, *category),
        )
    });
    let filters = vec![Filter::select(&page, &query, "update_category", categories)];
    let columns = [
        "started_at",
        "update_category",
        "started_by",
        "updated_count",
        "skipped_count",
        "error_count",
        "finished_at",
    ];
    let list = List::new("price_updates", &columns, rows.collect())
        .with_filters(filters)
        .with_paging(&page, &query, paging);
    list::show(page, list)
}

#[derive(Template)]
#[template(path = "admin/price_update.html")]
struct PriceUpdatePage {
    page: Page,
    run: RunLine,
}

impl PriceUpdatePage {
    fn title(&self) -> String {
        update_category_name(&self.page, self.run.category)
    }

    fn started_by(&self) -> String {
        started_by_name(&self.page, self.run.started_by)
    }

    fn is_error(&self, line: &Line) -> bool {
        matches!(line.outcome, Outcome::Failed(_))
    }

    /// What happened to one asset or one currency, as a sentence.
    fn sentence(&self, line: &Line) -> String {
        let page = &self.page;
        match &line.outcome {
            Outcome::Updated(news) => self.news(news),
            Outcome::AlreadyKnown(news) => {
                page.with("admin.update.already_known", "news", self.news(news))
            }
            Outcome::Skipped(problem) => {
                page.with("admin.update.skipped", "reason", problem.text(page.lang))
            }
            Outcome::Failed(problem) => problem.text(page.lang),
        }
    }

    fn news(&self, news: &News) -> String {
        let page = &self.page;
        let (value, date) = match news {
            News::Price {
                price,
                currency,
                priced_at,
            } => (page.price_in(price, currency), page.date_time(priced_at)),
            News::Rate { rate, date } => (page.exact_price(rate), page.date(date)),
        };
        let values = [("value", value.as_str()), ("date", date.as_str())];
        page.lang.text_with("admin.update.news", &values)
    }
}

pub async fn price_update(
    State(state): State<AppState>,
    page: Page,
    Path(id): Path<String>,
) -> Result<Response, AppError> {
    let run = lists::price_update(&state.db, read_id(&id)?).await?;
    render(&PriceUpdatePage {
        page,
        run: run.ok_or(AppError::NotFound)?,
    })
}

pub async fn price_incidents(
    State(state): State<AppState>,
    page: Page,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let paging = Paging::read(&query);
    let rows = lists::incidents(&state.db, paging.part()).await?;
    let time = |time: Option<jiff::Timestamp>| {
        Cell::Text(time.map(|time| page.date_time(&time)).unwrap_or_default())
    };
    let rows = rows.into_iter().map(|incident| {
        Row::new(vec![
            Cell::Text(update_category_name(&page, incident.category)),
            time(Some(incident.opened_at)),
            time(incident.last_success_at),
            Cell::Flag(incident.alert_sent),
            time(incident.recovered_at),
            Cell::Flag(incident.recovery_sent),
        ])
    });
    let columns = [
        "update_category",
        "opened_at",
        "last_success_at",
        "alert_sent",
        "recovered_at",
        "recovery_sent",
    ];
    let list = List::new("price_incidents", &columns, rows.collect());
    let list = list.with_paging(&page, &query, paging);
    list::show(page, list)
}

/// Read only: the scenarios are made and changed in their module.
pub async fn scenarios(
    State(state): State<AppState>,
    page: Page,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    if page.modules.fields().iter().all(|(_, _, is_on)| !is_on) {
        return Err(AppError::NotFound);
    }
    let paging = Paging::read(&query);
    let search = query.get("search");
    let rows = lists::scenarios(&state.db, page.modules, search, paging.part()).await?;
    let rows = rows.into_iter().filter_map(|scenario| {
        let module = Module::ALL
            .into_iter()
            .find(|module| module.code() == scenario.module)?;
        Some(Row::linked(
            format!("{}/scenarios/{}", module.path(), scenario.id),
            vec![
                Cell::Text(scenario.name),
                Cell::Text(page.t(module.name_key())),
                Cell::Text(scenario.created_by.unwrap_or_default()),
                Cell::Text(scenario.updated_by.unwrap_or_default()),
                Cell::Text(page.date_time(&scenario.updated_at)),
            ],
        ))
    });
    let columns = ["name", "module", "created_by", "updated_by", "updated_at"];
    let list = List::new("scenarios", &columns, rows.collect())
        .with_filters(vec![Filter::search(&query)])
        .with_paging(&page, &query, paging);
    list::show(page, list)
}

fn action_name(page: &Page, action: Action) -> String {
    page.t(&format!("admin.done.{}", action.code()))
}

pub async fn changes(
    State(state): State<AppState>,
    page: Page,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let paging = Paging::read(&query);
    let subject = query.get("subject");
    let rows = changes::list(&state.db, subject, query.number("user"), paging.part()).await?;
    let rows = rows.into_iter().map(|change| {
        let fields = change.fields.iter();
        let fields = fields.map(|field| page.field_name(field));
        let mut detail = fields.collect::<Vec<_>>().join(", ");
        if let Some(count) = change.row_count {
            detail = page.count("admin.rows", usize::try_from(count).unwrap_or_default());
        }
        Row::new(vec![
            Cell::Text(page.date_time(&change.changed_at)),
            Cell::Text(change.username.unwrap_or_default()),
            Cell::Text(action_name(&page, change.action)),
            Cell::Text(page.subject_name(&change.subject)),
            Cell::Text(change.object_name),
            Cell::Text(detail),
        ])
    });
    let subjects = super::SUBJECTS_WITH_CHANGES
        .iter()
        .map(|subject| ((*subject).to_owned(), page.subject_name(subject)));
    let mut db = state.db.acquire().await?;
    let users = people::users(&mut db, None).await?.into_iter();
    drop(db);
    let users = users.map(|user| (user.id.to_string(), user.username));
    let filters = vec![
        Filter::select(&page, &query, "subject", subjects),
        Filter::select(&page, &query, "user", users),
    ];
    let columns = [
        "changed_at",
        "user",
        "action",
        "subject",
        "object",
        "fields",
    ];
    let list = List::new("changes", &columns, rows.collect())
        .with_filters(filters)
        .with_paging(&page, &query, paging);
    list::show(page, list)
}

#[derive(Template)]
#[template(path = "admin/logins.html")]
struct LoginsPage {
    page: Page,
    failures: Vec<ShownFailures>,
    list: List,
}

struct ShownFailures {
    failures: logins::Failures,
    /// None for a name that no account has.
    username: Option<String>,
}

pub async fn login_log(
    State(state): State<AppState>,
    page: Page,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let paging = Paging::read(&query);
    let rows = logins::list(&state.db, query.get("outcome"), paging.part()).await?;
    let outcome_name = |outcome: LoginOutcome| page.t(&format!("admin.login.{}", outcome.code()));
    let unknown = page.t("admin.login.unknown_name");
    let rows = rows.into_iter().map(|login| {
        Row::new(vec![
            Cell::Text(page.date_time(&login.attempted_at)),
            Cell::Text(login.username.unwrap_or_else(|| unknown.clone())),
            Cell::Text(login.address),
            Cell::Text(outcome_name(login.outcome)),
        ])
    });
    let outcomes = LoginOutcome::ALL.iter();
    let outcomes = outcomes.map(|outcome| (outcome.code().to_owned(), outcome_name(*outcome)));
    let filters = vec![Filter::select(&page, &query, "outcome", outcomes)];
    let columns = ["attempted_at", "username", "address", "outcome"];
    let list = List::new("logins", &columns, rows.collect())
        .with_filters(filters)
        .with_paging(&page, &query, paging);

    // The failures are counted under a hash of the name typed.
    let mut db = state.db.acquire().await?;
    let users = people::users(&mut db, None).await?;
    drop(db);
    let key_of = |username: &str| account_key(&state.config.secret_key, username);
    let known: Vec<_> = users
        .into_iter()
        .map(|user| (key_of(&user.username), user.username))
        .collect();
    let failures = logins::failures(&state.db).await?.into_iter();
    let failures = failures.map(|failures| {
        let user = known.iter().find(|(key, _)| *key == failures.account_key);
        ShownFailures {
            username: user.map(|(_, username)| username.clone()),
            failures,
        }
    });
    render(&LoginsPage {
        failures: failures.collect(),
        page,
        list,
    })
}

pub async fn unlock_login(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Path(id): Path<String>,
) -> Result<Response, AppError> {
    let mut tx = state.db.begin().await?;
    let address = logins::unlock(&mut tx, read_id(&id)?).await?;
    // Already forgotten: the 15 minutes are over.
    if let Some(address) = address {
        let change = NewChange::new(Action::Unlocked, "logins", &address);
        changes::record(&mut tx, page.user_id()?, &change).await?;
        let text = page.with("admin.login.unlocked", "address", &address);
        flash::add(&session, Message::success(text)).await?;
    }
    tx.commit().await?;
    Ok(go_to("/admin/logins"))
}
