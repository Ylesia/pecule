//! Log of what the administrators do. It names the fields, never their values.

use jiff::Timestamp;
use jiff_sqlx::Timestamp as SqlTimestamp;
use sqlx::{PgConnection, PgPool};

use super::Part;
use crate::domain::coded::coded;

coded!(Action {
    Created = "created",
    Changed = "changed",
    Deleted = "deleted",
    /// A skipped budget entry is expected again.
    Restored = "restored",
    /// The daily prices of an asset are deleted.
    Reset = "reset",
    /// Tax parameters are copied to the next year.
    Copied = "copied",
    Unlocked = "unlocked",
    Exported = "exported",
    /// The proposal of an agent is applied.
    Approved = "approved",
});

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewChange<'a> {
    pub action: Action,
    /// Page of the administration: `admin.subject.<code>` in the language files.
    pub subject: &'a str,
    pub object_name: &'a str,
    pub fields: Vec<String>,
    pub row_count: Option<i32>,
}

impl<'a> NewChange<'a> {
    pub const fn new(action: Action, subject: &'a str, object_name: &'a str) -> Self {
        Self {
            action,
            subject,
            object_name,
            fields: Vec::new(),
            row_count: None,
        }
    }
}

/// In the transaction of the change itself: there is never one without the other.
pub async fn record(
    db: &mut PgConnection,
    user_id: i64,
    change: &NewChange<'_>,
) -> sqlx::Result<()> {
    sqlx::query!(
        "INSERT INTO admin_changes (user_id, action, subject, object_name, fields, row_count)
         VALUES ($1, $2, $3, $4, $5, $6)",
        user_id,
        change.action as Action,
        change.subject,
        change.object_name,
        &change.fields,
        change.row_count,
    )
    .execute(db)
    .await?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub changed_at: Timestamp,
    /// None when the account was deleted.
    pub username: Option<String>,
    pub action: Action,
    pub subject: String,
    pub object_name: String,
    pub fields: Vec<String>,
    pub row_count: Option<i32>,
}

/// Latest first. Empty filters mean "all".
pub async fn list(
    db: &PgPool,
    subject: &str,
    user_id: Option<i64>,
    part: Part,
) -> sqlx::Result<Vec<Change>> {
    let rows = sqlx::query!(
        r#"SELECT c.changed_at AS "changed_at: SqlTimestamp", u.username AS "username?",
                  c.action AS "action: Action", c.subject, c.object_name, c.fields, c.row_count
           FROM admin_changes c LEFT JOIN users u ON u.id = c.user_id
           WHERE ($1 = '' OR c.subject = $1) AND ($2::bigint IS NULL OR c.user_id = $2)
           ORDER BY c.changed_at DESC, c.id DESC LIMIT $3 OFFSET $4"#,
        subject,
        user_id,
        part.limit,
        part.offset,
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| Change {
            changed_at: row.changed_at.to_jiff(),
            username: row.username,
            action: row.action,
            subject: row.subject,
            object_name: row.object_name,
            fields: row.fields,
            row_count: row.row_count,
        })
        .collect())
}
