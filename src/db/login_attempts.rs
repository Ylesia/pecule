//! Failed logins of the last minutes, to slow down password guessing.

use sqlx::PgPool;

/// Failures allowed in 15 minutes for one account from one address.
pub const PER_ACCOUNT_AND_ADDRESS: i64 = 5;
/// For one address, whatever the accounts tried.
pub const PER_ADDRESS: i64 = 20;
/// For one account, whatever the addresses. Higher: a stranger could otherwise lock its owner out.
pub const PER_ACCOUNT: i64 = 50;
/// Wrong codes for one account, whatever the addresses. Lower: a code has only six digits, and who
/// types one already knows the password.
pub const CODES_PER_ACCOUNT: i64 = 10;

/// What is being checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Password,
    Code,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Attempt {
    /// Recorded as a failure until `forgive` says otherwise.
    Allowed,
    Blocked,
}

/// Records the attempt before the password is checked, so that requests sent together all count.
pub async fn begin(
    db: &PgPool,
    account_key: &str,
    address: &str,
    step: Step,
) -> sqlx::Result<Attempt> {
    let mut tx = db.begin().await?;
    // One attempt at a time for this account and for this address, always locked in that order.
    for key in [account_key, address] {
        sqlx::query!("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))", key)
            .execute(&mut *tx)
            .await?;
    }
    let failures = sqlx::query!(
        r#"SELECT count(*) FILTER (WHERE account_key = $1 AND address = $2) AS "both!",
                  count(*) FILTER (WHERE account_key = $1) AS "account!",
                  count(*) FILTER (WHERE account_key = $1 AND is_code) AS "codes!",
                  count(*) FILTER (WHERE address = $2) AS "address!"
           FROM login_attempts
           WHERE (account_key = $1 OR address = $2)
             AND attempted_at > now() - interval '15 minutes'"#,
        account_key,
        address,
    )
    .fetch_one(&mut *tx)
    .await?;
    if failures.both >= PER_ACCOUNT_AND_ADDRESS
        || failures.address >= PER_ADDRESS
        || failures.account >= PER_ACCOUNT
        || (step == Step::Code && failures.codes >= CODES_PER_ACCOUNT)
    {
        return Ok(Attempt::Blocked);
    }
    sqlx::query!(
        "INSERT INTO login_attempts (account_key, address, is_code) VALUES ($1, $2, $3)",
        account_key,
        address,
        step == Step::Code,
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Attempt::Allowed)
}

/// Forgets the failures of this account from this address, after a complete login.
pub async fn forgive(db: &PgPool, account_key: &str, address: &str) -> sqlx::Result<()> {
    sqlx::query!(
        "DELETE FROM login_attempts WHERE account_key = $1 AND address = $2",
        account_key,
        address,
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Forgets the failures of an account from every address, after a password reset.
pub async fn forgive_account(db: impl sqlx::PgExecutor<'_>, account_key: &str) -> sqlx::Result<()> {
    sqlx::query!(
        "DELETE FROM login_attempts WHERE account_key = $1",
        account_key
    )
    .execute(db)
    .await?;
    Ok(())
}

pub async fn delete_old(db: &PgPool) -> sqlx::Result<()> {
    sqlx::query!("DELETE FROM login_attempts WHERE attempted_at < now() - interval '1 day'")
        .execute(db)
        .await?;
    Ok(())
}
