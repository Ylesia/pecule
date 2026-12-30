//! Accounts, and the balances typed by hand.

use jiff::civil::Date;
use jiff_sqlx::{Date as SqlDate, ToSqlx};
use rust_decimal::Decimal;
use sqlx::{PgExecutor, PgPool};

use crate::domain::{
    icons::{Icon, IconChoice, Pictogram},
    wealth::kinds::{AccountKind, TrackingMode},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub id: i64,
    pub name: String,
    pub kind: AccountKind,
    pub institution: String,
    pub owner_id: i64,
    /// None for the shared member.
    pub owner_name: Option<String>,
    pub currency: String,
    pub tracking_mode: TrackingMode,
    pub is_active: bool,
    pub icon: Icon,
}

impl Account {
    pub fn has_holdings(&self) -> bool {
        self.tracking_mode == TrackingMode::Holdings
    }
}

/// The one numbered `id`, or every active one.
async fn select(db: impl PgExecutor<'_>, id: Option<i64>) -> sqlx::Result<Vec<Account>> {
    let rows = sqlx::query!(
        r#"SELECT a.id, a.name, a.kind AS "kind: AccountKind", a.institution, a.owner_id,
                  m.name AS "owner_name?", a.currency,
                  a.tracking_mode AS "tracking_mode: TrackingMode", a.is_active,
                  a.icon_choice AS "icon_choice: IconChoice",
                  a.pictogram AS "pictogram: Pictogram", a.logo_hash,
                  d.pictogram AS "of_kind?: Pictogram"
           FROM accounts a
           JOIN members m ON m.id = a.owner_id
           LEFT JOIN default_icons d ON d.kind = 'account.' || a.kind
           WHERE a.id = $1 OR ($1::bigint IS NULL AND a.is_active)
           ORDER BY m.sort_order, a.sort_order, a.name, a.id"#,
        id
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| Account {
            id: row.id,
            name: row.name,
            kind: row.kind,
            institution: row.institution,
            owner_id: row.owner_id,
            owner_name: row.owner_name,
            currency: row.currency,
            tracking_mode: row.tracking_mode,
            is_active: row.is_active,
            icon: Icon {
                choice: row.icon_choice,
                pictogram: row.pictogram,
                logo: row.logo_hash,
                of_kind: row.of_kind,
            },
        })
        .collect())
}

pub async fn active(db: impl PgExecutor<'_>) -> sqlx::Result<Vec<Account>> {
    select(db, None).await
}

pub async fn find(db: impl PgExecutor<'_>, id: i64) -> sqlx::Result<Option<Account>> {
    Ok(select(db, Some(id)).await?.pop())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManualBalance {
    pub id: i64,
    pub account_id: i64,
    pub date: Date,
    pub value: Decimal,
    pub note: String,
}

/// Balances of these accounts, or the one numbered `id`, latest first.
async fn select_balances(
    db: impl PgExecutor<'_>,
    account_ids: &[i64],
    id: Option<i64>,
) -> sqlx::Result<Vec<ManualBalance>> {
    let rows = sqlx::query!(
        r#"SELECT id, account_id, date AS "date: SqlDate", value, note
           FROM manual_balances WHERE account_id = ANY($1) OR id = $2 ORDER BY date DESC, id"#,
        account_ids,
        id,
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| ManualBalance {
            id: row.id,
            account_id: row.account_id,
            date: row.date.to_jiff(),
            value: row.value,
            note: row.note,
        })
        .collect())
}

pub async fn balances(db: &PgPool, account_ids: &[i64]) -> sqlx::Result<Vec<ManualBalance>> {
    select_balances(db, account_ids, None).await
}

/// Balances of one account, latest first.
pub async fn balances_in(
    db: impl PgExecutor<'_>,
    account_id: i64,
) -> sqlx::Result<Vec<ManualBalance>> {
    select_balances(db, &[account_id], None).await
}

pub async fn find_balance(db: impl PgExecutor<'_>, id: i64) -> sqlx::Result<Option<ManualBalance>> {
    Ok(select_balances(db, &[], Some(id)).await?.pop())
}

/// Replaces the balance of the same day. Returns its number, and false when there was one.
pub async fn save_balance(
    db: impl PgExecutor<'_>,
    account_id: i64,
    date: Date,
    value: Decimal,
    note: &str,
    user_id: i64,
) -> sqlx::Result<(i64, bool)> {
    let row = sqlx::query!(
        r#"INSERT INTO manual_balances (account_id, date, value, note, created_by)
           VALUES ($1, $2, $3, $4, $5)
           ON CONFLICT (account_id, date) DO UPDATE
           SET value = EXCLUDED.value, note = EXCLUDED.note, created_by = EXCLUDED.created_by
           RETURNING id, xmax = 0 AS "is_new!""#,
        account_id,
        date.to_sqlx() as SqlDate,
        value,
        note,
        user_id,
    )
    .fetch_one(db)
    .await?;
    Ok((row.id, row.is_new))
}

pub async fn delete_balance(db: &PgPool, id: i64) -> sqlx::Result<()> {
    sqlx::query!("DELETE FROM manual_balances WHERE id = $1", id)
        .execute(db)
        .await?;
    Ok(())
}
