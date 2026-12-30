//! Lists to read only, latest first.

use jiff::{Timestamp, civil::Date};
use jiff_sqlx::{Date as SqlDate, Timestamp as SqlTimestamp, ToSqlx};
use rust_decimal::Decimal;
use sqlx::{PgConnection, PgPool, types::Json};

use super::Part;
use crate::{
    domain::{
        budget::Status,
        wealth::kinds::{ContributionKind, PriceSource, StartedBy, UpdateCategory},
    },
    modules::ModuleSwitches,
    prices::update::Line,
};

/// What a balance or a contribution shows: both come from an account.
pub struct AccountLine {
    pub account_id: i64,
    pub account_name: String,
    pub currency: String,
    pub date: Date,
    /// None for a balance.
    pub kind: Option<ContributionKind>,
    pub amount: Decimal,
    pub note: String,
    pub created_by: Option<String>,
}

pub async fn balances(
    db: &PgPool,
    account_id: Option<i64>,
    part: Part,
) -> sqlx::Result<Vec<AccountLine>> {
    let rows = sqlx::query!(
        r#"SELECT a.id, a.name, a.currency, b.date AS "date: SqlDate", b.value, b.note,
                  u.username AS "username?"
           FROM manual_balances b JOIN accounts a ON a.id = b.account_id
           LEFT JOIN users u ON u.id = b.created_by
           WHERE $1::bigint IS NULL OR a.id = $1
           ORDER BY b.date DESC, a.name, b.id LIMIT $2 OFFSET $3"#,
        account_id,
        part.limit,
        part.offset,
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| AccountLine {
            account_id: row.id,
            account_name: row.name,
            currency: row.currency,
            date: row.date.to_jiff(),
            kind: None,
            amount: row.value,
            note: row.note,
            created_by: row.username,
        })
        .collect())
}

pub async fn contributions(
    db: &PgPool,
    account_id: Option<i64>,
    part: Part,
) -> sqlx::Result<Vec<AccountLine>> {
    let rows = sqlx::query!(
        r#"SELECT a.id, a.name, a.currency, c.date AS "date: SqlDate",
                  c.kind AS "kind: ContributionKind", c.amount, c.label, u.username AS "username?"
           FROM contributions c JOIN accounts a ON a.id = c.account_id
           LEFT JOIN users u ON u.id = c.created_by
           WHERE $1::bigint IS NULL OR a.id = $1
           ORDER BY c.date DESC, a.name, c.id LIMIT $2 OFFSET $3"#,
        account_id,
        part.limit,
        part.offset,
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| AccountLine {
            account_id: row.id,
            account_name: row.name,
            currency: row.currency,
            date: row.date.to_jiff(),
            kind: Some(row.kind),
            amount: row.amount,
            note: row.label,
            created_by: row.username,
        })
        .collect())
}

pub struct HoldingLine {
    pub account_id: i64,
    pub account_name: String,
    pub asset_name: String,
    pub currency: String,
    pub quantity: Decimal,
    pub average_cost: Decimal,
    pub updated_at: Timestamp,
}

pub async fn holdings(
    db: &PgPool,
    account_id: Option<i64>,
    part: Part,
) -> sqlx::Result<Vec<HoldingLine>> {
    let rows = sqlx::query!(
        r#"SELECT a.id, a.name AS account_name, s.name AS asset_name, s.currency, h.quantity,
                  h.average_cost, h.updated_at AS "updated_at: SqlTimestamp"
           FROM holdings h JOIN accounts a ON a.id = h.account_id
           JOIN assets s ON s.id = h.asset_id
           WHERE $1::bigint IS NULL OR a.id = $1
           ORDER BY a.name, s.name, h.id LIMIT $2 OFFSET $3"#,
        account_id,
        part.limit,
        part.offset,
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| HoldingLine {
            account_id: row.id,
            account_name: row.account_name,
            asset_name: row.asset_name,
            currency: row.currency,
            quantity: row.quantity,
            average_cost: row.average_cost,
            updated_at: row.updated_at.to_jiff(),
        })
        .collect())
}

pub struct PriceLine {
    pub asset_name: String,
    pub price: Decimal,
    pub currency: String,
    pub priced_at: Timestamp,
    pub source: PriceSource,
    pub created_at: Timestamp,
}

pub async fn prices(
    db: &PgPool,
    asset_id: Option<i64>,
    part: Part,
) -> sqlx::Result<Vec<PriceLine>> {
    let rows = sqlx::query!(
        r#"SELECT s.name, p.price, s.currency, p.priced_at AS "priced_at: SqlTimestamp",
                  p.source AS "source: PriceSource", p.created_at AS "created_at: SqlTimestamp"
           FROM prices p JOIN assets s ON s.id = p.asset_id
           WHERE $1::bigint IS NULL OR s.id = $1
           ORDER BY p.priced_at DESC, s.name, p.id LIMIT $2 OFFSET $3"#,
        asset_id,
        part.limit,
        part.offset,
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| PriceLine {
            asset_name: row.name,
            price: row.price,
            currency: row.currency,
            priced_at: row.priced_at.to_jiff(),
            source: row.source,
            created_at: row.created_at.to_jiff(),
        })
        .collect())
}

pub struct DailyPriceLine {
    pub asset_id: i64,
    pub asset_name: String,
    pub date: Date,
    pub price: Decimal,
    pub currency: String,
    pub quantity: Option<Decimal>,
    pub value_eur: Option<Decimal>,
    pub source: PriceSource,
}

pub async fn daily_prices(
    db: &PgPool,
    asset_id: Option<i64>,
    part: Part,
) -> sqlx::Result<Vec<DailyPriceLine>> {
    let rows = sqlx::query!(
        r#"SELECT s.id, s.name, d.date AS "date: SqlDate", d.price, d.currency, d.quantity,
                  d.value_eur, d.source AS "source: PriceSource"
           FROM daily_prices d JOIN assets s ON s.id = d.asset_id
           WHERE $1::bigint IS NULL OR s.id = $1
           ORDER BY d.date DESC, s.name, s.id LIMIT $2 OFFSET $3"#,
        asset_id,
        part.limit,
        part.offset,
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| DailyPriceLine {
            asset_id: row.id,
            asset_name: row.name,
            date: row.date.to_jiff(),
            price: row.price,
            currency: row.currency,
            quantity: row.quantity,
            value_eur: row.value_eur,
            source: row.source,
        })
        .collect())
}

/// Name of the asset, when it has a price that day.
pub async fn find_daily_price(
    db: &mut PgConnection,
    asset_id: i64,
    date: Date,
) -> sqlx::Result<Option<String>> {
    sqlx::query_scalar!(
        "SELECT s.name FROM daily_prices d JOIN assets s ON s.id = d.asset_id
         WHERE d.asset_id = $1 AND d.date = $2",
        asset_id,
        date.to_sqlx() as SqlDate,
    )
    .fetch_optional(db)
    .await
}

/// Deletes one point of a curve.
pub async fn delete_daily_price(
    db: &mut PgConnection,
    asset_id: i64,
    date: Date,
) -> sqlx::Result<()> {
    sqlx::query!(
        "DELETE FROM daily_prices WHERE asset_id = $1 AND date = $2",
        asset_id,
        date.to_sqlx() as SqlDate,
    )
    .execute(db)
    .await?;
    Ok(())
}

/// An asset, and the number of its daily prices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetHistory {
    pub asset_id: i64,
    pub name: String,
    pub count: i64,
}

/// The assets that have daily prices, by name.
pub async fn histories(db: &PgPool) -> sqlx::Result<Vec<AssetHistory>> {
    sqlx::query_as!(
        AssetHistory,
        r#"SELECT s.id AS asset_id, s.name, count(*) AS "count!"
           FROM daily_prices d JOIN assets s ON s.id = d.asset_id
           GROUP BY s.id ORDER BY s.name, s.id"#
    )
    .fetch_all(db)
    .await
}

/// Deletes the daily prices of these assets and nothing else. Says what was deleted.
pub async fn reset_histories(
    db: &mut PgConnection,
    asset_ids: &[i64],
) -> sqlx::Result<Vec<AssetHistory>> {
    sqlx::query_as!(
        AssetHistory,
        r#"WITH deleted AS (DELETE FROM daily_prices WHERE asset_id = ANY($1) RETURNING asset_id)
           SELECT s.id AS asset_id, s.name, count(*) AS "count!"
           FROM deleted d JOIN assets s ON s.id = d.asset_id
           GROUP BY s.id, s.name ORDER BY s.name, s.id"#,
        asset_ids,
    )
    .fetch_all(db)
    .await
}

pub struct SnapshotLine {
    pub account_id: i64,
    pub account_name: String,
    pub date: Date,
    pub value_eur: Decimal,
    pub unrealised_gain_eur: Option<Decimal>,
    pub is_complete: bool,
}

pub async fn snapshots(
    db: &PgPool,
    account_id: Option<i64>,
    part: Part,
) -> sqlx::Result<Vec<SnapshotLine>> {
    let rows = sqlx::query!(
        r#"SELECT a.id, a.name, s.date AS "date: SqlDate", s.value_eur, s.unrealised_gain_eur,
                  s.is_complete
           FROM snapshots s JOIN accounts a ON a.id = s.account_id
           WHERE $1::bigint IS NULL OR a.id = $1
           ORDER BY s.date DESC, a.name, a.id LIMIT $2 OFFSET $3"#,
        account_id,
        part.limit,
        part.offset,
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| SnapshotLine {
            account_id: row.id,
            account_name: row.name,
            date: row.date.to_jiff(),
            value_eur: row.value_eur,
            unrealised_gain_eur: row.unrealised_gain_eur,
            is_complete: row.is_complete,
        })
        .collect())
}

/// Name of the account, when it has a snapshot that day.
pub async fn find_snapshot(
    db: &mut PgConnection,
    account_id: i64,
    date: Date,
) -> sqlx::Result<Option<String>> {
    sqlx::query_scalar!(
        "SELECT a.name FROM snapshots s JOIN accounts a ON a.id = s.account_id
         WHERE s.account_id = $1 AND s.date = $2",
        account_id,
        date.to_sqlx() as SqlDate,
    )
    .fetch_optional(db)
    .await
}

pub async fn delete_snapshot(
    db: &mut PgConnection,
    account_id: i64,
    date: Date,
) -> sqlx::Result<()> {
    sqlx::query!(
        "DELETE FROM snapshots WHERE account_id = $1 AND date = $2",
        account_id,
        date.to_sqlx() as SqlDate,
    )
    .execute(db)
    .await?;
    Ok(())
}

pub struct RunLine {
    pub id: i64,
    pub category: UpdateCategory,
    pub started_by: StartedBy,
    pub started_at: Timestamp,
    pub finished_at: Option<Timestamp>,
    pub updated: i32,
    pub skipped: i32,
    pub errors: i32,
    /// Filled for one run only: the list does not show them.
    pub lines: Vec<Line>,
}

pub async fn price_updates(db: &PgPool, category: &str, part: Part) -> sqlx::Result<Vec<RunLine>> {
    let rows = sqlx::query!(
        r#"SELECT id, category AS "category: UpdateCategory", started_by AS "started_by: StartedBy",
                  started_at AS "started_at: SqlTimestamp",
                  finished_at AS "finished_at: SqlTimestamp",
                  updated_count, skipped_count, error_count
           FROM price_update_runs WHERE $1 = '' OR category = $1
           ORDER BY started_at DESC, id DESC LIMIT $2 OFFSET $3"#,
        category,
        part.limit,
        part.offset,
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| RunLine {
            id: row.id,
            category: row.category,
            started_by: row.started_by,
            started_at: row.started_at.to_jiff(),
            finished_at: row.finished_at.map(SqlTimestamp::to_jiff),
            updated: row.updated_count,
            skipped: row.skipped_count,
            errors: row.error_count,
            lines: Vec::new(),
        })
        .collect())
}

pub async fn price_update(db: &PgPool, id: i64) -> sqlx::Result<Option<RunLine>> {
    let row = sqlx::query!(
        r#"SELECT id, category AS "category: UpdateCategory", started_by AS "started_by: StartedBy",
                  started_at AS "started_at: SqlTimestamp",
                  finished_at AS "finished_at: SqlTimestamp",
                  updated_count, skipped_count, error_count, lines AS "lines: Json<Vec<Line>>"
           FROM price_update_runs WHERE id = $1"#,
        id,
    )
    .fetch_optional(db)
    .await?;
    Ok(row.map(|row| RunLine {
        id: row.id,
        category: row.category,
        started_by: row.started_by,
        started_at: row.started_at.to_jiff(),
        finished_at: row.finished_at.map(SqlTimestamp::to_jiff),
        updated: row.updated_count,
        skipped: row.skipped_count,
        errors: row.error_count,
        lines: row.lines.0,
    }))
}

pub struct IncidentLine {
    pub category: UpdateCategory,
    pub opened_at: Timestamp,
    pub last_success_at: Option<Timestamp>,
    pub recovered_at: Option<Timestamp>,
    pub alert_sent: bool,
    pub recovery_sent: bool,
}

pub async fn incidents(db: &PgPool, part: Part) -> sqlx::Result<Vec<IncidentLine>> {
    let rows = sqlx::query!(
        r#"SELECT category AS "category: UpdateCategory", opened_at AS "opened_at: SqlTimestamp",
                  last_success_at AS "last_success_at: SqlTimestamp",
                  recovered_at AS "recovered_at: SqlTimestamp", alert_sent, recovery_sent
           FROM price_source_incidents ORDER BY opened_at DESC, id DESC LIMIT $1 OFFSET $2"#,
        part.limit,
        part.offset,
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| IncidentLine {
            category: row.category,
            opened_at: row.opened_at.to_jiff(),
            last_success_at: row.last_success_at.map(SqlTimestamp::to_jiff),
            recovered_at: row.recovered_at.map(SqlTimestamp::to_jiff),
            alert_sent: row.alert_sent,
            recovery_sent: row.recovery_sent,
        })
        .collect())
}

pub struct ScenarioLine {
    pub id: i64,
    pub module: String,
    pub name: String,
    pub created_by: Option<String>,
    pub updated_by: Option<String>,
    pub updated_at: Timestamp,
}

/// Those of the modules that are switched on.
pub async fn scenarios(
    db: &PgPool,
    modules: ModuleSwitches,
    search: &str,
    part: Part,
) -> sqlx::Result<Vec<ScenarioLine>> {
    let enabled: Vec<String> = modules
        .fields()
        .into_iter()
        .filter(|(_, _, is_on)| *is_on)
        .map(|(code, _, _)| code.to_owned())
        .collect();
    let rows = sqlx::query!(
        r#"SELECT s.id, s.module, s.name, c.username AS "created_by?", u.username AS "updated_by?",
                  s.updated_at AS "updated_at: SqlTimestamp"
           FROM scenarios s LEFT JOIN users c ON c.id = s.created_by
           LEFT JOIN users u ON u.id = s.updated_by
           WHERE s.module = ANY($1) AND strpos(lower(s.name), lower($2)) > 0
           ORDER BY s.updated_at DESC, s.id DESC LIMIT $3 OFFSET $4"#,
        &enabled,
        search,
        part.limit,
        part.offset,
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| ScenarioLine {
            id: row.id,
            module: row.module,
            name: row.name,
            created_by: row.created_by,
            updated_by: row.updated_by,
            updated_at: row.updated_at.to_jiff(),
        })
        .collect())
}

pub struct EntryLine {
    pub id: i64,
    pub month: Date,
    pub category_name: String,
    pub amount: Decimal,
    /// None for the shared member.
    pub member_name: Option<String>,
    pub status: Status,
    pub source: String,
    pub note: String,
    pub created_by: Option<String>,
}

#[derive(Debug, Default)]
pub struct EntryFilter<'a> {
    pub month: Option<Date>,
    pub category_id: Option<i64>,
    pub member_id: Option<i64>,
    pub status: &'a str,
    pub source: &'a str,
    /// In the note or in the name of the category.
    pub search: &'a str,
}

pub async fn budget_entries(
    db: &PgPool,
    filter: &EntryFilter<'_>,
    part: Part,
) -> sqlx::Result<Vec<EntryLine>> {
    let rows = sqlx::query!(
        r#"SELECT e.id, e.month AS "month: SqlDate", c.name AS category_name, e.amount,
                  m.name AS "member_name?", e.status AS "status: Status", e.source, e.note,
                  u.username AS "created_by?"
           FROM budget_entries e JOIN categories c ON c.id = e.category_id
           JOIN members m ON m.id = e.member_id LEFT JOIN users u ON u.id = e.created_by
           WHERE ($1::date IS NULL OR e.month = $1) AND ($2::bigint IS NULL OR c.id = $2)
             AND ($3::bigint IS NULL OR m.id = $3) AND ($4 = '' OR e.status = $4)
             AND ($5 = '' OR e.source = $5)
             AND ($6 = '' OR strpos(lower(e.note), lower($6)) > 0
                  OR strpos(lower(c.name), lower($6)) > 0)
           ORDER BY e.month DESC, e.created_at DESC, e.id DESC LIMIT $7 OFFSET $8"#,
        filter.month.map(ToSqlx::to_sqlx) as Option<SqlDate>,
        filter.category_id,
        filter.member_id,
        filter.status,
        filter.source,
        filter.search,
        part.limit,
        part.offset,
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| EntryLine {
            id: row.id,
            month: row.month.to_jiff(),
            category_name: row.category_name,
            amount: row.amount,
            member_name: row.member_name,
            status: row.status,
            source: row.source,
            note: row.note,
            created_by: row.created_by,
        })
        .collect())
}

/// Undoes "not this month". None when the entry is no longer skipped, else its category.
pub async fn restore_entry(db: &mut PgConnection, id: i64) -> sqlx::Result<Option<String>> {
    sqlx::query_scalar!(
        "UPDATE budget_entries e SET status = 'expected', updated_at = now() FROM categories c
         WHERE c.id = e.category_id AND e.id = $1 AND e.status = 'skipped' RETURNING c.name",
        id,
    )
    .fetch_optional(db)
    .await
}
