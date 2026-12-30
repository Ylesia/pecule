//! Money put in an account or taken back.

use jiff::civil::Date;
use jiff_sqlx::{Date as SqlDate, ToSqlx};
use rust_decimal::Decimal;
use sqlx::{PgConnection, PgPool};

use crate::domain::wealth::kinds::ContributionKind;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Contribution {
    pub id: i64,
    pub account_id: i64,
    pub date: Date,
    /// In the currency of the account. Negative for a withdrawal.
    pub amount: Decimal,
    pub kind: ContributionKind,
    pub label: String,
}

/// Contributions of these accounts, or the one numbered `id`, oldest first.
async fn select(
    db: &PgPool,
    account_ids: &[i64],
    id: Option<i64>,
) -> sqlx::Result<Vec<Contribution>> {
    let rows = sqlx::query!(
        r#"SELECT id, account_id, date AS "date: SqlDate", amount,
                  kind AS "kind: ContributionKind", label
           FROM contributions WHERE account_id = ANY($1) OR id = $2 ORDER BY date, id"#,
        account_ids,
        id,
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| Contribution {
            id: row.id,
            account_id: row.account_id,
            date: row.date.to_jiff(),
            amount: row.amount,
            kind: row.kind,
            label: row.label,
        })
        .collect())
}

pub async fn of_accounts(db: &PgPool, account_ids: &[i64]) -> sqlx::Result<Vec<Contribution>> {
    select(db, account_ids, None).await
}

pub async fn find(db: &PgPool, id: i64) -> sqlx::Result<Option<Contribution>> {
    Ok(select(db, &[], Some(id)).await?.pop())
}

/// Why a contribution does not fit with the opening amount of its account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conflict {
    SecondOpeningAmount,
    /// Something was put in before this opening amount, on that date.
    EarlierContribution(Date),
    /// The opening amount, on that date, comes after this contribution.
    BeforeOpeningAmount(Date),
}

/// Checks a contribution against the others of its account, which stays locked until the end of
/// the transaction. `id` is the one being changed.
pub async fn conflict(
    db: &mut PgConnection,
    account_id: i64,
    id: Option<i64>,
    kind: ContributionKind,
    date: Date,
) -> sqlx::Result<Option<Conflict>> {
    sqlx::query!(
        "SELECT id FROM accounts WHERE id = $1 FOR UPDATE",
        account_id
    )
    .fetch_optional(&mut *db)
    .await?;
    let others = sqlx::query!(
        r#"SELECT MIN(date) FILTER (WHERE kind = 'opening_amount') AS "opening: SqlDate",
                  MIN(date) AS "first: SqlDate"
           FROM contributions WHERE account_id = $1 AND id IS DISTINCT FROM $2"#,
        account_id,
        id,
    )
    .fetch_one(db)
    .await?;
    let opening = others.opening.map(SqlDate::to_jiff);
    let first = others.first.map(SqlDate::to_jiff);
    Ok(if kind == ContributionKind::OpeningAmount {
        match (opening, first) {
            (Some(_), _) => Some(Conflict::SecondOpeningAmount),
            (None, Some(first)) if first < date => Some(Conflict::EarlierContribution(first)),
            _ => None,
        }
    } else {
        opening
            .filter(|opening| date < *opening)
            .map(Conflict::BeforeOpeningAmount)
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContributionInput {
    pub kind: ContributionKind,
    /// Negative for a withdrawal.
    pub amount: Decimal,
    pub date: Date,
    pub label: String,
}

pub async fn add(
    db: &mut PgConnection,
    account_id: i64,
    input: &ContributionInput,
    user_id: i64,
) -> sqlx::Result<()> {
    sqlx::query!(
        "INSERT INTO contributions (account_id, kind, amount, date, label, created_by)
         VALUES ($1, $2, $3, $4, $5, $6)",
        account_id,
        input.kind as ContributionKind,
        input.amount,
        input.date.to_sqlx() as SqlDate,
        input.label,
        user_id,
    )
    .execute(db)
    .await?;
    Ok(())
}

pub async fn update(db: &mut PgConnection, id: i64, input: &ContributionInput) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE contributions SET kind = $2, amount = $3, date = $4, label = $5 WHERE id = $1",
        id,
        input.kind as ContributionKind,
        input.amount,
        input.date.to_sqlx() as SqlDate,
        input.label,
    )
    .execute(db)
    .await?;
    Ok(())
}

pub async fn delete(db: &PgPool, id: i64) -> sqlx::Result<()> {
    sqlx::query!("DELETE FROM contributions WHERE id = $1", id)
        .execute(db)
        .await?;
    Ok(())
}
