//! Accounts used to log in, and members of the household.

use jiff::Timestamp;
use jiff_sqlx::Timestamp as SqlTimestamp;
use sqlx::PgConnection;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub id: i64,
    pub username: String,
    pub is_admin: bool,
    pub is_active: bool,
    pub last_login_at: Option<Timestamp>,
    pub has_two_factor: bool,
    pub member_name: Option<String>,
}

/// Every account, or the one numbered `id`.
pub async fn users(db: &mut PgConnection, id: Option<i64>) -> sqlx::Result<Vec<User>> {
    let rows = sqlx::query!(
        r#"SELECT u.id, u.username, u.is_admin, u.is_active,
                  u.last_login_at AS "last_login_at: SqlTimestamp", m.name AS "member_name?",
                  EXISTS (SELECT 1 FROM two_factor t
                          WHERE t.user_id = u.id AND t.confirmed_at IS NOT NULL)
                      AS "has_two_factor!"
           FROM users u LEFT JOIN members m ON m.user_id = u.id
           WHERE $1::bigint IS NULL OR u.id = $1 ORDER BY lower(u.username)"#,
        id
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| User {
            id: row.id,
            username: row.username,
            is_admin: row.is_admin,
            is_active: row.is_active,
            last_login_at: row.last_login_at.map(SqlTimestamp::to_jiff),
            member_name: row.member_name,
            has_two_factor: row.has_two_factor,
        })
        .collect())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserInput {
    pub username: String,
    pub is_admin: bool,
    pub is_active: bool,
}

pub async fn add_user(
    db: &mut PgConnection,
    input: &UserInput,
    password_hash: &str,
) -> sqlx::Result<i64> {
    sqlx::query_scalar!(
        "INSERT INTO users (username, password_hash, is_admin, is_active)
         VALUES ($1, $2, $3, $4) RETURNING id",
        input.username,
        password_hash,
        input.is_admin,
        input.is_active,
    )
    .fetch_one(db)
    .await
}

/// A new password ends the open sessions of the account.
pub async fn update_user(
    db: &mut PgConnection,
    id: i64,
    input: &UserInput,
    password_hash: Option<&str>,
) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE users SET username = $2, is_admin = $3, is_active = $4,
             password_hash = COALESCE($5, password_hash),
             session_version = session_version + CASE WHEN $5::text IS NULL THEN 0 ELSE 1 END
         WHERE id = $1",
        id,
        input.username,
        input.is_admin,
        input.is_active,
        password_hash,
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Two administrators cannot each remove the rights of the other at the same moment.
pub async fn lock_users(db: &mut PgConnection) -> sqlx::Result<()> {
    sqlx::query!("LOCK TABLE users IN SHARE ROW EXCLUSIVE MODE")
        .execute(db)
        .await?;
    Ok(())
}

/// Whether somebody can still open the administration if the account `id` cannot.
pub async fn has_other_admin(db: &mut PgConnection, id: i64) -> sqlx::Result<bool> {
    sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM users WHERE is_admin AND is_active AND id <> $1) AS "exists!""#,
        id
    )
    .fetch_one(db)
    .await
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberRow {
    pub id: i64,
    /// None for the shared member.
    pub name: Option<String>,
    pub user_id: Option<i64>,
    pub username: Option<String>,
    pub sort_order: i32,
}

pub async fn members(db: &mut PgConnection, id: Option<i64>) -> sqlx::Result<Vec<MemberRow>> {
    sqlx::query_as!(
        MemberRow,
        r#"SELECT m.id, m.name, m.user_id, u.username AS "username?", m.sort_order
           FROM members m LEFT JOIN users u ON u.id = m.user_id
           WHERE $1::bigint IS NULL OR m.id = $1 ORDER BY m.sort_order, m.name"#,
        id
    )
    .fetch_all(db)
    .await
}

pub async fn add_member(
    db: &mut PgConnection,
    name: &str,
    user_id: Option<i64>,
    sort_order: i32,
) -> sqlx::Result<i64> {
    sqlx::query_scalar!(
        "INSERT INTO members (kind, name, user_id, sort_order)
         VALUES ('partner', $1, $2, $3) RETURNING id",
        name,
        user_id,
        sort_order,
    )
    .fetch_one(db)
    .await
}

/// `name` is None for the shared member, which has neither a name nor an account.
pub async fn update_member(
    db: &mut PgConnection,
    id: i64,
    name: Option<&str>,
    user_id: Option<i64>,
    sort_order: i32,
) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE members SET name = $2, user_id = $3, sort_order = $4 WHERE id = $1",
        id,
        name,
        user_id,
        sort_order,
    )
    .execute(db)
    .await?;
    Ok(())
}

/// The shared member always stays.
pub async fn delete_member(db: &mut PgConnection, id: i64) -> sqlx::Result<()> {
    sqlx::query!("DELETE FROM members WHERE id = $1 AND kind = 'partner'", id)
        .execute(db)
        .await?;
    Ok(())
}
