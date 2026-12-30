use sqlx::PgExecutor;

use crate::{i18n::Lang, modules::ModuleSwitches};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    pub lang: Lang,
    pub modules: ModuleSwitches,
    pub setup_done: bool,
}

/// Read on every request, so a change by an admin applies at once, for everybody.
pub async fn load(db: impl PgExecutor<'_>) -> sqlx::Result<Settings> {
    let row = sqlx::query!(
        "SELECT language, rental_enabled, income_tax_enabled, loan_enabled, setup_done FROM settings"
    )
    .fetch_one(db)
    .await?;
    Ok(Settings {
        lang: Lang::from_code(&row.language).unwrap_or_default(),
        modules: ModuleSwitches {
            rental: row.rental_enabled,
            income_tax: row.income_tax_enabled,
            loan: row.loan_enabled,
        },
        setup_done: row.setup_done,
    })
}

pub async fn save(
    db: impl PgExecutor<'_>,
    lang: Lang,
    modules: ModuleSwitches,
) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE settings SET language = $1, rental_enabled = $2, income_tax_enabled = $3, \
         loan_enabled = $4, updated_at = now()",
        lang.code(),
        modules.rental,
        modules.income_tax,
        modules.loan,
    )
    .execute(db)
    .await?;
    Ok(())
}
