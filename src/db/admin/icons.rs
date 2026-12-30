//! Icons chosen for the accounts, the assets and the subscriptions.

use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool};

use crate::{
    config::hex,
    domain::icons::{IconChoice, Pictogram},
};

/// What has an icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    Account(i64),
    Asset(i64),
    Subscription(i64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogoChange {
    Keep,
    Remove,
    /// A picture already checked and drawn again.
    Replace(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IconInput {
    pub choice: IconChoice,
    pub pictogram: Option<Pictogram>,
    pub logo: LogoChange,
}

/// Content of a logo, a PNG picture.
pub async fn logo(db: &PgPool, hash: &str) -> sqlx::Result<Option<Vec<u8>>> {
    sqlx::query_scalar!("SELECT content FROM logos WHERE hash = $1", hash)
        .fetch_optional(db)
        .await
}

pub async fn save(db: &mut PgConnection, owner: Owner, input: &IconInput) -> sqlx::Result<()> {
    let (choice, pictogram) = (input.choice, input.pictogram);
    match owner {
        Owner::Account(id) => {
            sqlx::query!(
                "UPDATE accounts SET icon_choice = $2, pictogram = $3 WHERE id = $1",
                id,
                choice as IconChoice,
                pictogram as Option<Pictogram>,
            )
            .execute(&mut *db)
            .await?
        }
        Owner::Asset(id) => {
            sqlx::query!(
                "UPDATE assets SET icon_choice = $2, pictogram = $3 WHERE id = $1",
                id,
                choice as IconChoice,
                pictogram as Option<Pictogram>,
            )
            .execute(&mut *db)
            .await?
        }
        Owner::Subscription(id) => {
            sqlx::query!(
                "UPDATE subscriptions SET icon_choice = $2, pictogram = $3 WHERE id = $1",
                id,
                choice as IconChoice,
                pictogram as Option<Pictogram>,
            )
            .execute(&mut *db)
            .await?
        }
    };
    let content = match &input.logo {
        LogoChange::Keep => return Ok(()),
        LogoChange::Remove => None,
        LogoChange::Replace(content) => Some(content),
    };
    lock_logos(db).await?;
    let hash = match content {
        Some(content) => Some(add_logo(db, content).await?),
        None => None,
    };
    match owner {
        Owner::Account(id) => {
            sqlx::query!("UPDATE accounts SET logo_hash = $2 WHERE id = $1", id, hash)
                .execute(&mut *db)
                .await?
        }
        Owner::Asset(id) => {
            sqlx::query!("UPDATE assets SET logo_hash = $2 WHERE id = $1", id, hash)
                .execute(&mut *db)
                .await?
        }
        Owner::Subscription(id) => {
            sqlx::query!(
                "UPDATE subscriptions SET logo_hash = $2 WHERE id = $1",
                id,
                hash
            )
            .execute(&mut *db)
            .await?
        }
    };
    delete_unused_logos(db).await
}

/// One change at a time: a logo is not deleted while another row starts to use it.
async fn lock_logos(db: &mut PgConnection) -> sqlx::Result<()> {
    sqlx::query!("LOCK TABLE logos IN SHARE ROW EXCLUSIVE MODE")
        .execute(db)
        .await?;
    Ok(())
}

/// The same picture on two rows is stored once.
async fn add_logo(db: &mut PgConnection, content: &[u8]) -> sqlx::Result<String> {
    let hash = hex(&Sha256::digest(content));
    sqlx::query!(
        "INSERT INTO logos (hash, content) VALUES ($1, $2) ON CONFLICT DO NOTHING",
        hash,
        content,
    )
    .execute(db)
    .await?;
    Ok(hash)
}

/// Deletes the pictures that no row uses any more.
pub async fn delete_unused_logos(db: &mut PgConnection) -> sqlx::Result<()> {
    lock_logos(db).await?;
    sqlx::query!(
        "DELETE FROM logos l
         WHERE NOT EXISTS (SELECT 1 FROM accounts WHERE logo_hash = l.hash)
           AND NOT EXISTS (SELECT 1 FROM assets WHERE logo_hash = l.hash)
           AND NOT EXISTS (SELECT 1 FROM subscriptions WHERE logo_hash = l.hash)"
    )
    .execute(db)
    .await?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefaultIcon {
    /// "asset.etf" or "account.pea".
    pub kind: String,
    pub pictogram: Pictogram,
}

pub async fn defaults(db: &mut PgConnection) -> sqlx::Result<Vec<DefaultIcon>> {
    sqlx::query_as!(
        DefaultIcon,
        r#"SELECT kind, pictogram AS "pictogram: Pictogram" FROM default_icons ORDER BY kind"#
    )
    .fetch_all(db)
    .await
}

pub async fn save_default(
    db: &mut PgConnection,
    kind: &str,
    pictogram: Pictogram,
) -> sqlx::Result<()> {
    sqlx::query!(
        "UPDATE default_icons SET pictogram = $2 WHERE kind = $1",
        kind,
        pictogram as Pictogram,
    )
    .execute(db)
    .await?;
    Ok(())
}
