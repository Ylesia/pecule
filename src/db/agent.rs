//! Access of the AI agents: tokens, calls and proposals.

use std::collections::BTreeMap;

use jiff::{Timestamp, civil::Date};
use jiff_sqlx::{Date as SqlDate, Timestamp as SqlTimestamp, ToSqlx};
use sqlx::{PgConnection, PgExecutor, PgPool, types::Json};

use super::admin::Part;
use crate::domain::coded::coded;

/// One text per field of a form.
pub type Values = BTreeMap<String, String>;

pub const NAME_CHARS: usize = 60;
pub const TOOL_CHARS: usize = 60;
pub const PARAMETERS_CHARS: usize = 2000;
pub const REASON_CHARS: usize = 500;
pub const SUMMARY_CHARS: usize = 300;

// ----- Tokens -----

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub id: i64,
    pub name: String,
    pub prefix: String,
    pub is_active: bool,
    pub expires_on: Option<Date>,
    pub can_read_admin: bool,
    pub can_propose: bool,
    pub created_by: Option<String>,
    pub created_at: Timestamp,
    /// Among the calls still in the log.
    pub last_call_at: Option<Timestamp>,
}

/// Every token, or the one numbered `id`.
pub async fn tokens(db: impl PgExecutor<'_>, id: Option<i64>) -> sqlx::Result<Vec<Token>> {
    let rows = sqlx::query!(
        r#"SELECT t.id, t.name, t.prefix, t.is_active, t.expires_on AS "expires_on: SqlDate",
                  t.can_read_admin, t.can_propose, u.username AS "created_by?",
                  t.created_at AS "created_at: SqlTimestamp",
                  (SELECT max(c.called_at) FROM agent_calls c WHERE c.token_id = t.id)
                      AS "last_call_at: SqlTimestamp"
           FROM agent_tokens t LEFT JOIN users u ON u.id = t.created_by
           WHERE $1::bigint IS NULL OR t.id = $1 ORDER BY t.name"#,
        id
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| Token {
            id: row.id,
            name: row.name,
            prefix: row.prefix,
            is_active: row.is_active,
            expires_on: row.expires_on.map(SqlDate::to_jiff),
            can_read_admin: row.can_read_admin,
            can_propose: row.can_propose,
            created_by: row.created_by,
            created_at: row.created_at.to_jiff(),
            last_call_at: row.last_call_at.map(SqlTimestamp::to_jiff),
        })
        .collect())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenInput {
    pub name: String,
    pub is_active: bool,
    pub expires_on: Option<Date>,
    pub can_read_admin: bool,
    pub can_propose: bool,
}

pub async fn add_token(
    db: &mut PgConnection,
    input: &TokenInput,
    (hash, prefix): (&str, &str),
    user_id: i64,
) -> sqlx::Result<i64> {
    sqlx::query_scalar!(
        "INSERT INTO agent_tokens
             (name, hash, prefix, is_active, expires_on, can_read_admin, can_propose, created_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING id",
        input.name,
        hash,
        prefix,
        input.is_active,
        input.expires_on.map(|date| date.to_sqlx()) as _,
        input.can_read_admin,
        input.can_propose,
        user_id,
    )
    .fetch_one(db)
    .await
}

pub async fn update_token(db: &mut PgConnection, id: i64, input: &TokenInput) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE agent_tokens SET name = $2, is_active = $3, expires_on = $4, can_read_admin = $5,
             can_propose = $6 WHERE id = $1",
        id,
        input.name,
        input.is_active,
        input.expires_on.map(|date| date.to_sqlx()) as _,
        input.can_read_admin,
        input.can_propose,
    )
    .execute(db)
    .await?;
    Ok(())
}

pub async fn delete_token(db: &mut PgConnection, id: i64) -> sqlx::Result<()> {
    sqlx::query!("DELETE FROM agent_tokens WHERE id = $1", id)
        .execute(db)
        .await?;
    Ok(())
}

/// A token that may work, to compare with the one received.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub id: i64,
    pub name: String,
    pub hash: String,
    pub can_read_admin: bool,
    pub can_propose: bool,
}

/// Active tokens with this prefix that did not expire before `today`.
pub async fn candidates(db: &PgPool, prefix: &str, today: Date) -> sqlx::Result<Vec<Candidate>> {
    sqlx::query_as!(
        Candidate,
        "SELECT id, name, hash, can_read_admin, can_propose FROM agent_tokens
         WHERE prefix = $1 AND is_active AND (expires_on IS NULL OR expires_on >= $2)",
        prefix,
        today.to_sqlx() as _,
    )
    .fetch_all(db)
    .await
}

// ----- Calls -----

pub struct NewCall<'a> {
    pub token_id: i64,
    pub agent_name: &'a str,
    pub tool: &'a str,
    pub parameters: &'a str,
    pub duration_ms: i32,
    pub succeeded: bool,
}

pub async fn record_call(db: &PgPool, call: &NewCall<'_>) -> sqlx::Result<()> {
    sqlx::query!(
        "INSERT INTO agent_calls (token_id, agent_name, tool, parameters, duration_ms, succeeded)
         VALUES ($1, $2, $3, $4, $5, $6)",
        call.token_id,
        call.agent_name,
        call.tool,
        call.parameters,
        call.duration_ms,
        call.succeeded,
    )
    .execute(db)
    .await?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub agent_name: String,
    pub tool: String,
    pub parameters: String,
    pub called_at: Timestamp,
    pub duration_ms: i32,
    pub succeeded: bool,
}

/// Latest first. Empty filters mean "all".
pub async fn calls(
    db: &PgPool,
    agent: &str,
    tool: &str,
    succeeded: Option<bool>,
    part: Part,
) -> sqlx::Result<Vec<Call>> {
    let rows = sqlx::query!(
        r#"SELECT agent_name, tool, parameters, called_at AS "called_at: SqlTimestamp",
                  duration_ms, succeeded
           FROM agent_calls
           WHERE ($1 = '' OR agent_name = $1) AND ($2 = '' OR tool = $2)
             AND ($3::boolean IS NULL OR succeeded = $3)
           ORDER BY called_at DESC, id DESC LIMIT $4 OFFSET $5"#,
        agent,
        tool,
        succeeded,
        part.limit,
        part.offset,
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| Call {
            agent_name: row.agent_name,
            tool: row.tool,
            parameters: row.parameters,
            called_at: row.called_at.to_jiff(),
            duration_ms: row.duration_ms,
            succeeded: row.succeeded,
        })
        .collect())
}

/// Names for the filters of the log: agents, then tools.
pub async fn call_names(db: &PgPool) -> sqlx::Result<(Vec<String>, Vec<String>)> {
    let row = sqlx::query!(
        r#"SELECT COALESCE(array_agg(DISTINCT agent_name), '{}') AS "agents!",
                  COALESCE(array_agg(DISTINCT tool), '{}') AS "tools!" FROM agent_calls"#
    )
    .fetch_one(db)
    .await?;
    Ok((row.agents, row.tools))
}

pub async fn delete_calls_before(db: &PgPool, limit: Timestamp) -> sqlx::Result<u64> {
    let deleted = sqlx::query!(
        "DELETE FROM agent_calls WHERE called_at < $1",
        limit.to_sqlx() as _
    )
    .execute(db)
    .await?;
    Ok(deleted.rows_affected())
}

// ----- Proposals -----

coded!(Status {
    Waiting = "waiting",
    Approved = "approved",
});

pub struct NewProposal<'a> {
    pub token_id: i64,
    pub agent_name: &'a str,
    pub form: &'a str,
    pub object_key: Option<&'a str>,
    pub proposed: &'a Values,
    pub before: &'a Values,
    pub reason: &'a str,
    pub summary: &'a str,
}

/// First number of the lock; the second is the number of the token.
const LOCK: i32 = 1010;

/// Two calls with the same token add their proposals one after the other. Such a lock needs no
/// right, unlike SELECT FOR UPDATE.
pub async fn lock_token(db: &mut PgConnection, token_id: i64) -> sqlx::Result<()> {
    let token = i32::try_from(token_id % (1 << 31)).unwrap_or_default();
    sqlx::query!("SELECT pg_advisory_xact_lock($1, $2)", LOCK, token)
        .fetch_one(db)
        .await?;
    Ok(())
}

pub async fn identical_proposal(
    db: &mut PgConnection,
    proposal: &NewProposal<'_>,
) -> sqlx::Result<Option<i64>> {
    sqlx::query_scalar!(
        "SELECT id FROM agent_proposals WHERE token_id = $1 AND status = 'waiting' AND form = $2
             AND object_key IS NOT DISTINCT FROM $3 AND proposed = $4 ORDER BY id DESC LIMIT 1",
        proposal.token_id,
        proposal.form,
        proposal.object_key,
        Json(proposal.proposed) as _,
    )
    .fetch_optional(db)
    .await
}

/// All the proposals of a token, and those that wait.
pub async fn count_of_token(db: impl PgExecutor<'_>, token_id: i64) -> sqlx::Result<(i64, i64)> {
    let row = sqlx::query!(
        r#"SELECT count(*) AS "total!", count(*) FILTER (WHERE status = 'waiting') AS "waiting!"
           FROM agent_proposals WHERE token_id = $1"#,
        token_id
    )
    .fetch_one(db)
    .await?;
    Ok((row.total, row.waiting))
}

pub async fn add_proposal(db: &mut PgConnection, proposal: &NewProposal<'_>) -> sqlx::Result<i64> {
    sqlx::query_scalar!(
        "INSERT INTO agent_proposals
             (token_id, agent_name, form, object_key, proposed, before, reason, summary)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING id",
        proposal.token_id,
        proposal.agent_name,
        proposal.form,
        proposal.object_key,
        Json(proposal.proposed) as _,
        Json(proposal.before) as _,
        proposal.reason,
        proposal.summary,
    )
    .fetch_one(db)
    .await
}

/// Everything in it was written by an agent: it is checked again before it is used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposal {
    pub id: i64,
    pub agent_name: String,
    pub form: String,
    pub object_key: Option<String>,
    pub proposed: serde_json::Value,
    pub before: serde_json::Value,
    pub reason: String,
    pub summary: String,
    pub status: Status,
    pub created_at: Timestamp,
    pub processed_at: Option<Timestamp>,
    pub result_key: Option<String>,
}

impl Proposal {
    pub fn is_waiting(&self) -> bool {
        self.status == Status::Waiting
    }
}

/// Which proposals to read.
#[derive(Debug, Clone, Copy, Default)]
pub struct Wanted<'a> {
    pub id: Option<i64>,
    pub token_id: Option<i64>,
    pub status: Option<Status>,
    /// Empty: any.
    pub agent: &'a str,
}

/// Latest first.
pub async fn proposals(
    db: impl PgExecutor<'_>,
    wanted: Wanted<'_>,
    part: Part,
) -> sqlx::Result<Vec<Proposal>> {
    let rows = sqlx::query!(
        r#"SELECT id, agent_name, form, object_key, proposed, before, reason, summary,
                  status AS "status: Status", created_at AS "created_at: SqlTimestamp",
                  processed_at AS "processed_at: SqlTimestamp", result_key
           FROM agent_proposals
           WHERE ($1::bigint IS NULL OR id = $1) AND ($2::bigint IS NULL OR token_id = $2)
             AND ($3::text IS NULL OR status = $3) AND ($4 = '' OR agent_name = $4)
           ORDER BY id DESC LIMIT $5 OFFSET $6"#,
        wanted.id,
        wanted.token_id,
        wanted.status.map(Status::code),
        wanted.agent,
        part.limit,
        part.offset,
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| Proposal {
            id: row.id,
            agent_name: row.agent_name,
            form: row.form,
            object_key: row.object_key,
            proposed: row.proposed,
            before: row.before,
            reason: row.reason,
            summary: row.summary,
            status: row.status,
            created_at: row.created_at.to_jiff(),
            processed_at: row.processed_at.map(SqlTimestamp::to_jiff),
            result_key: row.result_key,
        })
        .collect())
}

pub async fn find_proposal(db: impl PgExecutor<'_>, id: i64) -> sqlx::Result<Option<Proposal>> {
    let wanted = Wanted {
        id: Some(id),
        ..Wanted::default()
    };
    Ok(proposals(db, wanted, Part::FIRST).await?.pop())
}

/// The proposal, kept for this transaction.
pub async fn lock_proposal(db: &mut PgConnection, id: i64) -> sqlx::Result<Option<Proposal>> {
    sqlx::query!(
        "SELECT id FROM agent_proposals WHERE id = $1 FOR UPDATE",
        id
    )
    .fetch_optional(&mut *db)
    .await?;
    find_proposal(db, id).await
}

/// User who approved it. None when it is not approved, or when the account is gone.
pub async fn approver(db: &PgPool, id: i64) -> sqlx::Result<Option<String>> {
    sqlx::query_scalar!(
        "SELECT u.username FROM agent_proposals p JOIN users u ON u.id = p.processed_by
         WHERE p.id = $1",
        id
    )
    .fetch_optional(db)
    .await
}

/// Agents that proposed something.
pub async fn proposal_agents(db: &PgPool) -> sqlx::Result<Vec<String>> {
    sqlx::query_scalar!("SELECT DISTINCT agent_name FROM agent_proposals ORDER BY agent_name")
        .fetch_all(db)
        .await
}

pub async fn waiting_count(db: &PgPool) -> sqlx::Result<i64> {
    sqlx::query_scalar!(
        r#"SELECT count(*) AS "count!" FROM agent_proposals WHERE status = 'waiting'"#
    )
    .fetch_one(db)
    .await
}

pub async fn mark_approved(
    db: &mut PgConnection,
    id: i64,
    user_id: i64,
    result_key: &str,
) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE agent_proposals SET status = 'approved', processed_by = $2, processed_at = now(),
             result_key = $3 WHERE id = $1",
        id,
        user_id,
        result_key,
    )
    .execute(db)
    .await?;
    Ok(())
}

pub async fn change_proposal(
    db: &mut PgConnection,
    id: i64,
    proposed: &Values,
    before: &Values,
    summary: &str,
) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE agent_proposals SET proposed = $2, before = $3, summary = $4 WHERE id = $1",
        id,
        Json(proposed) as _,
        Json(before) as _,
        summary,
    )
    .execute(db)
    .await?;
    Ok(())
}

pub async fn delete_proposal(db: &mut PgConnection, id: i64) -> sqlx::Result<()> {
    sqlx::query!("DELETE FROM agent_proposals WHERE id = $1", id)
        .execute(db)
        .await?;
    Ok(())
}
