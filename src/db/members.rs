use sqlx::{PgExecutor, PgPool};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub id: i64,
    /// None for the shared member.
    pub name: Option<String>,
}

pub async fn all(db: impl PgExecutor<'_>) -> sqlx::Result<Vec<Member>> {
    sqlx::query_as!(
        Member,
        "SELECT id, name FROM members ORDER BY sort_order, name"
    )
    .fetch_all(db)
    .await
}

/// Member linked to an account. An administrator can have none.
pub async fn of_user(db: &PgPool, user_id: i64) -> sqlx::Result<Option<i64>> {
    sqlx::query_scalar!("SELECT id FROM members WHERE user_id = $1", user_id)
        .fetch_optional(db)
        .await
}

/// A member as the agents see it: the accounts themselves are not theirs to read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedMember {
    pub id: i64,
    pub name: Option<String>,
    pub sort_order: i32,
    pub has_account: bool,
}

pub async fn listed(db: &PgPool) -> sqlx::Result<Vec<ListedMember>> {
    sqlx::query_as!(
        ListedMember,
        r#"SELECT id, name, sort_order, user_id IS NOT NULL AS "has_account!"
           FROM members ORDER BY sort_order, name"#
    )
    .fetch_all(db)
    .await
}
