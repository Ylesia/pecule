//! Subscriptions, and the recurring entries they rest on. Each change locks both rows: when two
//! people act on the same subscription, the second waits for the first.

use std::collections::HashMap;

use jiff::civil::Date;
use jiff_sqlx::{Date as SqlDate, ToSqlx};
use rust_decimal::Decimal;
use sqlx::{PgConnection, PgPool};

use super::entries::sync_month;
use crate::domain::{
    icons::{Icon, IconChoice, Pictogram},
    subscriptions::{Frequency, Schedule, is_due, new_amount_paid},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecurringEntry {
    pub id: i64,
    pub category_id: i64,
    pub category_name: String,
    pub group_id: i64,
    pub amount: Decimal,
    pub member_id: i64,
    pub member_name: Option<String>,
    pub note: String,
    pub frequency: Frequency,
    pub start_month: Date,
    pub end_month: Option<Date>,
    pub is_active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subscription {
    pub id: i64,
    pub recurring: RecurringEntry,
    pub name: String,
    pub day_of_month: i16,
    pub decision_deadline: Option<Date>,
    pub reminder_days: i16,
    /// Date of the last deadline or payment a mail was sent about.
    pub last_reminder: Option<Date>,
    pub note: String,
    pub icon: Icon,
}

impl Subscription {
    pub fn schedule(&self) -> Schedule {
        let recurring = &self.recurring;
        Schedule {
            amount: recurring.amount,
            step_months: recurring.frequency.step_months(),
            start_month: recurring.start_month,
            // The database keeps it between 1 and 31.
            day_of_month: i8::try_from(self.day_of_month).unwrap_or(i8::MAX),
            end_month: recurring.end_month,
            is_active: recurring.is_active,
        }
    }
}

/// Every subscription, or those of a member, or the one numbered `id`.
async fn select(
    db: impl sqlx::PgExecutor<'_>,
    id: Option<i64>,
    member_id: Option<i64>,
) -> sqlx::Result<Vec<Subscription>> {
    let rows = sqlx::query!(
        r#"SELECT s.id, s.name, s.day_of_month, s.decision_deadline AS "decision_deadline: SqlDate",
                  s.reminder_days, s.last_reminder_on AS "last_reminder: SqlDate", s.note, r.id AS recurring_entry_id, r.category_id,
                  c.name AS category_name, c.group_id, r.amount, r.member_id,
                  m.name AS "member_name?", r.note AS recurring_note,
                  r.frequency AS "frequency: Frequency", r.start_month AS "start_month: SqlDate",
                  r.end_month AS "end_month: SqlDate", r.is_active,
                  s.icon_choice AS "icon_choice: IconChoice",
                  s.pictogram AS "pictogram: Pictogram", s.logo_hash
           FROM subscriptions s
           JOIN recurring_entries r ON r.id = s.recurring_entry_id
           JOIN categories c ON c.id = r.category_id
           JOIN members m ON m.id = r.member_id
           WHERE ($1::bigint IS NULL OR s.id = $1) AND ($2::bigint IS NULL OR r.member_id = $2)
           ORDER BY s.name, s.id"#,
        id,
        member_id,
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| Subscription {
            id: row.id,
            name: row.name,
            day_of_month: row.day_of_month,
            decision_deadline: row.decision_deadline.map(SqlDate::to_jiff),
            reminder_days: row.reminder_days,
            last_reminder: row.last_reminder.map(SqlDate::to_jiff),
            note: row.note,
            icon: Icon {
                choice: row.icon_choice,
                pictogram: row.pictogram,
                logo: row.logo_hash,
                of_kind: None,
            },
            recurring: RecurringEntry {
                id: row.recurring_entry_id,
                category_id: row.category_id,
                category_name: row.category_name,
                group_id: row.group_id,
                amount: row.amount,
                member_id: row.member_id,
                member_name: row.member_name,
                note: row.recurring_note,
                frequency: row.frequency,
                start_month: row.start_month.to_jiff(),
                end_month: row.end_month.map(SqlDate::to_jiff),
                is_active: row.is_active,
            },
        })
        .collect())
}

pub async fn of_member(db: &PgPool, member_id: Option<i64>) -> sqlx::Result<Vec<Subscription>> {
    select(db, None, member_id).await
}

pub async fn all(db: &mut PgConnection) -> sqlx::Result<Vec<Subscription>> {
    select(db, None, None).await
}

pub async fn find(db: impl sqlx::PgExecutor<'_>, id: i64) -> sqlx::Result<Option<Subscription>> {
    Ok(select(db, Some(id), None).await?.pop())
}

/// Those whose member asked for a mail.
pub async fn with_reminder(db: &PgPool) -> sqlx::Result<Vec<Subscription>> {
    let mut found = select(db, None, None).await?;
    found.retain(|subscription| subscription.reminder_days > 0);
    Ok(found)
}

/// None when it is gone, or when its mail is being sent.
pub async fn lock_reminder(db: &mut PgConnection, id: i64) -> sqlx::Result<Option<Subscription>> {
    let is_free = sqlx::query!(
        "SELECT id FROM subscriptions WHERE id = $1 FOR UPDATE SKIP LOCKED",
        id
    )
    .fetch_optional(&mut *db)
    .await?
    .is_some();
    if is_free {
        find(db, id).await
    } else {
        Ok(None)
    }
}

pub async fn mark_reminded(db: &mut PgConnection, id: i64, due: Date) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE subscriptions SET last_reminder_on = $2 WHERE id = $1",
        id,
        due.to_sqlx() as _,
    )
    .execute(db)
    .await?;
    Ok(())
}

async fn lock(db: &mut PgConnection, id: i64) -> sqlx::Result<Option<Subscription>> {
    sqlx::query!(
        "SELECT s.id FROM subscriptions s JOIN recurring_entries r ON r.id = s.recurring_entry_id \
         WHERE s.id = $1 FOR UPDATE",
        id
    )
    .fetch_optional(&mut *db)
    .await?;
    find(db, id).await
}

/// Amount of the latest confirmed entry of each subscription, by recurring entry.
pub async fn last_paid(db: &PgPool) -> sqlx::Result<HashMap<i64, Decimal>> {
    let rows = sqlx::query!(
        r#"SELECT DISTINCT ON (e.recurring_entry_id) e.recurring_entry_id AS "id!", e.amount
           FROM budget_entries e JOIN subscriptions s ON s.recurring_entry_id = e.recurring_entry_id
           WHERE e.status = 'actual' ORDER BY e.recurring_entry_id, e.month DESC"#
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|row| (row.id, row.amount)).collect())
}

/// Months and amounts really paid for a recurring entry, the latest first.
pub async fn payments(
    db: impl sqlx::PgExecutor<'_>,
    recurring_entry_id: i64,
) -> sqlx::Result<Vec<(Date, Decimal)>> {
    let rows = sqlx::query!(
        r#"SELECT month AS "month: SqlDate", amount FROM budget_entries
           WHERE recurring_entry_id = $1 AND status = 'actual' ORDER BY month DESC"#,
        recurring_entry_id
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| (row.month.to_jiff(), row.amount))
        .collect())
}

/// Active expenses of the recurring entries that are not followed yet, loans left out. The loans
/// are in the group that also holds a category of kind "financing", whatever its name.
pub async fn trackable(
    db: impl sqlx::PgExecutor<'_>,
    id: Option<i64>,
    member_id: Option<i64>,
    today: Date,
) -> sqlx::Result<Vec<RecurringEntry>> {
    let rows = sqlx::query!(
        r#"SELECT r.id, r.category_id, c.name AS category_name, c.group_id, r.amount, r.member_id,
                  m.name AS "member_name?", r.note, r.frequency AS "frequency: Frequency",
                  r.start_month AS "start_month: SqlDate", r.end_month AS "end_month: SqlDate",
                  r.is_active
           FROM recurring_entries r
           JOIN categories c ON c.id = r.category_id
           JOIN category_groups g ON g.id = c.group_id
           JOIN members m ON m.id = r.member_id
           WHERE r.is_active AND r.amount > 0 AND c.kind = 'expense' AND c.direction = 'debit'
             AND (r.end_month IS NULL OR r.end_month >= $1)
             AND ($2::bigint IS NULL OR r.id = $2) AND ($3::bigint IS NULL OR r.member_id = $3)
             AND NOT EXISTS (SELECT 1 FROM subscriptions s WHERE s.recurring_entry_id = r.id)
             AND NOT EXISTS (SELECT 1 FROM categories f
                             WHERE f.group_id = c.group_id AND f.kind = 'financing')
           ORDER BY g.sort_order, c.sort_order, m.sort_order, r.id"#,
        today.first_of_month().to_sqlx() as _,
        id,
        member_id,
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| RecurringEntry {
            id: row.id,
            category_id: row.category_id,
            category_name: row.category_name,
            group_id: row.group_id,
            amount: row.amount,
            member_id: row.member_id,
            member_name: row.member_name,
            note: row.note,
            frequency: row.frequency,
            start_month: row.start_month.to_jiff(),
            end_month: row.end_month.map(SqlDate::to_jiff),
            is_active: row.is_active,
        })
        .collect())
}

/// What belongs to the subscription itself, not to its recurring entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Details {
    pub name: String,
    pub day_of_month: i16,
    pub decision_deadline: Option<Date>,
    pub reminder_days: i16,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubscriptionInput {
    pub details: Details,
    pub amount: Decimal,
    pub frequency: Frequency,
    pub category_id: i64,
    pub member_id: i64,
    pub start_month: Date,
}

/// An entry already typed this month, which may be this subscription.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimilarEntry {
    pub id: i64,
    pub category_name: String,
    pub amount: Decimal,
    pub note: String,
    pub member_name: Option<String>,
}

/// Answer to "already typed this month?", as the page sent it.
#[derive(Debug, Clone, Default)]
pub struct Answer {
    /// Number of the entry, or "none".
    pub same_entry: String,
    /// Numbers of the entries that the page showed.
    pub proposed: String,
}

pub enum Saved {
    Done(Box<Subscription>),
    /// Nothing is written: these entries must be shown first.
    Question(Vec<SimilarEntry>),
    Gone,
}

pub fn numbers(entries: &[SimilarEntry]) -> String {
    let numbers: Vec<_> = entries.iter().map(|entry| entry.id.to_string()).collect();
    numbers.join(",")
}

/// Actual entries of this month, typed by hand, in the category of the subscription. Empty when
/// no expected entry is going to be added this month: nothing can then be counted twice.
async fn similar_entries(
    db: &mut PgConnection,
    recurring_entry_id: Option<i64>,
    schedule: &Schedule,
    category_id: i64,
    today: Date,
) -> sqlx::Result<Vec<SimilarEntry>> {
    let month = today.first_of_month();
    let is_due = is_due(
        schedule.step_months,
        schedule.start_month,
        schedule.end_month,
        month,
    );
    if !schedule.is_active || !is_due {
        return Ok(Vec::new());
    }
    sqlx::query_as!(
        SimilarEntry,
        r#"SELECT e.id, c.name AS category_name, e.amount, e.note, m.name AS "member_name?"
           FROM budget_entries e
           JOIN categories c ON c.id = e.category_id
           JOIN members m ON m.id = e.member_id
           WHERE e.month = $1 AND e.status = 'actual' AND e.recurring_entry_id IS NULL
             AND e.category_id = $2
             AND NOT EXISTS (SELECT 1 FROM budget_entries x
                             WHERE x.recurring_entry_id = $3 AND x.month = $1)
           ORDER BY e.id FOR UPDATE OF e"#,
        month.to_sqlx() as _,
        category_id,
        recurring_entry_id,
    )
    .fetch_all(db)
    .await
}

/// Creates or changes a subscription and its recurring entry, in the transaction of the
/// caller, who keeps it only when it is done.
pub async fn save(
    db: &mut PgConnection,
    id: Option<i64>,
    input: &SubscriptionInput,
    answer: &Answer,
    today: Date,
) -> sqlx::Result<Saved> {
    let known = match id {
        None => None,
        Some(id) => match lock(&mut *db, id).await? {
            Some(known) => Some(known),
            None => return Ok(Saved::Gone),
        },
    };
    let recurring = known.as_ref().map(|known| &known.recurring);
    let schedule = Schedule {
        amount: input.amount,
        step_months: input.frequency.step_months(),
        start_month: input.start_month,
        day_of_month: 1,
        end_month: recurring.and_then(|recurring| recurring.end_month),
        is_active: recurring.is_none_or(|recurring| recurring.is_active),
    };
    let recurring_id = recurring.map(|recurring| recurring.id);
    let similar =
        similar_entries(&mut *db, recurring_id, &schedule, input.category_id, today).await?;
    let same = similar
        .iter()
        .find(|entry| entry.id.to_string() == answer.same_entry)
        .map(|entry| entry.id);
    let is_answered = same.is_some() || answer.same_entry == "none";
    if !similar.is_empty() && (!is_answered || answer.proposed != numbers(&similar)) {
        return Ok(Saved::Question(similar));
    }

    let details = &input.details;
    // The note of the recurring entry repeats the name: it follows a change of name.
    let note = match &known {
        Some(known) if known.recurring.note != known.name => &known.recurring.note,
        _ => &details.name,
    };
    let recurring_id = match recurring_id {
        Some(recurring_id) => {
            sqlx::query!(
                "UPDATE recurring_entries SET category_id = $2, amount = $3, member_id = $4, \
                 note = $5, frequency = $6, start_month = $7 WHERE id = $1",
                recurring_id,
                input.category_id,
                input.amount,
                input.member_id,
                note,
                input.frequency.code(),
                input.start_month.to_sqlx() as _,
            )
            .execute(&mut *db)
            .await?;
            recurring_id
        }
        None => {
            sqlx::query_scalar!(
                "INSERT INTO recurring_entries \
                     (category_id, amount, member_id, note, frequency, start_month) \
                 VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
                input.category_id,
                input.amount,
                input.member_id,
                note,
                input.frequency.code(),
                input.start_month.to_sqlx() as _,
            )
            .fetch_one(&mut *db)
            .await?
        }
    };
    let id = match id {
        Some(id) => {
            sqlx::query!(
                "UPDATE subscriptions SET name = $2, day_of_month = $3, decision_deadline = $4, \
                 reminder_days = $5, note = $6 WHERE id = $1",
                id,
                details.name,
                details.day_of_month,
                details.decision_deadline.map(|date| date.to_sqlx()) as _,
                details.reminder_days,
                details.note,
            )
            .execute(&mut *db)
            .await?;
            id
        }
        None => insert(&mut *db, recurring_id, details).await?,
    };
    if let Some(same) = same {
        // Its amount does not change: it takes the place of the expected entry of the month.
        sqlx::query!(
            "UPDATE budget_entries SET recurring_entry_id = $2, updated_at = now() WHERE id = $1",
            same,
            recurring_id,
        )
        .execute(&mut *db)
        .await?;
    }
    sync_month(&mut *db, today.first_of_month()).await?;
    let saved = find(db, id).await?;
    Ok(saved.map_or(Saved::Gone, |saved| Saved::Done(Box::new(saved))))
}

async fn insert(
    db: &mut PgConnection,
    recurring_entry_id: i64,
    details: &Details,
) -> sqlx::Result<i64> {
    sqlx::query_scalar!(
        "INSERT INTO subscriptions \
             (recurring_entry_id, name, day_of_month, decision_deadline, reminder_days, note) \
         VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
        recurring_entry_id,
        details.name,
        details.day_of_month,
        details.decision_deadline.map(|date| date.to_sqlx()) as _,
        details.reminder_days,
        details.note,
    )
    .fetch_one(db)
    .await
}

/// Follows a recurring entry, which does not change. False when it is already followed.
pub async fn track(
    db: &PgPool,
    recurring_entry_id: i64,
    details: &Details,
    today: Date,
) -> sqlx::Result<bool> {
    let mut tx = db.begin().await?;
    sqlx::query!(
        "SELECT id FROM recurring_entries WHERE id = $1 FOR UPDATE",
        recurring_entry_id
    )
    .fetch_optional(&mut *tx)
    .await?;
    let is_free = !trackable(&mut *tx, Some(recurring_entry_id), None, today)
        .await?
        .is_empty();
    if !is_free {
        return Ok(false);
    }
    insert(&mut tx, recurring_entry_id, details).await?;
    tx.commit().await?;
    Ok(true)
}

/// The latest amount paid becomes the expected one. It is read here, never received from the
/// page. The boolean tells whether something changed.
pub async fn adopt_amount_paid(
    db: &PgPool,
    id: i64,
    today: Date,
) -> sqlx::Result<Option<(Subscription, bool)>> {
    let mut tx = db.begin().await?;
    let Some(mut subscription) = lock(&mut tx, id).await? else {
        return Ok(None);
    };
    let recurring = &mut subscription.recurring;
    let last = payments(&mut *tx, recurring.id).await?.first().copied();
    let Some(amount) = new_amount_paid(recurring.amount, last.map(|(_, amount)| amount)) else {
        return Ok(Some((subscription, false)));
    };
    sqlx::query!(
        "UPDATE recurring_entries SET amount = $2 WHERE id = $1",
        recurring.id,
        amount
    )
    .execute(&mut *tx)
    .await?;
    recurring.amount = amount;
    sync_month(&mut tx, today.first_of_month()).await?;
    tx.commit().await?;
    Ok(Some((subscription, true)))
}

/// Sets the last month paid. The expected entries after it go away, the confirmed ones stay.
/// Before the first payment, the recurring entry is switched off, without a last month.
pub async fn cancel(
    db: &PgPool,
    id: i64,
    last_month: Date,
    today: Date,
) -> sqlx::Result<Option<Subscription>> {
    let mut tx = db.begin().await?;
    let Some(subscription) = lock(&mut tx, id).await? else {
        return Ok(None);
    };
    let recurring = &subscription.recurring;
    if last_month < recurring.start_month {
        sqlx::query!(
            "UPDATE recurring_entries SET is_active = FALSE WHERE id = $1",
            recurring.id
        )
        .execute(&mut *tx)
        .await?;
    } else {
        sqlx::query!(
            "UPDATE recurring_entries SET end_month = $2 WHERE id = $1",
            recurring.id,
            last_month.to_sqlx() as _,
        )
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query!(
        "DELETE FROM budget_entries \
         WHERE recurring_entry_id = $1 AND status = 'expected' AND month > $2",
        recurring.id,
        last_month.to_sqlx() as _,
    )
    .execute(&mut *tx)
    .await?;
    sync_month(&mut tx, today.first_of_month()).await?;
    tx.commit().await?;
    Ok(Some(subscription))
}

/// Undoes a cancellation or a pause: active again, without a last month.
pub async fn resume(db: &PgPool, id: i64, today: Date) -> sqlx::Result<Option<Subscription>> {
    let mut tx = db.begin().await?;
    let Some(subscription) = lock(&mut tx, id).await? else {
        return Ok(None);
    };
    sqlx::query!(
        "UPDATE recurring_entries SET is_active = TRUE, end_month = NULL WHERE id = $1",
        subscription.recurring.id
    )
    .execute(&mut *tx)
    .await?;
    sync_month(&mut tx, today.first_of_month()).await?;
    tx.commit().await?;
    Ok(Some(subscription))
}

/// Stops following. The recurring entry and its entries stay as they are.
pub async fn stop_tracking(db: &PgPool, id: i64) -> sqlx::Result<Option<String>> {
    sqlx::query_scalar!("DELETE FROM subscriptions WHERE id = $1 RETURNING name", id)
        .fetch_optional(db)
        .await
}

/// Deletes the recurring entry too, and its expected entries from this month on. The confirmed
/// entries stay, and so do the expected ones of the past months, without their link.
pub async fn delete_all(db: &PgPool, id: i64, today: Date) -> sqlx::Result<Option<String>> {
    let mut tx = db.begin().await?;
    let Some(subscription) = lock(&mut tx, id).await? else {
        return Ok(None);
    };
    sqlx::query!(
        "DELETE FROM budget_entries \
         WHERE recurring_entry_id = $1 AND status = 'expected' AND month >= $2",
        subscription.recurring.id,
        today.first_of_month().to_sqlx() as _,
    )
    .execute(&mut *tx)
    .await?;
    // The subscription goes with it.
    sqlx::query!(
        "DELETE FROM recurring_entries WHERE id = $1",
        subscription.recurring.id
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Some(subscription.name))
}
