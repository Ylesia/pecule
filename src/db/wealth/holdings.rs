//! What an account holds of an asset.

use rust_decimal::Decimal;
use sqlx::{PgExecutor, PgPool};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Holding {
    pub id: i64,
    pub account_id: i64,
    pub account_name: String,
    /// None for the shared member.
    pub owner_name: Option<String>,
    pub asset_id: i64,
    pub asset_name: String,
    pub quantity: Decimal,
    /// In the currency of the asset.
    pub average_cost: Decimal,
}

/// The one numbered `id`, those of these accounts, or those of an asset in the active accounts.
async fn select(
    db: impl PgExecutor<'_>,
    id: Option<i64>,
    account_ids: &[i64],
    asset_id: Option<i64>,
) -> sqlx::Result<Vec<Holding>> {
    sqlx::query_as!(
        Holding,
        r#"SELECT h.id, h.account_id, a.name AS account_name, m.name AS "owner_name?",
                  h.asset_id, s.name AS asset_name, h.quantity, h.average_cost
           FROM holdings h
           JOIN accounts a ON a.id = h.account_id
           JOIN members m ON m.id = a.owner_id
           JOIN assets s ON s.id = h.asset_id
           WHERE h.id = $1 OR h.account_id = ANY($2) OR (h.asset_id = $3 AND a.is_active)
           ORDER BY m.sort_order, a.sort_order, a.name, s.name, h.id"#,
        id,
        account_ids,
        asset_id,
    )
    .fetch_all(db)
    .await
}

pub async fn find(db: impl PgExecutor<'_>, id: i64) -> sqlx::Result<Option<Holding>> {
    Ok(select(db, Some(id), &[], None).await?.pop())
}

/// In each account, by name of asset.
pub async fn of_accounts(
    db: impl PgExecutor<'_>,
    account_ids: &[i64],
) -> sqlx::Result<Vec<Holding>> {
    select(db, None, account_ids, None).await
}

/// In the active accounts only.
pub async fn of_asset(db: &PgPool, asset_id: i64) -> sqlx::Result<Vec<Holding>> {
    select(db, None, &[], Some(asset_id)).await
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoldingInput {
    pub asset_id: i64,
    pub quantity: Decimal,
    pub average_cost: Decimal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Saved {
    /// Its number.
    Done(i64),
    /// The account already holds this asset.
    Duplicate,
}

/// The database refuses a second holding of the same asset, even when two pages act together.
fn saved(result: sqlx::Result<i64>) -> sqlx::Result<Saved> {
    match result {
        Ok(id) => Ok(Saved::Done(id)),
        Err(sqlx::Error::Database(error)) if error.is_unique_violation() => Ok(Saved::Duplicate),
        Err(error) => Err(error),
    }
}

pub async fn add(
    db: impl PgExecutor<'_>,
    account_id: i64,
    input: &HoldingInput,
) -> sqlx::Result<Saved> {
    saved(
        sqlx::query_scalar!(
            "INSERT INTO holdings (account_id, asset_id, quantity, average_cost)
             VALUES ($1, $2, $3, $4) RETURNING id",
            account_id,
            input.asset_id,
            input.quantity,
            input.average_cost,
        )
        .fetch_one(db)
        .await,
    )
}

pub async fn update(db: impl PgExecutor<'_>, id: i64, input: &HoldingInput) -> sqlx::Result<Saved> {
    saved(
        sqlx::query_scalar!(
            "UPDATE holdings
             SET asset_id = $2, quantity = $3, average_cost = $4, updated_at = now()
             WHERE id = $1 RETURNING id",
            id,
            input.asset_id,
            input.quantity,
            input.average_cost,
        )
        .fetch_one(db)
        .await,
    )
}

pub async fn delete(db: &PgPool, id: i64) -> sqlx::Result<()> {
    sqlx::query!("DELETE FROM holdings WHERE id = $1", id)
        .execute(db)
        .await?;
    Ok(())
}
