//! Accounts, assets and exchange rates, with all their fields.

use jiff::{Timestamp, civil::Date};
use jiff_sqlx::{Date as SqlDate, Timestamp as SqlTimestamp, ToSqlx};
use rust_decimal::Decimal;
use sqlx::{PgConnection, PgPool};

use super::Part;
use crate::domain::{
    icons::{Icon, IconChoice, Pictogram},
    wealth::kinds::{AccountKind, AssetClass, AssetKind, PriceSource, Region, TrackingMode},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountInput {
    pub name: String,
    pub kind: AccountKind,
    pub institution: String,
    pub owner_id: i64,
    pub currency: String,
    pub tracking_mode: TrackingMode,
    pub is_active: bool,
    pub sort_order: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountRow {
    pub id: i64,
    pub fields: AccountInput,
    pub owner_name: Option<String>,
    pub icon: Icon,
}

/// Every account, closed ones included, or the one numbered `id`.
pub async fn accounts(db: &mut PgConnection, id: Option<i64>) -> sqlx::Result<Vec<AccountRow>> {
    let rows = sqlx::query!(
        r#"SELECT a.id, a.name, a.kind AS "kind: AccountKind", a.institution, a.owner_id,
                  m.name AS "owner_name?", a.currency,
                  a.tracking_mode AS "tracking_mode: TrackingMode", a.is_active, a.sort_order,
                  a.icon_choice AS "icon_choice: IconChoice",
                  a.pictogram AS "pictogram: Pictogram", a.logo_hash,
                  d.pictogram AS "of_kind?: Pictogram"
           FROM accounts a JOIN members m ON m.id = a.owner_id
           LEFT JOIN default_icons d ON d.kind = 'account.' || a.kind
           WHERE $1::bigint IS NULL OR a.id = $1
           ORDER BY m.sort_order, a.sort_order, a.name, a.id"#,
        id
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| AccountRow {
            id: row.id,
            fields: AccountInput {
                name: row.name,
                kind: row.kind,
                institution: row.institution,
                owner_id: row.owner_id,
                currency: row.currency,
                tracking_mode: row.tracking_mode,
                is_active: row.is_active,
                sort_order: row.sort_order,
            },
            owner_name: row.owner_name,
            icon: Icon {
                choice: row.icon_choice,
                pictogram: row.pictogram,
                logo: row.logo_hash,
                of_kind: row.of_kind,
            },
        })
        .collect())
}

/// `id` is None for a new account. Its number comes back.
pub async fn save_account(
    db: &mut PgConnection,
    id: Option<i64>,
    account: &AccountInput,
) -> sqlx::Result<i64> {
    let Some(id) = id else {
        return sqlx::query_scalar!(
            "INSERT INTO accounts (name, kind, institution, owner_id, currency, tracking_mode,
                 is_active, sort_order)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING id",
            account.name,
            account.kind as AccountKind,
            account.institution,
            account.owner_id,
            account.currency,
            account.tracking_mode as TrackingMode,
            account.is_active,
            account.sort_order,
        )
        .fetch_one(db)
        .await;
    };
    sqlx::query!(
        "UPDATE accounts SET name = $2, kind = $3, institution = $4, owner_id = $5, currency = $6,
             tracking_mode = $7, is_active = $8, sort_order = $9
         WHERE id = $1",
        id,
        account.name,
        account.kind as AccountKind,
        account.institution,
        account.owner_id,
        account.currency,
        account.tracking_mode as TrackingMode,
        account.is_active,
        account.sort_order,
    )
    .execute(db)
    .await?;
    Ok(id)
}

/// What an account already has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccountContent {
    pub has_holdings: bool,
    pub has_balances: bool,
    /// Snapshots or contributions: deleting it would change the past.
    pub has_history: bool,
}

/// A holding added at the same moment waits until the end of the transaction. Apart from what
/// is read below: the agents can only read.
pub async fn lock_account(db: &mut PgConnection, id: i64) -> sqlx::Result<()> {
    sqlx::query!("SELECT id FROM accounts WHERE id = $1 FOR UPDATE", id)
        .fetch_optional(db)
        .await?;
    Ok(())
}

pub async fn account_content(db: &mut PgConnection, id: i64) -> sqlx::Result<AccountContent> {
    sqlx::query_as!(
        AccountContent,
        r#"SELECT EXISTS (SELECT 1 FROM holdings WHERE account_id = $1) AS "has_holdings!",
                  EXISTS (SELECT 1 FROM manual_balances WHERE account_id = $1) AS "has_balances!",
                  EXISTS (SELECT 1 FROM snapshots WHERE account_id = $1)
                  OR EXISTS (SELECT 1 FROM contributions WHERE account_id = $1)
                      AS "has_history!""#,
        id
    )
    .fetch_one(db)
    .await
}

/// Its holdings and balances go with it.
pub async fn delete_account(db: &mut PgConnection, id: i64) -> sqlx::Result<()> {
    sqlx::query!("DELETE FROM accounts WHERE id = $1", id)
        .execute(db)
        .await?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetInput {
    pub name: String,
    pub isin: String,
    pub symbol: String,
    pub kind: AssetKind,
    pub currency: String,
    pub price_source: PriceSource,
    pub asset_class: AssetClass,
    pub region: Region,
    pub sector: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetRow {
    pub id: i64,
    pub fields: AssetInput,
    pub last_price: Option<Decimal>,
    pub last_price_at: Option<Timestamp>,
    pub last_price_source: Option<PriceSource>,
    pub icon: Icon,
}

pub async fn assets(db: &mut PgConnection, id: Option<i64>) -> sqlx::Result<Vec<AssetRow>> {
    let rows = sqlx::query!(
        r#"SELECT a.id, a.name, a.isin, a.symbol, a.kind AS "kind: AssetKind", a.currency,
                  a.price_source AS "price_source: PriceSource",
                  a.asset_class AS "asset_class: AssetClass", a.region AS "region: Region",
                  a.sector, a.last_price, a.last_price_at AS "last_price_at: SqlTimestamp",
                  a.last_price_source AS "last_price_source: PriceSource",
                  a.icon_choice AS "icon_choice: IconChoice",
                  a.pictogram AS "pictogram: Pictogram", a.logo_hash,
                  d.pictogram AS "of_kind?: Pictogram"
           FROM assets a LEFT JOIN default_icons d ON d.kind = 'asset.' || a.kind
           WHERE $1::bigint IS NULL OR a.id = $1 ORDER BY a.name, a.id"#,
        id
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| AssetRow {
            id: row.id,
            fields: AssetInput {
                name: row.name,
                isin: row.isin,
                symbol: row.symbol,
                kind: row.kind,
                currency: row.currency,
                price_source: row.price_source,
                asset_class: row.asset_class,
                region: row.region,
                sector: row.sector,
            },
            last_price: row.last_price,
            last_price_at: row.last_price_at.map(SqlTimestamp::to_jiff),
            last_price_source: row.last_price_source,
            icon: Icon {
                choice: row.icon_choice,
                pictogram: row.pictogram,
                logo: row.logo_hash,
                of_kind: row.of_kind,
            },
        })
        .collect())
}

/// `id` is None for a new asset. Its number comes back.
pub async fn save_asset(
    db: &mut PgConnection,
    id: Option<i64>,
    asset: &AssetInput,
) -> sqlx::Result<i64> {
    let Some(id) = id else {
        return sqlx::query_scalar!(
            "INSERT INTO assets (name, isin, symbol, kind, currency, price_source, asset_class,
                 region, sector)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING id",
            asset.name,
            asset.isin,
            asset.symbol,
            asset.kind as AssetKind,
            asset.currency,
            asset.price_source as PriceSource,
            asset.asset_class as AssetClass,
            asset.region as Region,
            asset.sector,
        )
        .fetch_one(db)
        .await;
    };
    sqlx::query!(
        "UPDATE assets SET name = $2, isin = $3, symbol = $4, kind = $5, currency = $6,
             price_source = $7, asset_class = $8, region = $9, sector = $10
         WHERE id = $1",
        id,
        asset.name,
        asset.isin,
        asset.symbol,
        asset.kind as AssetKind,
        asset.currency,
        asset.price_source as PriceSource,
        asset.asset_class as AssetClass,
        asset.region as Region,
        asset.sector,
    )
    .execute(db)
    .await?;
    Ok(id)
}

/// The price shown, typed by an administrator. None removes it. The history of prices stays.
pub async fn set_last_price(
    db: &mut PgConnection,
    id: i64,
    price: Option<(Decimal, Timestamp)>,
) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE assets SET last_price = $2, last_price_at = $3,
             last_price_source = CASE WHEN $2::numeric IS NULL THEN NULL ELSE 'manual' END
         WHERE id = $1",
        id,
        price.map(|(price, _)| price),
        price.map(|(_, time)| time.to_sqlx()) as Option<SqlTimestamp>,
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Its prices go with it. Refused by the database while an account holds it.
pub async fn delete_asset(db: &mut PgConnection, id: i64) -> sqlx::Result<()> {
    sqlx::query!("DELETE FROM assets WHERE id = $1", id)
        .execute(db)
        .await?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RateRow {
    pub currency: String,
    pub date: Date,
    pub rate: Decimal,
    /// Typed in the administration, not given by the European Central Bank.
    pub is_manual: bool,
}

pub async fn rates(db: &PgPool, currency: &str, part: Part) -> sqlx::Result<Vec<RateRow>> {
    let rows = sqlx::query!(
        r#"SELECT currency, date AS "date: SqlDate", rate, source = 'manual' AS "is_manual!"
           FROM exchange_rates WHERE $1 = '' OR currency = $1
           ORDER BY date DESC, currency LIMIT $2 OFFSET $3"#,
        currency,
        part.limit,
        part.offset,
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| RateRow {
            currency: row.currency,
            date: row.date.to_jiff(),
            rate: row.rate,
            is_manual: row.is_manual,
        })
        .collect())
}

pub async fn rate_currencies(db: &PgPool) -> sqlx::Result<Vec<String>> {
    sqlx::query_scalar!("SELECT DISTINCT currency FROM exchange_rates ORDER BY currency")
        .fetch_all(db)
        .await
}

pub async fn find_rate(
    db: &mut PgConnection,
    currency: &str,
    date: Date,
) -> sqlx::Result<Option<Decimal>> {
    sqlx::query_scalar!(
        "SELECT rate FROM exchange_rates WHERE currency = $1 AND date = $2",
        currency,
        date.to_sqlx() as SqlDate,
    )
    .fetch_optional(db)
    .await
}

pub async fn add_rate(
    db: &mut PgConnection,
    currency: &str,
    date: Date,
    rate: Decimal,
) -> sqlx::Result<()> {
    sqlx::query!(
        "INSERT INTO exchange_rates (currency, date, rate, source) VALUES ($1, $2, $3, 'manual')",
        currency,
        date.to_sqlx() as SqlDate,
        rate,
    )
    .execute(db)
    .await?;
    Ok(())
}

pub async fn update_rate(
    db: &mut PgConnection,
    currency: &str,
    date: Date,
    rate: Decimal,
) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE exchange_rates SET rate = $3, source = 'manual'
         WHERE currency = $1 AND date = $2 AND rate <> $3",
        currency,
        date.to_sqlx() as SqlDate,
        rate,
    )
    .execute(db)
    .await?;
    Ok(())
}

pub async fn delete_rate(db: &mut PgConnection, currency: &str, date: Date) -> sqlx::Result<()> {
    sqlx::query!(
        "DELETE FROM exchange_rates WHERE currency = $1 AND date = $2",
        currency,
        date.to_sqlx() as SqlDate,
    )
    .execute(db)
    .await?;
    Ok(())
}
