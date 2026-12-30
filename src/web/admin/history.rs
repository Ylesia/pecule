//! Daily prices and snapshots: written every evening, only a wrong row can be deleted. And the
//! page that deletes all the daily prices of the chosen assets.

use std::collections::BTreeSet;

use askama::Template;
use axum::{
    Form,
    extract::{Query, State},
    response::Response,
};
use jiff::civil::Date;
use sqlx::PgConnection;
use tower_sessions::Session;

use super::{
    editor::{Abilities, Context, Deletion, Editor, Object, Paths, paths},
    list::{Cell, Filter, List, Paging, Row, RowAction},
    wealth::{price_source_name, reset_action},
};
use crate::{
    db::admin::{
        changes::{self, Action, NewChange},
        lists::{self, AssetHistory},
        wealth,
    },
    format::{read_date, read_number},
    state::AppState,
    web::{
        error::AppError,
        flash::{self, Message},
        form::{Fields, FormState},
        page::{Page, go_to, render},
    },
};

pub const RESET: &str = "/admin/price-history/reset";

/// "12-2026-12-29": the number of an asset or of an account, and a day.
fn read_key(key: &str) -> Result<(i64, Date), AppError> {
    key.split_once('-')
        .and_then(|(id, date)| Some((read_number(id)?, read_date(date)?)))
        .ok_or(AppError::NotFound)
}

fn delete_action(page: &Page, paths: &Paths, id: i64, date: Date) -> Option<RowAction> {
    Some(RowAction::Open {
        address: paths.delete(format!("{id}-{date}")),
        text: page.t("wealth.action.delete"),
    })
}

/// The assets, for a filter.
pub async fn asset_filter(
    page: &Page,
    db: &mut PgConnection,
    query: &Fields,
) -> Result<Filter, AppError> {
    let assets = wealth::assets(db, None).await?.into_iter();
    let assets = assets.map(|asset| (asset.id.to_string(), asset.fields.name));
    Ok(Filter::select(page, query, "asset", assets))
}

pub async fn account_filter(
    page: &Page,
    db: &mut PgConnection,
    query: &Fields,
) -> Result<Filter, AppError> {
    let accounts = wealth::accounts(db, None).await?.into_iter();
    let accounts = accounts.map(|account| (account.id.to_string(), account.fields.name));
    Ok(Filter::select(page, query, "account", accounts))
}

pub struct DailyPrices;

impl Editor for DailyPrices {
    const PATHS: Paths = paths!("/admin/daily-prices");
    const SUBJECT: &'static str = "daily_prices";
    const ABILITIES: Abilities = Abilities::DELETE;

    async fn list(
        context: &Context<'_>,
        db: &mut PgConnection,
        query: &Fields,
    ) -> Result<List, AppError> {
        let page = context.page;
        let paging = Paging::read(query);
        let asset_id = query.number("asset");
        let rows = lists::daily_prices(&context.state.db, asset_id, paging.part()).await?;
        let rows = rows.into_iter().map(|line| {
            let quantity = line.quantity.map(|quantity| page.quantity(quantity));
            let value = line.value_eur.map(|value| page.money(value));
            let mut row = Row::new(vec![
                Cell::Text(page.date(line.date)),
                Cell::Text(line.asset_name),
                Cell::Number(page.price_in(line.price, &line.currency)),
                Cell::Number(quantity.unwrap_or_default()),
                Cell::Number(value.unwrap_or_default()),
                Cell::Text(price_source_name(page, line.source)),
            ]);
            row.action = delete_action(page, &Self::PATHS, line.asset_id, line.date);
            row
        });
        let columns = ["date", "asset", "price", "quantity", "value_eur", "source"];
        Ok(List::new(Self::SUBJECT, &columns, rows.collect())
            .with_filters(vec![asset_filter(page, db, query).await?])
            .with_actions(vec![reset_action(page)])
            .with_paging(page, query, paging))
    }

    async fn load(
        page: &Page,
        db: &mut PgConnection,
        key: &str,
    ) -> Result<Option<Object>, AppError> {
        let (id, date) = read_key(key)?;
        let name = lists::find_daily_price(db, id, date).await?;
        Ok(name.map(|name| dated(page, &name, date)))
    }

    async fn delete(
        _context: &Context<'_>,
        db: &mut PgConnection,
        key: &str,
    ) -> Result<Deletion, AppError> {
        let (id, date) = read_key(key)?;
        lists::delete_daily_price(db, id, date).await?;
        Ok(Deletion::Done)
    }
}

fn dated(page: &Page, name: &str, date: Date) -> Object {
    Object {
        name: format!("{name} \u{b7} {}", page.date(date)),
        form: FormState::default(),
    }
}

pub struct Snapshots;

impl Editor for Snapshots {
    const PATHS: Paths = paths!("/admin/snapshots");
    const SUBJECT: &'static str = "snapshots";
    const ABILITIES: Abilities = Abilities::DELETE;

    async fn list(
        context: &Context<'_>,
        db: &mut PgConnection,
        query: &Fields,
    ) -> Result<List, AppError> {
        let page = context.page;
        let paging = Paging::read(query);
        let account_id = query.number("account");
        let rows = lists::snapshots(&context.state.db, account_id, paging.part()).await?;
        let rows = rows.into_iter().map(|line| {
            let gain = line.unrealised_gain_eur.map(|gain| page.signed_money(gain));
            let mut row = Row::new(vec![
                Cell::Text(page.date(line.date)),
                Cell::Text(line.account_name),
                Cell::Number(page.money(line.value_eur)),
                Cell::Number(gain.unwrap_or_default()),
                Cell::Flag(line.is_complete),
            ]);
            row.action = delete_action(page, &Self::PATHS, line.account_id, line.date);
            row
        });
        let columns = ["date", "account", "value_eur", "gain_eur", "is_complete"];
        Ok(List::new(Self::SUBJECT, &columns, rows.collect())
            .with_filters(vec![account_filter(page, db, query).await?])
            .with_paging(page, query, paging))
    }

    async fn load(
        page: &Page,
        db: &mut PgConnection,
        key: &str,
    ) -> Result<Option<Object>, AppError> {
        let (id, date) = read_key(key)?;
        let name = lists::find_snapshot(db, id, date).await?;
        Ok(name.map(|name| dated(page, &name, date)))
    }

    async fn delete(
        _context: &Context<'_>,
        db: &mut PgConnection,
        key: &str,
    ) -> Result<Deletion, AppError> {
        let (id, date) = read_key(key)?;
        lists::delete_snapshot(db, id, date).await?;
        Ok(Deletion::Done)
    }
}

#[derive(Template)]
#[template(path = "admin/reset_prices.html")]
struct ResetPage {
    page: Page,
    /// Assets that have a history, and whether each one is ticked.
    histories: Vec<(AssetHistory, bool)>,
    is_unanswered: bool,
}

impl ResetPage {
    fn total(&self) -> usize {
        let count = |history: &AssetHistory| usize::try_from(history.count).unwrap_or(usize::MAX);
        self.histories
            .iter()
            .map(|(history, _)| count(history))
            .sum()
    }
}

fn chosen_assets(fields: &Fields) -> BTreeSet<i64> {
    fields.all("asset").filter_map(read_number).collect()
}

/// All the assets are ticked, or only those given in the address.
pub async fn ask_reset(
    State(state): State<AppState>,
    page: Page,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let chosen = chosen_assets(&query);
    show_reset(&state, page, &chosen, false).await
}

async fn show_reset(
    state: &AppState,
    page: Page,
    chosen: &BTreeSet<i64>,
    is_unanswered: bool,
) -> Result<Response, AppError> {
    let is_ticked = |history: &AssetHistory| {
        !is_unanswered && (chosen.is_empty() || chosen.contains(&history.asset_id))
    };
    let histories = lists::histories(&state.db).await?.into_iter();
    let histories = histories.map(|history| {
        let is_ticked = is_ticked(&history);
        (history, is_ticked)
    });
    render(&ResetPage {
        page,
        histories: histories.collect(),
        is_unanswered,
    })
}

pub async fn reset(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Form(fields): Form<Fields>,
) -> Result<Response, AppError> {
    let chosen = chosen_assets(&fields);
    if chosen.is_empty() {
        return show_reset(&state, page, &chosen, true).await;
    }
    let chosen: Vec<i64> = chosen.into_iter().collect();
    let mut tx = state.db.begin().await?;
    let deleted = lists::reset_histories(&mut tx, &chosen).await?;
    for history in &deleted {
        let change = NewChange {
            row_count: i32::try_from(history.count).ok(),
            ..NewChange::new(Action::Reset, DailyPrices::SUBJECT, &history.name)
        };
        changes::record(&mut tx, page.user_id()?, &change).await?;
    }
    tx.commit().await?;
    let rows: i64 = deleted.iter().map(|history| history.count).sum();
    let (rows, assets) = (rows.to_string(), deleted.len().to_string());
    let values = [("rows", rows.as_str()), ("assets", assets.as_str())];
    let text = page.lang.text_with("admin.reset.done", &values);
    flash::add(&session, Message::success(text)).await?;
    Ok(go_to(DailyPrices::PATHS.list))
}
