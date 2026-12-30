//! Entries of a month, and the expected ones that come from the recurring entries.
//!
//! Reading never writes. What a page shows is what the recurring entries say today, whether the
//! expected entries are stored yet or not. They are stored for the current month by a task of
//! the server ([`sync_month`]), so that they stay visible once the month is over, and for any
//! month when someone acts on one of them.

use std::{fmt, str::FromStr};

use jiff::civil::Date;
use jiff_sqlx::{Date as SqlDate, ToSqlx};
use rust_decimal::Decimal;
use sqlx::{PgConnection, PgExecutor, PgPool};

use crate::{
    domain::{
        budget::{Entry, Kind, Status, effect},
        subscriptions::{Frequency, is_due},
    },
    format::{read_month, read_number},
};

/// Address of an entry in the pages: its number, or the recurring entry and the month of an
/// expected entry that is not stored yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryRef {
    Stored(i64),
    Forecast {
        recurring_entry_id: i64,
        month: Date,
    },
}

impl fmt::Display for EntryRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stored(id) => write!(f, "{id}"),
            Self::Forecast {
                recurring_entry_id,
                month,
            } => write!(f, "r{recurring_entry_id}-{}", month.strftime("%Y-%m")),
        }
    }
}

/// Not an address that a page wrote.
#[derive(Debug, PartialEq, Eq)]
pub struct UnknownRef;

impl FromStr for EntryRef {
    type Err = UnknownRef;

    fn from_str(text: &str) -> Result<Self, UnknownRef> {
        let Some(forecast) = text.strip_prefix('r') else {
            return read_number(text).map(Self::Stored).ok_or(UnknownRef);
        };
        let (id, month) = forecast.split_once('-').ok_or(UnknownRef)?;
        Ok(Self::Forecast {
            recurring_entry_id: read_number(id).ok_or(UnknownRef)?,
            month: read_month(month).ok_or(UnknownRef)?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetEntry {
    /// None for an expected entry that is not stored yet.
    pub id: Option<i64>,
    pub recurring_entry_id: Option<i64>,
    pub month: Date,
    pub status: Status,
    pub amount: Decimal,
    pub note: String,
    pub category_id: i64,
    pub category_name: String,
    pub is_credit: bool,
    pub kind: Kind,
    pub is_fixed_cost: bool,
    pub is_off_account: bool,
    pub group_id: i64,
    pub group_name: String,
    pub member_id: i64,
    pub member_name: Option<String>,
    /// 1 for the latest entry of the month.
    pub recency: i64,
}

impl BudgetEntry {
    pub fn reference(&self) -> EntryRef {
        match (self.id, self.recurring_entry_id) {
            (None, Some(recurring_entry_id)) => EntryRef::Forecast {
                recurring_entry_id,
                month: self.month,
            },
            (id, _) => EntryRef::Stored(id.unwrap_or_default()),
        }
    }

    /// Also true when the entry was stored after the page took its address.
    pub fn is(&self, reference: &EntryRef) -> bool {
        match *reference {
            EntryRef::Stored(id) => self.id == Some(id),
            EntryRef::Forecast {
                recurring_entry_id,
                month,
            } => self.recurring_entry_id == Some(recurring_entry_id) && self.month == month,
        }
    }

    pub fn is_expected(&self) -> bool {
        self.status == Status::Expected
    }

    pub fn effect(&self) -> Decimal {
        effect(self.amount, self.is_credit)
    }

    pub fn is_gain(&self) -> bool {
        self.effect() > Decimal::ZERO
    }

    pub fn for_totals(&self) -> Entry {
        Entry {
            amount: self.amount,
            is_credit: self.is_credit,
            kind: self.kind,
            is_fixed_cost: self.is_fixed_cost,
            is_off_account: self.is_off_account,
            status: self.status,
            category_id: Some(self.category_id),
            month: Some(self.month),
        }
    }
}

/// The current month and the next ones follow the recurring entries. A past month is closed:
/// what was expected and not confirmed stays as it was.
fn is_open(month: Date, today: Date) -> bool {
    month >= today.first_of_month()
}

/// Active recurring entries that fall in `month`.
async fn due_in(db: &mut PgConnection, month: Date) -> sqlx::Result<Vec<i64>> {
    let candidates = sqlx::query!(
        r#"SELECT id, frequency AS "frequency: Frequency", start_month AS "start_month: SqlDate",
                  end_month AS "end_month: SqlDate"
           FROM recurring_entries WHERE is_active AND start_month <= $1"#,
        month.to_sqlx() as _,
    )
    .fetch_all(db)
    .await?;
    Ok(candidates
        .into_iter()
        .filter(|entry| {
            is_due(
                entry.frequency.step_months(),
                entry.start_month.to_jiff(),
                entry.end_month.map(SqlDate::to_jiff),
                month,
            )
        })
        .map(|entry| entry.id)
        .collect())
}

/// Entries of a month, skipped ones left out: by group, then category; the expected ones first,
/// in the order of the members, then the last ones added.
pub async fn of_month(
    db: &mut PgConnection,
    month: Date,
    today: Date,
) -> sqlx::Result<Vec<BudgetEntry>> {
    let is_open = is_open(month, today);
    let due = if is_open {
        due_in(&mut *db, month).await?
    } else {
        Vec::new()
    };
    // For an open month, an expected entry takes the values of its recurring entry, or goes
    // away when it is not due any more; the ones that are not stored yet are added.
    sqlx::query_as!(
        BudgetEntry,
        r#"WITH shown AS (
               SELECT e.id, e.recurring_entry_id, e.status, e.created_at,
                      COALESCE(r.amount, e.amount) AS amount, COALESCE(r.note, e.note) AS note,
                      COALESCE(r.category_id, e.category_id) AS category_id,
                      COALESCE(r.member_id, e.member_id) AS member_id
               FROM budget_entries e
               LEFT JOIN recurring_entries r
                      ON r.id = e.recurring_entry_id AND e.status = 'expected' AND $2
               WHERE e.month = $1 AND e.status <> 'skipped'
                 AND (e.status <> 'expected' OR NOT $2 OR e.recurring_entry_id = ANY($3))
               UNION ALL
               SELECT NULL, r.id, 'expected', NULL, r.amount, r.note, r.category_id, r.member_id
               FROM recurring_entries r
               WHERE $2 AND r.id = ANY($3) AND NOT EXISTS (
                   SELECT 1 FROM budget_entries e
                   WHERE e.recurring_entry_id = r.id AND e.month = $1)
           )
           SELECT s.id, s.recurring_entry_id, $1 AS "month!: SqlDate",
                  s.status AS "status!: Status", s.amount AS "amount!", s.note AS "note!",
                  c.id AS "category_id!", c.name AS "category_name!",
                  c.direction = 'credit' AS "is_credit!", c.kind AS "kind!: Kind",
                  c.is_fixed_cost AS "is_fixed_cost!", c.is_off_account AS "is_off_account!",
                  g.id AS "group_id!", g.name AS "group_name!",
                  m.id AS "member_id!", m.name AS "member_name?",
                  row_number() OVER (ORDER BY s.created_at DESC NULLS FIRST, s.id DESC) AS "recency!"
           FROM shown s
           JOIN categories c ON c.id = s.category_id
           JOIN category_groups g ON g.id = c.group_id
           JOIN members m ON m.id = s.member_id
           ORDER BY g.sort_order, g.name, c.sort_order, c.name, s.status = 'actual',
                    CASE WHEN s.status = 'expected' THEN m.sort_order END,
                    CASE WHEN s.status = 'expected' THEN s.recurring_entry_id END,
                    "recency!""#,
        month.to_sqlx() as _,
        is_open,
        &due,
    )
    .fetch_all(db)
    .await
}

/// The entry as its month shows it. None when it was deleted or skipped.
pub async fn find(
    db: &mut PgConnection,
    reference: EntryRef,
    today: Date,
) -> sqlx::Result<Option<BudgetEntry>> {
    let month = match reference {
        EntryRef::Forecast { month, .. } => Some(month),
        EntryRef::Stored(id) => sqlx::query_scalar!(
            r#"SELECT month AS "month: SqlDate" FROM budget_entries WHERE id = $1"#,
            id
        )
        .fetch_optional(&mut *db)
        .await?
        .map(SqlDate::to_jiff),
    };
    let Some(month) = month else { return Ok(None) };
    let entries = of_month(db, month, today).await?;
    Ok(entries.into_iter().find(|entry| entry.is(&reference)))
}

/// The entry, stored if it was not, and kept for this transaction: nobody can delete it
/// meanwhile. None when it was deleted or skipped.
pub async fn lock(
    db: &mut PgConnection,
    reference: EntryRef,
    today: Date,
) -> sqlx::Result<Option<(i64, BudgetEntry)>> {
    let Some(shown) = find(&mut *db, reference, today).await? else {
        return Ok(None);
    };
    if shown.is_expected() && is_open(shown.month, today) {
        sync_month(&mut *db, shown.month).await?;
    }
    let id = match (shown.id, shown.recurring_entry_id) {
        (Some(id), _) => Some(id),
        (None, recurring_entry_id) => {
            sqlx::query_scalar!(
                "SELECT id FROM budget_entries WHERE recurring_entry_id = $1 AND month = $2",
                recurring_entry_id,
                shown.month.to_sqlx() as _,
            )
            .fetch_optional(&mut *db)
            .await?
        }
    };
    let Some(id) = id else { return Ok(None) };
    let is_there = sqlx::query_scalar!(
        "SELECT id FROM budget_entries WHERE id = $1 AND status <> 'skipped' FOR UPDATE",
        id
    )
    .fetch_optional(&mut *db)
    .await?
    .is_some();
    if !is_there {
        return Ok(None);
    }
    // Read again: the other person may have changed it while this waited for the lock.
    let entry = find(db, EntryRef::Stored(id), today).await?;
    Ok(entry.map(|entry| (id, entry)))
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub created: u64,
    pub updated: u64,
    pub deleted: u64,
}

/// Stores the expected entries of a month as its recurring entries say. Doing it twice changes
/// nothing. Confirmed and skipped entries are never touched.
pub async fn sync_month(db: &mut PgConnection, month: Date) -> sqlx::Result<SyncReport> {
    let due = due_in(&mut *db, month).await?;
    let created = sqlx::query!(
        "INSERT INTO budget_entries \
             (month, status, source, recurring_entry_id, category_id, amount, member_id, note) \
         SELECT $1, 'expected', 'recurring', id, category_id, amount, member_id, note \
         FROM recurring_entries WHERE id = ANY($2) ORDER BY id \
         ON CONFLICT (recurring_entry_id, month) DO NOTHING",
        month.to_sqlx() as _,
        &due,
    )
    .execute(&mut *db)
    .await?
    .rows_affected();
    let updated = sqlx::query!(
        "UPDATE budget_entries e SET category_id = r.category_id, amount = r.amount, \
             member_id = r.member_id, note = r.note, updated_at = now() \
         FROM recurring_entries r \
         WHERE r.id = e.recurring_entry_id AND e.month = $1 AND e.status = 'expected' \
           AND r.id = ANY($2) \
           AND (e.category_id, e.amount, e.member_id, e.note) \
               IS DISTINCT FROM (r.category_id, r.amount, r.member_id, r.note)",
        month.to_sqlx() as _,
        &due,
    )
    .execute(&mut *db)
    .await?
    .rows_affected();
    let deleted = sqlx::query!(
        "DELETE FROM budget_entries WHERE month = $1 AND status = 'expected' \
         AND (recurring_entry_id IS NULL OR NOT recurring_entry_id = ANY($2))",
        month.to_sqlx() as _,
        &due,
    )
    .execute(&mut *db)
    .await?
    .rows_affected();
    Ok(SyncReport {
        created,
        updated,
        deleted,
    })
}

/// What a person types for an entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryInput {
    pub amount: Decimal,
    pub category_id: i64,
    pub member_id: i64,
    pub month: Date,
    pub note: String,
}

/// Returns its number.
pub async fn add(db: impl PgExecutor<'_>, input: &EntryInput, user_id: i64) -> sqlx::Result<i64> {
    sqlx::query_scalar!(
        "INSERT INTO budget_entries \
             (month, status, source, category_id, amount, member_id, note, created_by) \
         VALUES ($1, 'actual', 'manual', $2, $3, $4, $5, $6) RETURNING id",
        input.month.to_sqlx() as _,
        input.category_id,
        input.amount,
        input.member_id,
        input.note,
        user_id,
    )
    .fetch_one(db)
    .await
}

/// Saves the changes. An expected entry becomes an actual one, and `user_id` its author; an
/// actual entry keeps its author.
pub async fn update(
    db: &mut PgConnection,
    id: i64,
    input: &EntryInput,
    user_id: i64,
) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE budget_entries SET month = $2, category_id = $3, amount = $4, member_id = $5, \
             note = $6, updated_at = now(), status = 'actual', \
             created_by = CASE WHEN status = 'expected' THEN $7 ELSE created_by END \
         WHERE id = $1",
        id,
        input.month.to_sqlx() as _,
        input.category_id,
        input.amount,
        input.member_id,
        input.note,
        user_id,
    )
    .execute(db)
    .await?;
    Ok(())
}

/// The expected entry happened, with this amount.
pub async fn confirm(
    db: &mut PgConnection,
    id: i64,
    amount: Decimal,
    user_id: i64,
) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE budget_entries SET status = 'actual', amount = $2, created_by = $3, \
         updated_at = now() WHERE id = $1",
        id,
        amount,
        user_id,
    )
    .execute(db)
    .await?;
    Ok(())
}

/// "Not this month": the entry stays, unseen and not counted, so that it does not come back.
pub async fn skip(db: &mut PgConnection, id: i64) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE budget_entries SET status = 'skipped', updated_at = now() WHERE id = $1",
        id
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Deletes an entry typed by hand. One that comes from a recurring entry is skipped instead.
pub async fn remove(db: &mut PgConnection, id: i64, entry: &BudgetEntry) -> sqlx::Result<()> {
    if entry.recurring_entry_id.is_some() || entry.is_expected() {
        return skip(db, id).await;
    }
    sqlx::query!("DELETE FROM budget_entries WHERE id = $1", id)
        .execute(db)
        .await?;
    Ok(())
}

/// Actual entries of a year, of everybody or of one member, for the calculations.
pub async fn actual_of_year(
    db: &PgPool,
    year: i16,
    member_id: Option<i64>,
) -> sqlx::Result<Vec<Entry>> {
    let rows = sqlx::query!(
        r#"SELECT e.amount, e.month AS "month: SqlDate", e.category_id,
                  c.direction = 'credit' AS "is_credit!", c.kind AS "kind: Kind",
                  c.is_fixed_cost, c.is_off_account
           FROM budget_entries e JOIN categories c ON c.id = e.category_id
           WHERE e.status = 'actual'
             AND e.month BETWEEN make_date($1, 1, 1) AND make_date($1, 12, 1)
             AND ($2::bigint IS NULL OR e.member_id = $2)"#,
        i32::from(year),
        member_id,
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| Entry {
            amount: row.amount,
            is_credit: row.is_credit,
            kind: row.kind,
            is_fixed_cost: row.is_fixed_cost,
            is_off_account: row.is_off_account,
            status: Status::Actual,
            category_id: Some(row.category_id),
            month: Some(row.month.to_jiff()),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_reads_back_as_it_was_written() {
        for text in ["12", "r5-2027-03"] {
            assert_eq!(
                text.parse::<EntryRef>().map(|entry| entry.to_string()),
                Ok(text.to_owned())
            );
        }
        for text in ["", "r", "r5", "r5-2027-13", "x5-2027-03", "-1", "12a"] {
            assert_eq!(text.parse::<EntryRef>(), Err(UnknownRef), "{text}");
        }
    }
}
