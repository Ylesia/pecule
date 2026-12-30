//! Values fixed by the law, one per year.

use std::cmp::Reverse;

use rust_decimal::Decimal;
use sqlx::{PgConnection, PgPool};

use crate::domain::tax_parameters::TaxParameter;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParameterRow {
    pub year: i16,
    pub parameter: TaxParameter,
    pub value: Decimal,
    /// Law, article or web page.
    pub source: String,
    pub is_estimate: bool,
}

/// Those of a year, or the one named `parameter`.
pub async fn of_year(
    db: &mut PgConnection,
    year: i16,
    parameter: Option<TaxParameter>,
) -> sqlx::Result<Vec<ParameterRow>> {
    select(db, Some(year), parameter).await
}

/// Latest year first.
pub async fn all(db: &mut PgConnection) -> sqlx::Result<Vec<ParameterRow>> {
    select(db, None, None).await
}

/// A key that this version does not know is left out.
async fn select(
    db: &mut PgConnection,
    year: Option<i16>,
    parameter: Option<TaxParameter>,
) -> sqlx::Result<Vec<ParameterRow>> {
    let rows = sqlx::query!(
        "SELECT year, key, value, source, is_estimate FROM tax_parameters
         WHERE ($1::smallint IS NULL OR year = $1) AND ($2::text IS NULL OR key = $2)",
        year,
        parameter.map(TaxParameter::key),
    )
    .fetch_all(db)
    .await?;
    let mut rows: Vec<_> = rows
        .into_iter()
        .filter_map(|row| {
            Some(ParameterRow {
                year: row.year,
                parameter: TaxParameter::from_key(&row.key)?,
                value: row.value,
                source: row.source,
                is_estimate: row.is_estimate,
            })
        })
        .collect();
    rows.sort_by_key(|row| (Reverse(row.year), row.parameter));
    Ok(rows)
}

/// Latest first.
pub async fn years(db: &PgPool) -> sqlx::Result<Vec<i16>> {
    sqlx::query_scalar!("SELECT DISTINCT year FROM tax_parameters ORDER BY year DESC")
        .fetch_all(db)
        .await
}

pub async fn add(db: &mut PgConnection, row: &ParameterRow) -> sqlx::Result<()> {
    sqlx::query!(
        "INSERT INTO tax_parameters (year, key, value, source, is_estimate)
         VALUES ($1, $2, $3, $4, $5)",
        row.year,
        row.parameter.key(),
        row.value,
        row.source,
        row.is_estimate,
    )
    .execute(db)
    .await?;
    Ok(())
}

pub async fn update(db: &mut PgConnection, row: &ParameterRow) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE tax_parameters SET value = $3, source = $4, is_estimate = $5, updated_at = now()
         WHERE year = $1 AND key = $2",
        row.year,
        row.parameter.key(),
        row.value,
        row.source,
        row.is_estimate,
    )
    .execute(db)
    .await?;
    Ok(())
}

pub async fn delete(db: &mut PgConnection, year: i16, parameter: TaxParameter) -> sqlx::Result<()> {
    sqlx::query!(
        "DELETE FROM tax_parameters WHERE year = $1 AND key = $2",
        year,
        parameter.key(),
    )
    .execute(db)
    .await?;
    Ok(())
}

/// Copies these parameters to the next year, as estimates. What is already there stays as it is.
/// Gives the number of parameters copied.
pub async fn copy_to_next_year(
    db: &mut PgConnection,
    year: i16,
    parameters: &[TaxParameter],
) -> sqlx::Result<u64> {
    let keys: Vec<String> = parameters.iter().map(|key| key.key().to_owned()).collect();
    let copied = sqlx::query!(
        "INSERT INTO tax_parameters (year, key, value, source, is_estimate)
         SELECT (year + 1)::smallint, key, value, source, TRUE FROM tax_parameters
         WHERE year = $1 AND key = ANY($2) ON CONFLICT DO NOTHING",
        year,
        &keys,
    )
    .execute(db)
    .await?;
    Ok(copied.rows_affected())
}
