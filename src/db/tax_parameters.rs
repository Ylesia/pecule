use std::collections::BTreeMap;

use sqlx::PgExecutor;

use crate::domain::tax_parameters::{TaxParameter, YearValues};

/// All the years, as stored. A key that this version does not know is left out.
pub async fn load(db: impl PgExecutor<'_>) -> sqlx::Result<BTreeMap<i32, YearValues>> {
    let rows = sqlx::query!("SELECT year, key, value FROM tax_parameters")
        .fetch_all(db)
        .await?;
    let mut years: BTreeMap<i32, YearValues> = BTreeMap::new();
    for row in rows {
        match TaxParameter::from_key(&row.key) {
            Some(parameter) => {
                years
                    .entry(row.year.into())
                    .or_default()
                    .insert(parameter, row.value);
            }
            None => tracing::warn!(key = row.key, "unknown tax parameter"),
        }
    }
    Ok(years)
}

/// Years with income tax brackets, latest first, and whether they are an estimate.
pub async fn income_tax_years(db: impl PgExecutor<'_>) -> sqlx::Result<Vec<(i32, bool)>> {
    let rows = sqlx::query!(
        "SELECT year, is_estimate FROM tax_parameters WHERE key = $1 ORDER BY year DESC",
        TaxParameter::IncomeTaxThreshold11.key(),
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| (row.year.into(), row.is_estimate))
        .collect())
}
