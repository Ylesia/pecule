//! PostgreSQL role of the agent server. Even with a mistake in the code of the agents,
//! PostgreSQL refuses to write in the data of the household.

use anyhow::ensure;
use base64::{Engine, prelude::BASE64_STANDARD};
use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};
use sqlx::{AssertSqlSafe, PgPool};

pub const ROLE: &str = "pecule_agent";
const MAX_CONNECTIONS: u32 = 20;
const LONGEST_QUERY: &str = "10s";
const SHORTEST_PASSWORD: usize = 24;
/// Number of rounds that PostgreSQL uses itself.
const ROUNDS: u32 = 4096;
/// First number of the lock: two containers that start together act one after the other.
const LOCK: i64 = 1011;

/// Read by the tools, and nothing more.
pub const READABLE: &[&str] = &[
    "accounts",
    "assets",
    "budget_entries",
    "categories",
    "category_groups",
    "contributions",
    "daily_prices",
    "default_icons",
    "exchange_rates",
    "holdings",
    "manual_balances",
    "members",
    "recurring_entries",
    "scenarios",
    "settings",
    "snapshots",
    "subscriptions",
    "tax_parameters",
];

/// Accounts, passwords, sessions and logs, and what the tools do not need. A test fails when a
/// table is in none of these lists.
pub const FORBIDDEN: &[&str] = &[
    "_sqlx_migrations",
    "admin_changes",
    "login_attempts",
    "login_log",
    "logos",
    "price_source_incidents",
    "price_update_runs",
    "prices",
    "recovery_codes",
    "sessions",
    "two_factor",
    "users",
];

/// Tables of the access itself.
pub const OWN: &[(&str, &str)] = &[
    ("agent_tokens", "SELECT"),
    ("agent_calls", "SELECT, INSERT"),
    ("agent_proposals", "SELECT, INSERT"),
];

/// Creates the role when it is missing, then gives it exactly the rights above. All or nothing:
/// after an error, the rights stay as they were.
pub async fn apply(db: &PgPool, password: &str, role: &str) -> anyhow::Result<()> {
    let is_safe = |text: &str| {
        let mut bytes = text.bytes();
        bytes.all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
    };
    ensure!(is_safe(role), "bad name of role");
    // It is also a part of the address of the database.
    ensure!(
        password.len() >= SHORTEST_PASSWORD && is_safe(password),
        "AGENT_DB_PASSWORD must have {SHORTEST_PASSWORD} letters and digits at least. \
         Create one with: openssl rand -hex 32"
    );
    // Hashed here: the password itself cannot end in the logs of PostgreSQL.
    let verifier = scram_verifier(password, &rand::random());

    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(LOCK)
        .execute(&mut *tx)
        .await?;
    let is_known: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = $1)")
            .bind(role)
            .fetch_one(&mut *tx)
            .await?;
    let mut commands = Vec::new();
    if !is_known {
        commands.push(format!("CREATE ROLE \"{role}\""));
    }
    commands.push(format!(
        "ALTER ROLE \"{role}\" WITH LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOINHERIT \
         NOREPLICATION NOBYPASSRLS CONNECTION LIMIT {MAX_CONNECTIONS} PASSWORD '{verifier}'"
    ));
    commands.push(format!(
        "ALTER ROLE \"{role}\" SET statement_timeout = '{LONGEST_QUERY}'"
    ));
    let memberships: Vec<String> = sqlx::query_scalar(
        "SELECT quote_ident(g.rolname) FROM pg_auth_members m JOIN pg_roles g ON g.oid = m.roleid
         JOIN pg_roles r ON r.oid = m.member WHERE r.rolname = $1",
    )
    .bind(role)
    .fetch_all(&mut *tx)
    .await?;
    let memberships = memberships.iter();
    commands.extend(memberships.map(|group| format!("REVOKE {group} FROM \"{role}\"")));
    for objects in ["TABLES", "SEQUENCES", "FUNCTIONS"] {
        commands.push(format!(
            "REVOKE ALL ON ALL {objects} IN SCHEMA public FROM \"{role}\""
        ));
    }
    commands.push(format!("REVOKE ALL ON SCHEMA public FROM \"{role}\""));
    commands.push(format!("GRANT USAGE ON SCHEMA public TO \"{role}\""));
    let readable = READABLE.iter().map(|table| (*table, "SELECT"));
    for (table, rights) in readable.chain(OWN.iter().copied()) {
        commands.push(format!("GRANT {rights} ON {table} TO \"{role}\""));
    }
    for command in commands {
        // Made of the constants above, of a checked name and of a hash.
        sqlx::raw_sql(AssertSqlSafe(command))
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Refuses to serve agents with a role that can do more than it should, such as the owner of
/// the database.
pub async fn check_rights(db: &PgPool) -> anyhow::Result<()> {
    let own: Vec<_> = OWN.iter().map(|(table, _)| (*table).to_owned()).collect();
    let forbidden: Vec<_> = FORBIDDEN.iter().map(|table| (*table).to_owned()).collect();
    let is_too_strong: bool = sqlx::query_scalar(
        "SELECT (SELECT rolsuper OR rolcreaterole OR rolcreatedb FROM pg_roles
                 WHERE rolname = current_user)
             OR EXISTS (
                 SELECT 1 FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
                 WHERE n.nspname = 'public' AND c.relkind IN ('r', 'p')
                   AND (has_table_privilege(c.oid, 'UPDATE') OR has_table_privilege(c.oid, 'DELETE')
                        OR has_table_privilege(c.oid, 'TRUNCATE')
                        OR (has_table_privilege(c.oid, 'INSERT') AND c.relname <> ALL ($1))
                        OR (has_table_privilege(c.oid, 'SELECT') AND c.relname = ANY ($2))))",
    )
    .bind(own)
    .bind(forbidden)
    .fetch_one(db)
    .await?;
    ensure!(
        !is_too_strong,
        "the role of the database can do more than the agents may: use {ROLE}"
    );
    Ok(())
}

fn hmac(key: &[u8], message: &[u8]) -> [u8; 32] {
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(key) else {
        unreachable!("HMAC accepts keys of any length")
    };
    mac.update(message);
    mac.finalize().into_bytes().into()
}

/// What PostgreSQL keeps of a password, as in RFC 5802 and RFC 7677.
fn scram_verifier(password: &str, salt: &[u8; 16]) -> String {
    // PBKDF2, for a single block.
    let mut round = hmac(
        password.as_bytes(),
        &[&salt[..], &1_u32.to_be_bytes()].concat(),
    );
    let mut salted = round;
    for _ in 1..ROUNDS {
        round = hmac(password.as_bytes(), &round);
        for (byte, other) in salted.iter_mut().zip(round) {
            *byte ^= other;
        }
    }
    let stored_key = Sha256::digest(hmac(&salted, b"Client Key"));
    let server_key = hmac(&salted, b"Server Key");
    let encode = |bytes: &[u8]| BASE64_STANDARD.encode(bytes);
    format!(
        "SCRAM-SHA-256${ROUNDS}:{}${}:{}",
        encode(salt),
        encode(&stored_key),
        encode(&server_key)
    )
}
