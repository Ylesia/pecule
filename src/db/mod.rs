//! Database access. Every query is checked against the schema when the program is compiled.

pub mod admin;
pub mod agent;
pub mod budget;
pub mod login_attempts;
pub mod members;
pub mod scenarios;
pub mod settings;
pub mod setup;
pub mod tax_parameters;
pub mod two_factor;
pub mod users;
pub mod wealth;

use std::time::Duration;

use sqlx::{PgPool, migrate::Migrator, postgres::PgPoolOptions};

pub static MIGRATIONS: Migrator = sqlx::migrate!();

pub async fn connect(url: &str) -> sqlx::Result<PgPool> {
    PgPoolOptions::new()
        .max_connections(10)
        .acquire_timeout(Duration::from_secs(10))
        .connect(url)
        .await
}
