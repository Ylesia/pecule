//! Points of the curves: snapshots of the accounts, daily prices of the assets.
//!
//! A series starts at the last point on or before the asked date, or else at the first one.

use std::collections::{HashMap, HashSet};

use jiff::{Timestamp, civil::Date};
use jiff_sqlx::{Date as SqlDate, Timestamp as SqlTimestamp, ToSqlx};
use rust_decimal::Decimal;
use sqlx::PgPool;

use super::assets::Asset;
use crate::domain::wealth::{history::Point, kinds::PriceSource};

fn sql_date(date: Option<Date>) -> Option<SqlDate> {
    date.map(ToSqlx::to_sqlx)
}

/// Whose snapshots are added together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Household,
    Member(i64),
    Account(i64),
}

/// Wealth in euros, day by day.
pub async fn snapshots(db: &PgPool, scope: Scope, start: Option<Date>) -> sqlx::Result<Vec<Point>> {
    let (member_id, account_id) = match scope {
        Scope::Household => (None, None),
        Scope::Member(id) => (Some(id), None),
        Scope::Account(id) => (None, Some(id)),
    };
    let rows = sqlx::query!(
        r#"WITH shown AS (
               SELECT id FROM accounts
               WHERE ($1::bigint IS NULL OR owner_id = $1) AND ($2::bigint IS NULL OR id = $2)
           )
           SELECT date AS "date: SqlDate", SUM(value_eur) AS "value!",
                  bool_and(is_complete) AS "is_complete!"
           FROM snapshots
           WHERE account_id IN (SELECT id FROM shown)
             AND date >= COALESCE((SELECT MAX(date) FROM snapshots
                                   WHERE account_id IN (SELECT id FROM shown) AND date <= $3),
                                  '-infinity')
           GROUP BY date ORDER BY date"#,
        member_id,
        account_id,
        sql_date(start) as Option<SqlDate>,
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| Point {
            date: row.date.to_jiff(),
            value: row.value,
            is_complete: row.is_complete,
        })
        .collect())
}

fn points(rows: impl Iterator<Item = (SqlDate, Decimal)>) -> Vec<Point> {
    rows.map(|(date, value)| Point {
        date: date.to_jiff(),
        value,
        is_complete: true,
    })
    .collect()
}

/// Daily prices of an asset. Those in a currency it had before are left out.
pub async fn prices(db: &PgPool, asset_id: i64, start: Option<Date>) -> sqlx::Result<Vec<Point>> {
    let rows = sqlx::query!(
        r#"WITH days AS (
               SELECT p.date, p.price FROM daily_prices p
               JOIN assets a ON a.id = p.asset_id AND a.currency = p.currency
               WHERE p.asset_id = $1
           )
           SELECT date AS "date: SqlDate", price FROM days
           WHERE date >= COALESCE((SELECT MAX(date) FROM days WHERE date <= $2), '-infinity')
           ORDER BY date"#,
        asset_id,
        sql_date(start) as Option<SqlDate>,
    )
    .fetch_all(db)
    .await?;
    Ok(points(rows.into_iter().map(|row| (row.date, row.price))))
}

/// Value held in euros, on the days when the quantity is known.
pub async fn held_values(
    db: &PgPool,
    asset_id: i64,
    start: Option<Date>,
) -> sqlx::Result<Vec<Point>> {
    let rows = sqlx::query!(
        r#"WITH days AS (
               SELECT date, value_eur FROM daily_prices
               WHERE asset_id = $1 AND quantity IS NOT NULL AND value_eur IS NOT NULL
           )
           SELECT date AS "date: SqlDate", value_eur AS "value!" FROM days
           WHERE date >= COALESCE((SELECT MAX(date) FROM days WHERE date <= $2), '-infinity')
           ORDER BY date"#,
        asset_id,
        sql_date(start) as Option<SqlDate>,
    )
    .fetch_all(db)
    .await?;
    Ok(points(rows.into_iter().map(|row| (row.date, row.value))))
}

/// First point of the period for each account: the same one as on its own curve. Each account
/// reads one or two rows of the index, however long its history is.
pub async fn account_references(
    db: &PgPool,
    account_ids: &[i64],
    start: Option<Date>,
    today: Date,
) -> sqlx::Result<HashMap<i64, Point>> {
    let rows = sqlx::query!(
        r#"SELECT a.id AS "account_id!", s.date AS "date!: SqlDate", s.value_eur AS "value_eur!",
                  s.is_complete AS "is_complete!"
           FROM unnest($1::bigint[]) AS a (id)
           CROSS JOIN LATERAL (
               (SELECT date, value_eur, is_complete, 1 AS choice FROM snapshots
                WHERE account_id = a.id AND date <= $2 AND date < $3 ORDER BY date DESC LIMIT 1)
               UNION ALL
               (SELECT date, value_eur, is_complete, 2 FROM snapshots
                WHERE account_id = a.id AND date < $3 ORDER BY date LIMIT 1)
               ORDER BY choice LIMIT 1
           ) s"#,
        account_ids,
        sql_date(start) as Option<SqlDate>,
        today.to_sqlx() as SqlDate,
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            let point = Point {
                date: row.date.to_jiff(),
                value: row.value_eur,
                is_complete: row.is_complete,
            };
            (row.account_id, point)
        })
        .collect())
}

/// The same for the price of each asset, in its present currency.
pub async fn price_references(
    db: &PgPool,
    asset_ids: &[i64],
    start: Option<Date>,
    today: Date,
) -> sqlx::Result<HashMap<i64, Point>> {
    let rows = sqlx::query!(
        r#"SELECT a.id AS asset_id, p.date AS "date!: SqlDate", p.price AS "price!"
           FROM assets a
           CROSS JOIN LATERAL (
               (SELECT date, price, 1 AS choice FROM daily_prices
                WHERE asset_id = a.id AND currency = a.currency AND date <= $2 AND date < $3
                ORDER BY date DESC LIMIT 1)
               UNION ALL
               (SELECT date, price, 2 FROM daily_prices
                WHERE asset_id = a.id AND currency = a.currency AND date < $3
                ORDER BY date LIMIT 1)
               ORDER BY choice LIMIT 1
           ) p
           WHERE a.id = ANY($1)"#,
        asset_ids,
        sql_date(start) as Option<SqlDate>,
        today.to_sqlx() as SqlDate,
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            let point = Point {
                date: row.date.to_jiff(),
                value: row.price,
                is_complete: true,
            };
            (row.asset_id, point)
        })
        .collect())
}

/// Value of an account at the end of a day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountSnapshot {
    pub account_id: i64,
    pub value_eur: Decimal,
    /// None when the cost is unknown.
    pub gain_eur: Option<Decimal>,
    pub is_complete: bool,
}

/// All or nothing. The ones already written that day are replaced.
pub async fn save_snapshots(
    db: &PgPool,
    date: Date,
    snapshots: &[AccountSnapshot],
) -> sqlx::Result<()> {
    let mut tx = db.begin().await?;
    for snapshot in snapshots {
        sqlx::query!(
            "INSERT INTO snapshots (account_id, date, value_eur, unrealised_gain_eur, is_complete)
             VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (account_id, date) DO UPDATE
             SET value_eur = EXCLUDED.value_eur, is_complete = EXCLUDED.is_complete,
                 unrealised_gain_eur = EXCLUDED.unrealised_gain_eur",
            snapshot.account_id,
            date.to_sqlx() as SqlDate,
            snapshot.value_eur,
            snapshot.gain_eur,
            snapshot.is_complete,
        )
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await
}

/// Price of an asset on a day, with what is held of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DailyPrice {
    pub asset_id: i64,
    pub price: Decimal,
    pub currency: String,
    pub quantity: Option<Decimal>,
    pub value_eur: Option<Decimal>,
    pub source: PriceSource,
    pub priced_at: Option<Timestamp>,
}

/// The one already written that day is replaced.
pub async fn save_daily_price(db: &PgPool, date: Date, day: &DailyPrice) -> sqlx::Result<()> {
    sqlx::query!(
        "INSERT INTO daily_prices
             (asset_id, date, price, currency, quantity, value_eur, source, priced_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
         ON CONFLICT (asset_id, date) DO UPDATE
         SET price = EXCLUDED.price, currency = EXCLUDED.currency, quantity = EXCLUDED.quantity,
             value_eur = EXCLUDED.value_eur, source = EXCLUDED.source,
             priced_at = EXCLUDED.priced_at",
        day.asset_id,
        date.to_sqlx() as SqlDate,
        day.price,
        day.currency,
        day.quantity,
        day.value_eur,
        day.source as PriceSource,
        day.priced_at.map(ToSqlx::to_sqlx) as Option<SqlTimestamp>,
    )
    .execute(db)
    .await?;
    Ok(())
}

/// The days that already have a price, between two dates.
pub async fn known_days(
    db: &PgPool,
    asset_id: i64,
    first: Date,
    last: Date,
) -> sqlx::Result<HashSet<Date>> {
    let dates = sqlx::query_scalar!(
        r#"SELECT date AS "date: SqlDate" FROM daily_prices
           WHERE asset_id = $1 AND date BETWEEN $2 AND $3"#,
        asset_id,
        first.to_sqlx() as SqlDate,
        last.to_sqlx() as SqlDate,
    )
    .fetch_all(db)
    .await?;
    Ok(dates.into_iter().map(SqlDate::to_jiff).collect())
}

/// Adds prices of the past, without what was held. A day that has a price keeps it.
pub async fn add_past_prices(
    db: &PgPool,
    asset: &Asset,
    days: &[(Date, Decimal, Option<Timestamp>)],
) -> sqlx::Result<()> {
    let mut tx = db.begin().await?;
    for (date, price, priced_at) in days {
        sqlx::query!(
            "INSERT INTO daily_prices (asset_id, date, price, currency, source, priced_at)
             VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT DO NOTHING",
            asset.id,
            date.to_sqlx() as SqlDate,
            price,
            asset.currency,
            asset.price_source as PriceSource,
            priced_at.map(ToSqlx::to_sqlx) as Option<SqlTimestamp>,
        )
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await
}
