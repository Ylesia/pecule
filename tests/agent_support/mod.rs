#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)]
//! An agent: the real server, on a connection with the restricted database role.

use axum::{
    Router,
    body::Body,
    http::{Method, Request, StatusCode, header},
};
use http_body_util::BodyExt;
use pecule::{
    agent::{
        role,
        server::{AgentState, app},
        tokens::NewToken,
    },
    config::AgentConfig,
    db::agent::{TokenInput, add_token},
};
use serde_json::{Value, json};
use sqlx::{AssertSqlSafe, PgPool, postgres::PgPoolOptions};
use tower::ServiceExt;

use crate::common::{ALL_ON, Site};

pub const DB_PASSWORD: &str = "invented-password-of-the-agents";

pub struct Agent {
    pub site: Site,
    pub app: Router,
    /// Connections with the restricted role.
    pub db: PgPool,
    pub role: String,
    pub token: String,
    pub token_id: i64,
}

/// A role is common to all the databases of the server: each test has its own, never that of dev.
pub async fn role_of(db: &PgPool) -> String {
    let id: i64 = sqlx::query_scalar(
        "SELECT oid::bigint FROM pg_database WHERE datname = current_database()",
    )
    .fetch_one(db)
    .await
    .unwrap();
    format!("pecule_agent_test_{id}")
}

pub async fn pool(db: &PgPool, role: &str, password: &str) -> sqlx::Result<PgPool> {
    let options = db.connect_options().as_ref().clone();
    let options = options.username(role).password(password);
    PgPoolOptions::new()
        .max_connections(16)
        .connect_with(options)
        .await
}

impl Agent {
    /// It is always 21 July 2026, noon in Paris.
    pub async fn new(db: PgPool) -> Self {
        // The reason of an internal error is only in the log.
        let _ = tracing_subscriber::fmt().with_test_writer().try_init();
        let site = Site::in_july_2026(db).await;
        let role = role_of(&site.db).await;
        role::apply(&site.db, DB_PASSWORD, &role).await.unwrap();
        let db = pool(&site.db, &role, DB_PASSWORD).await.unwrap();
        role::check_rights(&db).await.unwrap();

        let config = AgentConfig::from_lookup(|name| {
            (name == "AGENT_ALLOWED_HOSTS").then(|| "localhost".to_owned())
        });
        let mut state = AgentState::new(config.unwrap(), db.clone());
        state.fixed_now = Some("2026-07-21T12:00:00+02:00".parse().unwrap());
        let (token_id, token) = add(&site.db, "Assistant", true, true).await;
        Self {
            app: app(state),
            site,
            db,
            role,
            token,
            token_id,
        }
    }

    /// To call last: a role outlives the database of a test.
    pub async fn close(self) {
        self.db.close().await;
        for command in ["DROP OWNED BY", "DROP ROLE"] {
            self.run(&format!("{command} {}", self.role)).await;
        }
    }

    pub async fn run(&self, sql: &str) {
        sqlx::query(AssertSqlSafe(sql))
            .execute(&self.site.db)
            .await
            .unwrap();
    }

    pub async fn send(
        &self,
        method: Method,
        path: &str,
        headers: &[(&str, &str)],
        body: String,
    ) -> (StatusCode, axum::http::HeaderMap, String) {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ACCEPT, "application/json, text/event-stream");
        if !headers.iter().any(|(name, _)| *name == "host") {
            request = request.header(header::HOST, "localhost:8001");
        }
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let request = request.body(Body::from(body)).unwrap();
        let answer = self.app.clone().oneshot(request).await.unwrap();
        let (parts, body) = answer.into_parts();
        let body = body.collect().await.unwrap().to_bytes();
        let body = String::from_utf8(body.to_vec()).unwrap();
        (parts.status, parts.headers, body)
    }

    /// One message of the protocol, with the token `token`.
    pub async fn ask(&self, token: &str, method: &str, params: Value) -> Value {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let headers = [
            ("authorization", format!("Bearer {token}")),
            ("mcp-protocol-version", "2025-11-25".to_owned()),
        ];
        let headers = headers
            .each_ref()
            .map(|(name, value)| (*name, value.as_str()));
        let (status, _, body) = self
            .send(Method::POST, "/mcp", &headers, body.to_string())
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        serde_json::from_str(&body).unwrap()
    }

    /// The text of the answer, and whether the tool succeeded.
    pub async fn try_call(&self, token: &str, tool: &str, arguments: Value) -> (String, bool) {
        let params = json!({"name": tool, "arguments": arguments});
        let answer = self.ask(token, "tools/call", params).await;
        let result = &answer["result"];
        let text = result["content"][0]["text"].as_str();
        let text = text.unwrap_or_else(|| panic!("{tool}: {answer}"));
        (text.to_owned(), result["isError"] != json!(true))
    }

    pub async fn call(&self, tool: &str, arguments: Value) -> Value {
        let (text, succeeded) = self.try_call(&self.token, tool, arguments.clone()).await;
        assert!(succeeded, "{tool} {arguments}: {text}");
        serde_json::from_str(&text).unwrap()
    }

    /// The reason of a refusal.
    pub async fn refused(&self, tool: &str, arguments: Value) -> String {
        let (text, succeeded) = self.try_call(&self.token, tool, arguments.clone()).await;
        assert!(!succeeded, "{tool} {arguments}: {text}");
        text
    }

    pub async fn set_language(&self, code: &str) {
        self.run(&format!("UPDATE settings SET language = '{code}'"))
            .await;
    }

    pub async fn set_modules(&self, is_on: bool) {
        assert_eq!(ALL_ON.fields().len(), 3);
        self.run(&format!(
            "UPDATE settings SET rental_enabled = {is_on}, income_tax_enabled = {is_on}, \
             loan_enabled = {is_on}"
        ))
        .await;
    }

    /// An example of everything that the tools read.
    pub async fn fill(&self) {
        let site = &self.site;
        site.entry("Salary", "2026-07", "2500").await;
        site.entry("Groceries@Shared", "2026-07", "412.35").await;
        site.entry("Groceries@Shared", "2026-06", "398.10").await;
        site.subscription("Music", "2026-01", 5, "monthly", "10.99")
            .await;
        for sql in [
            "INSERT INTO assets (name, kind, currency, asset_class, region, last_price,
                 last_price_at, last_price_source)
             VALUES ('World', 'etf', 'EUR', 'stocks', 'world', 50, '2026-07-21T09:00:00Z', 'manual')",
            "INSERT INTO accounts (name, kind, institution, owner_id, tracking_mode)
             SELECT 'My PEA', 'pea', 'Example Bank', id, 'holdings' FROM members
             WHERE name = 'Partner1'",
            "INSERT INTO accounts (name, kind, institution, owner_id, tracking_mode)
             SELECT 'Savings', 'savings_book', 'Example Bank', id, 'manual_balance' FROM members
             WHERE name IS NULL",
            "INSERT INTO holdings (account_id, asset_id, quantity, average_cost)
             SELECT a.id, s.id, 10, 40 FROM accounts a, assets s WHERE a.name = 'My PEA'",
            "INSERT INTO manual_balances (account_id, date, value)
             SELECT id, '2026-06-30', 1000 FROM accounts WHERE name = 'Savings'",
        ] {
            self.run(sql).await;
        }
    }
}

/// Adds a token: its number, and the token itself.
pub async fn add(
    db: &PgPool,
    name: &str,
    can_read_admin: bool,
    can_propose: bool,
) -> (i64, String) {
    let new = NewToken::generate();
    let input = TokenInput {
        name: name.to_owned(),
        is_active: true,
        expires_on: None,
        can_read_admin,
        can_propose,
    };
    let user: i64 = sqlx::query_scalar("SELECT id FROM users WHERE username = 'partner1'")
        .fetch_one(db)
        .await
        .unwrap();
    let mut db = db.acquire().await.unwrap();
    let id = add_token(&mut db, &input, (&new.hash, &new.prefix), user)
        .await
        .unwrap();
    (id, new.token)
}
