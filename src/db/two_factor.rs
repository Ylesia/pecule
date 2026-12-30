//! Second factor of the accounts. The secret itself is never here: see `crate::two_factor`.

use jiff::Timestamp;
use jiff_sqlx::Timestamp as SqlTimestamp;
use sqlx::{PgConnection, PgPool};

/// Period of a code, or hash of a recovery code.
pub enum Proof {
    Step(i64),
    Recovery(Vec<u8>),
}

pub struct Enabled {
    pub since: Timestamp,
    pub recovery_codes_left: i64,
}

/// None when the account has no second factor.
pub async fn enabled(db: &PgPool, user_id: i64) -> sqlx::Result<Option<Enabled>> {
    let row = sqlx::query!(
        r#"SELECT t.confirmed_at AS "since!: SqlTimestamp",
                  (SELECT count(*) FROM recovery_codes c
                   WHERE c.user_id = t.user_id AND c.used_at IS NULL) AS "left!"
           FROM two_factor t WHERE t.user_id = $1 AND t.confirmed_at IS NOT NULL"#,
        user_id,
    )
    .fetch_optional(db)
    .await?;
    Ok(row.map(|row| Enabled {
        since: row.since.to_jiff(),
        recovery_codes_left: row.left,
    }))
}

/// Starts again when it was never confirmed. False when a second factor is already on.
pub async fn start(db: &PgPool, user_id: i64, salt: &[u8]) -> sqlx::Result<bool> {
    let written = sqlx::query!(
        "INSERT INTO two_factor (user_id, salt) VALUES ($1, $2)
         ON CONFLICT (user_id) DO UPDATE SET salt = EXCLUDED.salt, started_at = now(), last_step = 0
         WHERE two_factor.confirmed_at IS NULL",
        user_id,
        salt,
    )
    .execute(db)
    .await?;
    Ok(written.rows_affected() == 1)
}

/// Salt of a second factor that waits for its first code. An old one is forgotten.
pub async fn waiting_salt(db: &PgPool, user_id: i64) -> sqlx::Result<Option<Vec<u8>>> {
    sqlx::query_scalar!(
        "SELECT salt FROM two_factor WHERE user_id = $1 AND confirmed_at IS NULL
         AND started_at > now() - interval '15 minutes'",
        user_id,
    )
    .fetch_optional(db)
    .await
}

/// Switches it on, stores the recovery codes and ends the other sessions of the account. Gives the
/// new version of its sessions, None when there is nothing to confirm any longer.
pub async fn confirm(
    db: &PgPool,
    user_id: i64,
    salt: &[u8],
    step: i64,
    code_hashes: &[Vec<u8>],
) -> sqlx::Result<Option<i32>> {
    let mut tx = db.begin().await?;
    let confirmed = sqlx::query!(
        "UPDATE two_factor SET confirmed_at = now(), last_step = $3
         WHERE user_id = $1 AND salt = $2 AND confirmed_at IS NULL",
        user_id,
        salt,
        step,
    )
    .execute(&mut *tx)
    .await?;
    if confirmed.rows_affected() != 1 {
        return Ok(None);
    }
    put_recovery_codes(&mut tx, user_id, code_hashes).await?;
    let version = sqlx::query_scalar!(
        "UPDATE users SET session_version = session_version + 1 WHERE id = $1
         RETURNING session_version",
        user_id,
    )
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Some(version))
}

async fn put_recovery_codes(
    db: &mut PgConnection,
    user_id: i64,
    code_hashes: &[Vec<u8>],
) -> sqlx::Result<()> {
    sqlx::query!("DELETE FROM recovery_codes WHERE user_id = $1", user_id)
        .execute(&mut *db)
        .await?;
    sqlx::query!(
        "INSERT INTO recovery_codes (user_id, code_hash) SELECT $1, unnest($2::bytea[])",
        user_id,
        code_hashes,
    )
    .execute(&mut *db)
    .await?;
    Ok(())
}

/// Replaces the recovery codes. False when the second factor is off.
pub async fn renew_recovery_codes(
    db: &PgPool,
    user_id: i64,
    code_hashes: &[Vec<u8>],
) -> sqlx::Result<bool> {
    let mut tx = db.begin().await?;
    let known = sqlx::query!(
        "SELECT user_id FROM two_factor WHERE user_id = $1 AND confirmed_at IS NOT NULL FOR UPDATE",
        user_id,
    )
    .fetch_optional(&mut *tx)
    .await?;
    if known.is_none() {
        return Ok(false);
    }
    put_recovery_codes(&mut tx, user_id, code_hashes).await?;
    tx.commit().await?;
    Ok(true)
}

/// What the login needs to check a code.
pub async fn salt(db: &PgPool, user_id: i64) -> sqlx::Result<Option<Vec<u8>>> {
    sqlx::query_scalar!(
        "SELECT salt FROM two_factor WHERE user_id = $1 AND confirmed_at IS NOT NULL",
        user_id,
    )
    .fetch_optional(db)
    .await
}

/// True once for each code, even when two requests bring it at the same time.
pub async fn spend(db: &PgPool, user_id: i64, proof: Proof) -> sqlx::Result<bool> {
    let spent = match proof {
        Proof::Step(step) => {
            sqlx::query!(
                "UPDATE two_factor SET last_step = $2
                 WHERE user_id = $1 AND confirmed_at IS NOT NULL AND last_step < $2",
                user_id,
                step,
            )
            .execute(db)
            .await?
        }
        Proof::Recovery(hash) => {
            sqlx::query!(
                "UPDATE recovery_codes SET used_at = now()
                 WHERE user_id = $1 AND code_hash = $2 AND used_at IS NULL",
                user_id,
                hash,
            )
            .execute(db)
            .await?
        }
    };
    Ok(spent.rows_affected() == 1)
}

/// Switches it off. False when it was not on.
pub async fn remove(db: &mut PgConnection, user_id: i64) -> sqlx::Result<bool> {
    let removed = sqlx::query!("DELETE FROM two_factor WHERE user_id = $1", user_id)
        .execute(db)
        .await?;
    Ok(removed.rows_affected() == 1)
}

/// For the command line. False when there is no such account, or when it was not on.
pub async fn remove_of(db: &PgPool, username: &str) -> sqlx::Result<bool> {
    let removed = sqlx::query!(
        "DELETE FROM two_factor USING users
         WHERE users.id = two_factor.user_id AND lower(users.username) = lower($1)",
        username,
    )
    .execute(db)
    .await?;
    Ok(removed.rows_affected() == 1)
}
