use sqlx::PgPool;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurrentUser {
    pub id: i64,
    /// Name of the member, or the user name for an account without a member.
    pub display_name: String,
    pub is_admin: bool,
}

pub struct Credentials {
    pub id: i64,
    pub password_hash: String,
    pub session_version: i32,
    pub has_two_factor: bool,
}

/// The user of a session, unless the account was closed or its password changed since the login.
pub async fn for_session(
    db: &PgPool,
    id: i64,
    session_version: i32,
) -> sqlx::Result<Option<CurrentUser>> {
    sqlx::query_as!(
        CurrentUser,
        r#"SELECT u.id, COALESCE(m.name, u.username) AS "display_name!", u.is_admin
           FROM users u LEFT JOIN members m ON m.user_id = u.id
           WHERE u.id = $1 AND u.session_version = $2 AND u.is_active"#,
        id,
        session_version,
    )
    .fetch_optional(db)
    .await
}

pub async fn credentials(db: &PgPool, username: &str) -> sqlx::Result<Option<Credentials>> {
    sqlx::query_as!(
        Credentials,
        r#"SELECT id, password_hash, session_version,
                  EXISTS (SELECT 1 FROM two_factor t
                          WHERE t.user_id = users.id AND t.confirmed_at IS NOT NULL)
                      AS "has_two_factor!"
           FROM users WHERE lower(username) = lower($1) AND is_active"#,
        username,
    )
    .fetch_optional(db)
    .await
}

pub async fn username(db: &PgPool, id: i64) -> sqlx::Result<String> {
    sqlx::query_scalar!("SELECT username FROM users WHERE id = $1", id)
        .fetch_one(db)
        .await
}

pub async fn record_login(db: &PgPool, id: i64) -> sqlx::Result<()> {
    sqlx::query!("UPDATE users SET last_login_at = now() WHERE id = $1", id)
        .execute(db)
        .await?;
    Ok(())
}

/// Returns false when the user name is taken.
pub async fn create_admin(db: &PgPool, username: &str, password_hash: &str) -> sqlx::Result<bool> {
    let created = sqlx::query!(
        "INSERT INTO users (username, password_hash, is_admin) VALUES ($1, $2, TRUE) \
         ON CONFLICT DO NOTHING",
        username,
        password_hash,
    )
    .execute(db)
    .await?;
    Ok(created.rows_affected() == 1)
}

/// Changes the password and ends the open sessions. Returns false when there is no such account.
pub async fn set_password(db: &PgPool, username: &str, password_hash: &str) -> sqlx::Result<bool> {
    let changed = sqlx::query!(
        "UPDATE users SET password_hash = $2, session_version = session_version + 1 \
         WHERE lower(username) = lower($1)",
        username,
        password_hash,
    )
    .execute(db)
    .await?;
    Ok(changed.rows_affected() == 1)
}
