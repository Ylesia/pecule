//! Assets, their prices, and the exchange rates.

use jiff::{Timestamp, civil::Date};
use jiff_sqlx::{Date as SqlDate, Timestamp as SqlTimestamp, ToSqlx};
use rust_decimal::Decimal;
use sqlx::{PgExecutor, PgPool};

use crate::domain::{
    icons::{Icon, IconChoice, Pictogram},
    wealth::{
        kinds::{AssetClass, AssetKind, PriceSource, Region},
        valuation::Rates,
    },
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub id: i64,
    pub name: String,
    pub isin: String,
    /// What its price source calls it.
    pub symbol: String,
    pub kind: AssetKind,
    pub currency: String,
    pub price_source: PriceSource,
    pub asset_class: AssetClass,
    pub region: Region,
    pub last_price: Option<Decimal>,
    pub last_price_at: Option<Timestamp>,
    /// Where the last price comes from.
    pub last_price_source: Option<PriceSource>,
    pub icon: Icon,
}

impl Asset {
    /// Its price moves day and night.
    pub fn is_crypto(&self) -> bool {
        self.kind == AssetKind::Crypto || self.price_source == PriceSource::CoinMarketCap
    }
}

/// These assets, or all of them, by name.
async fn select(db: impl PgExecutor<'_>, ids: Option<&[i64]>) -> sqlx::Result<Vec<Asset>> {
    let rows = sqlx::query!(
        r#"SELECT a.id, a.name, a.isin, a.symbol, a.kind AS "kind: AssetKind", a.currency,
                  a.price_source AS "price_source: PriceSource",
                  a.asset_class AS "asset_class: AssetClass", a.region AS "region: Region",
                  a.last_price, a.last_price_at AS "last_price_at: SqlTimestamp",
                  a.last_price_source AS "last_price_source: PriceSource",
                  a.icon_choice AS "icon_choice: IconChoice",
                  a.pictogram AS "pictogram: Pictogram", a.logo_hash,
                  d.pictogram AS "of_kind?: Pictogram"
           FROM assets a LEFT JOIN default_icons d ON d.kind = 'asset.' || a.kind
           WHERE $1::bigint[] IS NULL OR a.id = ANY($1) ORDER BY a.name, a.id"#,
        ids,
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| Asset {
            id: row.id,
            name: row.name,
            isin: row.isin,
            symbol: row.symbol,
            kind: row.kind,
            currency: row.currency,
            price_source: row.price_source,
            asset_class: row.asset_class,
            region: row.region,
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

pub async fn all(db: impl PgExecutor<'_>) -> sqlx::Result<Vec<Asset>> {
    select(db, None).await
}

pub async fn with_ids(db: &PgPool, ids: &[i64]) -> sqlx::Result<Vec<Asset>> {
    select(db, Some(ids)).await
}

pub async fn find(db: &PgPool, id: i64) -> sqlx::Result<Option<Asset>> {
    Ok(select(db, Some(&[id])).await?.pop())
}

/// The assets held in an active account valued from its holdings.
pub async fn held(db: &PgPool) -> sqlx::Result<Vec<Asset>> {
    let ids = sqlx::query_scalar!(
        "SELECT DISTINCT h.asset_id FROM holdings h JOIN accounts a ON a.id = h.account_id
         WHERE a.is_active AND a.tracking_mode = 'holdings'"
    )
    .fetch_all(db)
    .await?;
    with_ids(db, &ids).await
}

/// Keeps a price given by a source. True when it becomes the one shown: a newer one, typed by
/// hand for example, stays.
pub async fn receive_price(
    db: &PgPool,
    asset_id: i64,
    price: Decimal,
    priced_at: Timestamp,
    source: PriceSource,
) -> sqlx::Result<bool> {
    let mut tx = db.begin().await?;
    sqlx::query!(
        "INSERT INTO prices (asset_id, priced_at, price, source) VALUES ($1, $2, $3, $4)
         ON CONFLICT DO NOTHING",
        asset_id,
        priced_at.to_sqlx() as SqlTimestamp,
        price,
        source as PriceSource,
    )
    .execute(&mut *tx)
    .await?;
    // One statement: the button and the worker can receive prices at the same time.
    let shown = sqlx::query!(
        "UPDATE assets SET last_price = $2, last_price_at = $3, last_price_source = $4
         WHERE id = $1 AND (last_price_at IS NULL OR last_price_at < $3)",
        asset_id,
        price,
        priced_at.to_sqlx() as SqlTimestamp,
        source as PriceSource,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(shown.rows_affected() > 0)
}

/// Keeps a rate of the European Central Bank. False when it was already known.
pub async fn receive_rate(
    db: &PgPool,
    currency: &str,
    date: Date,
    rate: Decimal,
) -> sqlx::Result<bool> {
    let changed = sqlx::query!(
        "INSERT INTO exchange_rates (currency, date, rate, source) VALUES ($1, $2, $3, 'ecb')
         ON CONFLICT (currency, date) DO UPDATE SET rate = EXCLUDED.rate, source = 'ecb'
         WHERE exchange_rates.rate <> EXCLUDED.rate",
        currency,
        date.to_sqlx() as SqlDate,
        rate,
    )
    .execute(db)
    .await?;
    Ok(changed.rows_affected() > 0)
}

/// Keeps a price typed by hand, which becomes the one shown.
pub async fn type_price(
    db: &PgPool,
    asset_id: i64,
    price: Decimal,
    now: Timestamp,
) -> sqlx::Result<()> {
    let mut tx = db.begin().await?;
    sqlx::query!(
        "UPDATE assets SET last_price = $2, last_price_at = $3, last_price_source = 'manual'
         WHERE id = $1",
        asset_id,
        price,
        now.to_sqlx() as SqlTimestamp,
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "INSERT INTO prices (asset_id, priced_at, price, source) VALUES ($1, $2, $3, 'manual')
         ON CONFLICT (asset_id, priced_at, source) DO UPDATE SET price = EXCLUDED.price",
        asset_id,
        now.to_sqlx() as SqlTimestamp,
        price,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}

/// The latest rate of each currency, and its date.
#[derive(Debug, Clone, Default)]
pub struct LatestRates {
    pub rates: Rates,
    pub dates: Vec<(String, Date)>,
}

pub async fn latest_rates(db: &PgPool) -> sqlx::Result<LatestRates> {
    let rows = sqlx::query!(
        r#"SELECT DISTINCT ON (currency) currency, date AS "date: SqlDate", rate
           FROM exchange_rates ORDER BY currency, date DESC"#
    )
    .fetch_all(db)
    .await?;
    let mut latest = LatestRates::default();
    for row in rows {
        latest
            .dates
            .push((row.currency.clone(), row.date.to_jiff()));
        latest.rates.insert(row.currency, row.rate);
    }
    Ok(latest)
}
