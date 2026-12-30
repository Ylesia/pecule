//! Simulations saved in the rental, income tax and loan modules.

use std::collections::BTreeMap;

use jiff::Timestamp;
use jiff_sqlx::Timestamp as SqlTimestamp;
use sqlx::{PgExecutor, PgPool, types::Json};

use crate::modules::Module;

/// Format of the inputs written today.
const INPUTS_VERSION: i16 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scenario {
    pub id: i64,
    pub name: String,
    pub notes: String,
    /// One text per field of the form.
    pub inputs: BTreeMap<String, String>,
    /// Name of a user. None when the account was deleted.
    pub created_by: Option<String>,
    pub updated_by: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

pub struct ScenarioInput {
    pub name: String,
    pub notes: String,
    pub inputs: BTreeMap<String, String>,
}

struct Row {
    id: i64,
    name: String,
    notes: String,
    inputs: Json<BTreeMap<String, String>>,
    created_by: Option<String>,
    updated_by: Option<String>,
    created_at: SqlTimestamp,
    updated_at: SqlTimestamp,
}

impl From<Row> for Scenario {
    fn from(row: Row) -> Self {
        Self {
            id: row.id,
            name: row.name,
            notes: row.notes,
            inputs: row.inputs.0,
            created_by: row.created_by,
            updated_by: row.updated_by,
            created_at: row.created_at.to_jiff(),
            updated_at: row.updated_at.to_jiff(),
        }
    }
}

/// Scenarios of a module, last changed first: all of them, or those of `ids`.
async fn select(
    db: impl PgExecutor<'_>,
    module: Module,
    ids: Option<&[i64]>,
) -> sqlx::Result<Vec<Scenario>> {
    let rows = sqlx::query_as!(
        Row,
        r#"SELECT s.id, s.name, s.notes, s.inputs AS "inputs: Json<BTreeMap<String, String>>",
                  COALESCE(mc.name, uc.username) AS created_by,
                  COALESCE(mu.name, uu.username) AS updated_by,
                  s.created_at AS "created_at: SqlTimestamp",
                  s.updated_at AS "updated_at: SqlTimestamp"
           FROM scenarios s
           LEFT JOIN users uc ON uc.id = s.created_by LEFT JOIN members mc ON mc.user_id = uc.id
           LEFT JOIN users uu ON uu.id = s.updated_by LEFT JOIN members mu ON mu.user_id = uu.id
           WHERE s.module = $1 AND ($2::bigint[] IS NULL OR s.id = ANY($2))
           ORDER BY s.updated_at DESC, s.id DESC"#,
        module.code(),
        ids,
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(Scenario::from).collect())
}

/// The same without reading the user accounts, which the agents may not: the author is named
/// only when the account belongs to a member. All of them, or the one numbered `id`.
pub async fn without_accounts(
    db: impl PgExecutor<'_>,
    module: Module,
    id: Option<i64>,
) -> sqlx::Result<Vec<Scenario>> {
    let rows = sqlx::query_as!(
        Row,
        r#"SELECT s.id, s.name, s.notes, s.inputs AS "inputs: Json<BTreeMap<String, String>>",
                  mc.name AS created_by, mu.name AS updated_by,
                  s.created_at AS "created_at: SqlTimestamp",
                  s.updated_at AS "updated_at: SqlTimestamp"
           FROM scenarios s
           LEFT JOIN members mc ON mc.user_id = s.created_by
           LEFT JOIN members mu ON mu.user_id = s.updated_by
           WHERE s.module = $1 AND ($2::bigint IS NULL OR s.id = $2)
           ORDER BY s.updated_at DESC, s.id DESC"#,
        module.code(),
        id,
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(Scenario::from).collect())
}

pub async fn all(db: &PgPool, module: Module) -> sqlx::Result<Vec<Scenario>> {
    select(db, module, None).await
}

pub async fn find(db: &PgPool, module: Module, id: i64) -> sqlx::Result<Option<Scenario>> {
    Ok(select(db, module, Some(&[id])).await?.pop())
}

/// In no given order. A number without a scenario is left out.
pub async fn among(db: &PgPool, module: Module, ids: &[i64]) -> sqlx::Result<Vec<Scenario>> {
    select(db, module, Some(ids)).await
}

/// The one changed last.
pub async fn latest(db: &PgPool, module: Module) -> sqlx::Result<Option<Scenario>> {
    let id = sqlx::query_scalar!(
        "SELECT id FROM scenarios WHERE module = $1 ORDER BY updated_at DESC, id DESC LIMIT 1",
        module.code(),
    )
    .fetch_optional(db)
    .await?;
    match id {
        Some(id) => find(db, module, id).await,
        None => Ok(None),
    }
}

pub async fn add(
    db: impl PgExecutor<'_>,
    module: Module,
    input: &ScenarioInput,
    user_id: i64,
) -> sqlx::Result<i64> {
    sqlx::query_scalar!(
        "INSERT INTO scenarios (module, name, notes, inputs, inputs_version, created_by, updated_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $6) RETURNING id",
        module.code(),
        input.name,
        input.notes,
        Json(&input.inputs) as _,
        INPUTS_VERSION,
        user_id,
    )
    .fetch_one(db)
    .await
}

/// The last one to save wins. Returns false when the scenario was deleted.
pub async fn update(
    db: impl PgExecutor<'_>,
    module: Module,
    id: i64,
    input: &ScenarioInput,
    user_id: i64,
) -> sqlx::Result<bool> {
    let changed = sqlx::query!(
        "UPDATE scenarios SET name = $3, notes = $4, inputs = $5, inputs_version = $6, \
         updated_by = $7, updated_at = now() WHERE id = $1 AND module = $2",
        id,
        module.code(),
        input.name,
        input.notes,
        Json(&input.inputs) as _,
        INPUTS_VERSION,
        user_id,
    )
    .execute(db)
    .await?;
    Ok(changed.rows_affected() == 1)
}

pub async fn delete(db: &PgPool, module: Module, id: i64) -> sqlx::Result<bool> {
    let deleted = sqlx::query!(
        "DELETE FROM scenarios WHERE id = $1 AND module = $2",
        id,
        module.code(),
    )
    .execute(db)
    .await?;
    Ok(deleted.rows_affected() == 1)
}
