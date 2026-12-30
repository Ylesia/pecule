//! Groups, categories and recurring entries, with all their fields.

use jiff::civil::Date;
use jiff_sqlx::{Date as SqlDate, ToSqlx};
use rust_decimal::Decimal;
use sqlx::PgConnection;

use crate::domain::{
    budget::{Kind, Section},
    subscriptions::Frequency,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub id: i64,
    pub name: String,
    pub color: String,
    pub section: Section,
    pub sort_order: i32,
}

/// Every group, or the one numbered `id`.
pub async fn groups(db: &mut PgConnection, id: Option<i64>) -> sqlx::Result<Vec<Group>> {
    sqlx::query_as!(
        Group,
        r#"SELECT id, name, color, section AS "section: Section", sort_order FROM category_groups
           WHERE $1::bigint IS NULL OR id = $1 ORDER BY sort_order, name"#,
        id
    )
    .fetch_all(db)
    .await
}

/// `id` is None for a new group. Its number comes back.
pub async fn save_group(
    db: &mut PgConnection,
    id: Option<i64>,
    group: &Group,
) -> sqlx::Result<i64> {
    let Some(id) = id else {
        return sqlx::query_scalar!(
            "INSERT INTO category_groups (name, color, section, sort_order)
             VALUES ($1, $2, $3, $4) RETURNING id",
            group.name,
            group.color,
            group.section as Section,
            group.sort_order,
        )
        .fetch_one(db)
        .await;
    };
    sqlx::query!(
        "UPDATE category_groups SET name = $2, color = $3, section = $4, sort_order = $5
         WHERE id = $1",
        id,
        group.name,
        group.color,
        group.section as Section,
        group.sort_order,
    )
    .execute(db)
    .await?;
    Ok(id)
}

pub async fn delete_group(db: &mut PgConnection, id: i64) -> sqlx::Result<()> {
    sqlx::query!("DELETE FROM category_groups WHERE id = $1", id)
        .execute(db)
        .await?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Category {
    pub id: i64,
    pub name: String,
    pub is_credit: bool,
    pub kind: Kind,
    pub is_fixed_cost: bool,
    pub is_off_account: bool,
    pub group_id: i64,
    pub group_name: String,
    pub sort_order: i32,
    pub is_active: bool,
}

pub async fn categories(db: &mut PgConnection, id: Option<i64>) -> sqlx::Result<Vec<Category>> {
    sqlx::query_as!(
        Category,
        r#"SELECT c.id, c.name, c.direction = 'credit' AS "is_credit!", c.kind AS "kind: Kind",
                  c.is_fixed_cost, c.is_off_account, c.group_id, g.name AS group_name,
                  c.sort_order, c.is_active
           FROM categories c JOIN category_groups g ON g.id = c.group_id
           WHERE $1::bigint IS NULL OR c.id = $1
           ORDER BY g.sort_order, g.name, c.sort_order, c.name"#,
        id
    )
    .fetch_all(db)
    .await
}

/// `id` is None for a new category. Its number comes back.
pub async fn save_category(
    db: &mut PgConnection,
    id: Option<i64>,
    category: &Category,
) -> sqlx::Result<i64> {
    let direction = if category.is_credit {
        "credit"
    } else {
        "debit"
    };
    let Some(id) = id else {
        return sqlx::query_scalar!(
            "INSERT INTO categories (name, direction, kind, is_fixed_cost, is_off_account,
                 group_id, sort_order, is_active)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING id",
            category.name,
            direction,
            category.kind as Kind,
            category.is_fixed_cost,
            category.is_off_account,
            category.group_id,
            category.sort_order,
            category.is_active,
        )
        .fetch_one(db)
        .await;
    };
    sqlx::query!(
        "UPDATE categories SET name = $2, direction = $3, kind = $4, is_fixed_cost = $5,
             is_off_account = $6, group_id = $7, sort_order = $8, is_active = $9
         WHERE id = $1",
        id,
        category.name,
        direction,
        category.kind as Kind,
        category.is_fixed_cost,
        category.is_off_account,
        category.group_id,
        category.sort_order,
        category.is_active,
    )
    .execute(db)
    .await?;
    Ok(id)
}

pub async fn delete_category(db: &mut PgConnection, id: i64) -> sqlx::Result<()> {
    sqlx::query!("DELETE FROM categories WHERE id = $1", id)
        .execute(db)
        .await?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recurring {
    pub id: i64,
    pub category_id: i64,
    pub category_name: String,
    pub amount: Decimal,
    pub member_id: i64,
    /// None for the shared member.
    pub member_name: Option<String>,
    pub note: String,
    pub frequency: Frequency,
    pub start_month: Date,
    pub end_month: Option<Date>,
    pub is_active: bool,
    /// Followed on the Subscriptions page.
    pub subscription_name: Option<String>,
}

pub async fn recurring(db: &mut PgConnection, id: Option<i64>) -> sqlx::Result<Vec<Recurring>> {
    let rows = sqlx::query!(
        r#"SELECT r.id, r.category_id, c.name AS category_name, r.amount, r.member_id,
                  m.name AS "member_name?", r.note, r.frequency AS "frequency: Frequency",
                  r.start_month AS "start_month: SqlDate", r.end_month AS "end_month: SqlDate",
                  r.is_active, s.name AS "subscription_name?"
           FROM recurring_entries r
           JOIN categories c ON c.id = r.category_id JOIN category_groups g ON g.id = c.group_id
           JOIN members m ON m.id = r.member_id
           LEFT JOIN subscriptions s ON s.recurring_entry_id = r.id
           WHERE $1::bigint IS NULL OR r.id = $1
           ORDER BY g.sort_order, c.sort_order, m.sort_order, r.id"#,
        id
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| Recurring {
            id: row.id,
            category_id: row.category_id,
            category_name: row.category_name,
            amount: row.amount,
            member_id: row.member_id,
            member_name: row.member_name,
            note: row.note,
            frequency: row.frequency,
            start_month: row.start_month.to_jiff(),
            end_month: row.end_month.map(SqlDate::to_jiff),
            is_active: row.is_active,
            subscription_name: row.subscription_name,
        })
        .collect())
}

/// `id` is None for a new one. Its number comes back.
pub async fn save_recurring(
    db: &mut PgConnection,
    id: Option<i64>,
    entry: &Recurring,
) -> sqlx::Result<i64> {
    let start = entry.start_month.to_sqlx() as SqlDate;
    let end = entry.end_month.map(ToSqlx::to_sqlx) as Option<SqlDate>;
    let Some(id) = id else {
        return sqlx::query_scalar!(
            "INSERT INTO recurring_entries (category_id, amount, member_id, note, frequency,
                 start_month, end_month, is_active)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING id",
            entry.category_id,
            entry.amount,
            entry.member_id,
            entry.note,
            entry.frequency.code(),
            start as SqlDate,
            end as Option<SqlDate>,
            entry.is_active,
        )
        .fetch_one(db)
        .await;
    };
    sqlx::query!(
        "UPDATE recurring_entries SET category_id = $2, amount = $3, member_id = $4, note = $5,
             frequency = $6, start_month = $7, end_month = $8, is_active = $9
         WHERE id = $1",
        id,
        entry.category_id,
        entry.amount,
        entry.member_id,
        entry.note,
        entry.frequency.code(),
        start as SqlDate,
        end as Option<SqlDate>,
        entry.is_active,
    )
    .execute(db)
    .await?;
    Ok(id)
}

/// Its entries stay, without their link. Its subscription goes with it.
pub async fn delete_recurring(db: &mut PgConnection, id: i64) -> sqlx::Result<()> {
    sqlx::query!("DELETE FROM recurring_entries WHERE id = $1", id)
        .execute(db)
        .await?;
    Ok(())
}
