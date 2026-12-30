//! Accounts locked by too many wrong passwords, and the log of the logins.

use jiff::Timestamp;
use jiff_sqlx::Timestamp as SqlTimestamp;
use sqlx::{PgConnection, PgPool};

use super::Part;
use crate::{
    db::login_attempts::{CODES_PER_ACCOUNT, PER_ACCOUNT, PER_ACCOUNT_AND_ADDRESS, PER_ADDRESS},
    domain::coded::coded,
};

coded!(LoginOutcome {
    Accepted = "accepted",
    Wrong = "wrong",
    /// Of the second step: the password was right.
    WrongCode = "wrong_code",
    /// Refused without looking at the password: too many failures before.
    Blocked = "blocked",
});

/// `username` is what was typed: only the number of an existing account is kept.
pub async fn record(
    db: &PgPool,
    username: &str,
    address: &str,
    outcome: LoginOutcome,
) -> sqlx::Result<()> {
    sqlx::query!(
        "INSERT INTO login_log (user_id, address, outcome)
         VALUES ((SELECT id FROM users WHERE lower(username) = lower($1)), $2, $3)",
        username,
        address,
        outcome as LoginOutcome,
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Three months are enough to look into something odd.
pub async fn delete_old(db: &PgPool) -> sqlx::Result<()> {
    sqlx::query!("DELETE FROM login_log WHERE attempted_at < now() - interval '90 days'")
        .execute(db)
        .await?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Login {
    pub attempted_at: Timestamp,
    /// None for a name that no account has.
    pub username: Option<String>,
    pub address: String,
    pub outcome: LoginOutcome,
}

pub async fn list(db: &PgPool, outcome: &str, part: Part) -> sqlx::Result<Vec<Login>> {
    let rows = sqlx::query!(
        r#"SELECT l.attempted_at AS "attempted_at: SqlTimestamp", u.username AS "username?",
                  l.address, l.outcome AS "outcome: LoginOutcome"
           FROM login_log l LEFT JOIN users u ON u.id = l.user_id
           WHERE $1 = '' OR l.outcome = $1
           ORDER BY l.attempted_at DESC, l.id DESC LIMIT $2 OFFSET $3"#,
        outcome,
        part.limit,
        part.offset,
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| Login {
            attempted_at: row.attempted_at.to_jiff(),
            username: row.username,
            address: row.address,
            outcome: row.outcome,
        })
        .collect())
}

/// Failures of the last 15 minutes for one account from one address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failures {
    /// Number of the latest one: the address of its button.
    pub id: i64,
    pub account_key: String,
    pub address: String,
    pub count: i64,
    pub last_at: Timestamp,
    pub is_locked: bool,
}

pub async fn failures(db: &PgPool) -> sqlx::Result<Vec<Failures>> {
    let rows = sqlx::query!(
        r#"WITH recent AS (
               SELECT id, account_key, address, attempted_at, is_code FROM login_attempts
               WHERE attempted_at > now() - interval '15 minutes')
           SELECT max(r.id) AS "id!", r.account_key, r.address, count(*) AS "count!",
                  max(r.attempted_at) AS "last_at!: SqlTimestamp",
                  count(*) >= $1
                  OR (SELECT count(*) FROM recent a WHERE a.address = r.address) >= $2
                  OR (SELECT count(*) FROM recent a WHERE a.account_key = r.account_key) >= $3
                  OR (SELECT count(*) FROM recent a
                      WHERE a.account_key = r.account_key AND a.is_code) >= $4
                      AS "is_locked!"
           FROM recent r GROUP BY r.account_key, r.address ORDER BY max(r.attempted_at) DESC"#,
        PER_ACCOUNT_AND_ADDRESS,
        PER_ADDRESS,
        PER_ACCOUNT,
        CODES_PER_ACCOUNT,
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| Failures {
            id: row.id,
            account_key: row.account_key,
            address: row.address,
            count: row.count,
            last_at: row.last_at.to_jiff(),
            is_locked: row.is_locked,
        })
        .collect())
}

/// Forgets the failures of this account and of this address. None when there is nothing left.
pub async fn unlock(db: &mut PgConnection, attempt_id: i64) -> sqlx::Result<Option<String>> {
    let deleted = sqlx::query!(
        "DELETE FROM login_attempts a USING login_attempts chosen
         WHERE chosen.id = $1
           AND (a.account_key = chosen.account_key OR a.address = chosen.address)
         RETURNING chosen.address",
        attempt_id,
    )
    .fetch_all(db)
    .await?;
    Ok(deleted.into_iter().next().map(|row| row.address))
}
