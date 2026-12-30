use sqlx::PgPool;

use super::budget::categories;
use crate::{i18n::Lang, modules::ModuleSwitches};

pub struct NewPartner {
    pub name: String,
    pub username: String,
    pub password_hash: String,
    pub is_admin: bool,
}

/// Creates the household. Returns false, and changes nothing, when it already exists.
pub async fn create_household(
    db: &PgPool,
    lang: Lang,
    modules: ModuleSwitches,
    partners: &[NewPartner; 2],
) -> sqlx::Result<bool> {
    let mut tx = db.begin().await?;
    // The row stays locked until the end: of two setups sent together, the second changes no row.
    let opened = sqlx::query!(
        "UPDATE settings SET language = $1, rental_enabled = $2, income_tax_enabled = $3, \
         loan_enabled = $4, setup_done = TRUE, updated_at = now() WHERE NOT setup_done",
        lang.code(),
        modules.rental,
        modules.income_tax,
        modules.loan,
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if opened == 0 {
        return Ok(false);
    }
    for (order, partner) in (1_i32..).zip(partners) {
        let user_id = sqlx::query_scalar!(
            "INSERT INTO users (username, password_hash, is_admin) VALUES ($1, $2, $3) RETURNING id",
            partner.username,
            partner.password_hash,
            partner.is_admin,
        )
        .fetch_one(&mut *tx)
        .await?;
        sqlx::query!(
            "INSERT INTO members (kind, name, user_id, sort_order) VALUES ('partner', $1, $2, $3)",
            partner.name,
            user_id,
            order,
        )
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query!("INSERT INTO members (kind, sort_order) VALUES ('shared', 3)")
        .execute(&mut *tx)
        .await?;
    categories::add_starters(&mut tx, lang).await?;
    tx.commit().await?;
    Ok(true)
}
