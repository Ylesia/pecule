//! Log of the price updates, and the sources that stay silent.

use jiff::Timestamp;
use jiff_sqlx::{Timestamp as SqlTimestamp, ToSqlx};
use sqlx::PgPool;

use crate::domain::wealth::kinds::{StartedBy, UpdateCategory};

pub async fn start(
    db: &PgPool,
    category: UpdateCategory,
    started_by: StartedBy,
    now: Timestamp,
) -> sqlx::Result<i64> {
    sqlx::query_scalar!(
        "INSERT INTO price_update_runs (category, started_by, started_at) VALUES ($1, $2, $3)
         RETURNING id",
        category as UpdateCategory,
        started_by as StartedBy,
        now.to_sqlx() as SqlTimestamp,
    )
    .fetch_one(db)
    .await
}

/// Numbers of assets, or of currencies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Counts {
    pub updated: i32,
    pub skipped: i32,
    pub errors: i32,
}

/// `lines` is a JSON list.
pub async fn finish(
    db: &PgPool,
    id: i64,
    now: Timestamp,
    counts: Counts,
    lines: &str,
) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE price_update_runs SET finished_at = $2, updated_count = $3, skipped_count = $4,
                error_count = $5, lines = $6::text::jsonb
         WHERE id = $1",
        id,
        now.to_sqlx() as SqlTimestamp,
        counts.updated,
        counts.skipped,
        counts.errors,
        lines,
    )
    .execute(db)
    .await?;
    Ok(())
}

/// When someone last used the button.
pub async fn last_button_use(db: &PgPool) -> sqlx::Result<Option<Timestamp>> {
    let last = sqlx::query_scalar!(
        r#"SELECT MAX(started_at) AS "last: SqlTimestamp" FROM price_update_runs
           WHERE started_by = 'button'"#
    )
    .fetch_one(db)
    .await?;
    Ok(last.map(SqlTimestamp::to_jiff))
}

pub async fn delete_before(db: &PgPool, limit: Timestamp) -> sqlx::Result<u64> {
    let deleted = sqlx::query!(
        "DELETE FROM price_update_runs WHERE started_at < $1",
        limit.to_sqlx() as SqlTimestamp,
    )
    .execute(db)
    .await?;
    Ok(deleted.rows_affected())
}

/// What the log says of a source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Activity {
    pub first_try: Option<Timestamp>,
    /// End of the last update that worked: one that changed something, or that met no error.
    pub last_success: Option<Timestamp>,
}

pub async fn activity(db: &PgPool, category: UpdateCategory) -> sqlx::Result<Activity> {
    let row = sqlx::query!(
        r#"SELECT MIN(started_at) AS "first_try: SqlTimestamp",
                  MAX(finished_at) FILTER (WHERE updated_count > 0 OR error_count = 0)
                      AS "last_success: SqlTimestamp"
           FROM price_update_runs WHERE category = $1"#,
        category as UpdateCategory,
    )
    .fetch_one(db)
    .await?;
    Ok(Activity {
        first_try: row.first_try.map(SqlTimestamp::to_jiff),
        last_success: row.last_success.map(SqlTimestamp::to_jiff),
    })
}

/// Start and lines of the last update that failed altogether.
pub async fn last_failure(
    db: &PgPool,
    category: UpdateCategory,
) -> sqlx::Result<Option<(Timestamp, String)>> {
    let row = sqlx::query!(
        r#"SELECT started_at AS "started_at: SqlTimestamp", lines::text AS "lines!"
           FROM price_update_runs
           WHERE category = $1 AND finished_at IS NOT NULL
             AND updated_count = 0 AND error_count > 0
           ORDER BY started_at DESC LIMIT 1"#,
        category as UpdateCategory,
    )
    .fetch_optional(db)
    .await?;
    Ok(row.map(|row| (row.started_at.to_jiff(), row.lines)))
}

/// A source that stopped working.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Incident {
    pub id: i64,
    pub category: UpdateCategory,
    pub opened_at: Timestamp,
    /// Before the incident.
    pub last_success: Option<Timestamp>,
    pub recovered_at: Option<Timestamp>,
    pub alert_sent: bool,
}

/// Incidents not over yet, and those whose end was not announced. Oldest first.
pub async fn incidents_to_follow(db: &PgPool) -> sqlx::Result<Vec<Incident>> {
    let rows = sqlx::query!(
        r#"SELECT id, category AS "category: UpdateCategory",
                  opened_at AS "opened_at: SqlTimestamp",
                  last_success_at AS "last_success_at: SqlTimestamp",
                  recovered_at AS "recovered_at: SqlTimestamp", alert_sent
           FROM price_source_incidents
           WHERE recovered_at IS NULL OR NOT recovery_sent ORDER BY id"#
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| Incident {
            id: row.id,
            category: row.category,
            opened_at: row.opened_at.to_jiff(),
            last_success: row.last_success_at.map(SqlTimestamp::to_jiff),
            recovered_at: row.recovered_at.map(SqlTimestamp::to_jiff),
            alert_sent: row.alert_sent,
        })
        .collect())
}

/// None when there is already an open one.
pub async fn add_incident(
    db: &PgPool,
    category: UpdateCategory,
    last_success: Option<Timestamp>,
    now: Timestamp,
) -> sqlx::Result<Option<Incident>> {
    let id = sqlx::query_scalar!(
        "INSERT INTO price_source_incidents (category, opened_at, last_success_at)
         VALUES ($1, $2, $3) ON CONFLICT DO NOTHING RETURNING id",
        category as UpdateCategory,
        now.to_sqlx() as SqlTimestamp,
        last_success.map(ToSqlx::to_sqlx) as Option<SqlTimestamp>,
    )
    .fetch_optional(db)
    .await?;
    Ok(id.map(|id| Incident {
        id,
        category,
        opened_at: now,
        last_success,
        recovered_at: None,
        alert_sent: false,
    }))
}

pub async fn close_incident(db: &PgPool, id: i64, now: Timestamp) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE price_source_incidents SET recovered_at = $2 WHERE id = $1",
        id,
        now.to_sqlx() as SqlTimestamp,
    )
    .execute(db)
    .await?;
    Ok(())
}

pub async fn mark_alert_sent(db: &PgPool, id: i64) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE price_source_incidents SET alert_sent = TRUE WHERE id = $1",
        id
    )
    .execute(db)
    .await?;
    Ok(())
}

pub async fn mark_recovery_sent(db: &PgPool, id: i64) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE price_source_incidents SET recovery_sent = TRUE WHERE id = $1",
        id
    )
    .execute(db)
    .await?;
    Ok(())
}
