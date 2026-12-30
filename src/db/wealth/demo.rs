//! Invented data, to try the application without typing any.

use sqlx::PgPool;

/// False when there is already an account or an asset: nothing is added then.
pub async fn add(db: &PgPool) -> sqlx::Result<bool> {
    let mut tx = db.begin().await?;
    let is_used = sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM accounts) OR EXISTS (SELECT 1 FROM assets) AS "is_used!""#
    )
    .fetch_one(&mut *tx)
    .await?;
    if is_used {
        return Ok(false);
    }
    sqlx::raw_sql(include_str!("demo.sql"))
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(true)
}
