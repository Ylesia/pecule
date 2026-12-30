#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)]
//! A browser reduced to what the tests need: cookies, pages, forms.

use std::{collections::BTreeMap, net::SocketAddr};

use axum::{
    Router,
    body::Body,
    extract::ConnectInfo,
    http::{HeaderMap, Method, Request, StatusCode, header},
};
use http_body_util::BodyExt;
use pecule::{
    config::Config,
    db,
    i18n::Lang,
    modules::ModuleSwitches,
    state::AppState,
    web::{self, RouteSet},
};
use sqlx::PgPool;
use tower::ServiceExt;

pub const SECRET: &str = "0123456789abcdef0123456789abcdef-tests";
pub const PASSWORD_1: &str = "first long password";
pub const PASSWORD_2: &str = "second long password";
pub const ALL_ON: ModuleSwitches = ModuleSwitches {
    rental: true,
    income_tax: true,
    loan: true,
};

pub fn config(extra: &[(&str, &str)]) -> Config {
    Config::from_lookup(|name| {
        extra
            .iter()
            .chain(&[("PECULE_ENV", "dev"), ("PECULE_SECRET_KEY", SECRET)])
            .find(|(key, _)| *key == name)
            .map(|(_, value)| (*value).to_owned())
    })
    .unwrap()
}

pub struct Site {
    pub app: Router,
    pub db: PgPool,
}

pub struct Answer {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: String,
    /// The same, for what is not a text.
    pub bytes: Vec<u8>,
}

impl Answer {
    pub fn location(&self) -> &str {
        self.headers
            .get(header::LOCATION)
            .map_or("", |value| value.to_str().unwrap())
    }
}

impl Site {
    /// Site without any account, as after an installation.
    pub fn empty(db: PgPool) -> Self {
        Self::with(db, &[], web::all_routes())
    }

    pub fn with(db: PgPool, extra: &[(&str, &str)], routes: RouteSet) -> Self {
        let state = AppState::new(config(extra), db.clone());
        Self {
            app: web::app(state, routes).unwrap(),
            db,
        }
    }

    /// The same site, where it is always 21 July 2026, noon in Paris.
    pub async fn in_july_2026(db: PgPool) -> Self {
        let mut state = AppState::new(config(&[]), db.clone());
        state.fixed_now = Some("2026-07-21T12:00:00+02:00".parse().unwrap());
        let app = web::app(state, web::all_routes()).unwrap();
        let site = Self { app, db };
        site.create_household().await;
        site
    }

    /// Runs a query that gives one number.
    pub async fn number(&self, sql: &str) -> i64 {
        sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
            .fetch_one(&self.db)
            .await
            .unwrap()
    }

    /// Runs a query that gives one text.
    pub async fn text(&self, sql: &str) -> String {
        sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
            .fetch_one(&self.db)
            .await
            .unwrap()
    }

    pub async fn category(&self, name: &str) -> String {
        let sql = format!("SELECT id FROM categories WHERE name = '{name}'");
        self.number(&sql).await.to_string()
    }

    /// Adds a confirmed entry for Partner1, or for the member given after "@": "Rent@Shared".
    pub async fn entry(&self, category: &str, month: &str, amount: &str) -> i64 {
        let (category, member) = category.split_once('@').unwrap_or((category, "Partner1"));
        let sql = format!(
            "INSERT INTO budget_entries (month, status, source, category_id, amount, member_id) \
             SELECT '{month}-01', 'actual', 'manual', c.id, {amount}, m.id \
             FROM categories c, members m \
             WHERE c.name = '{category}' AND COALESCE(m.name, 'Shared') = '{member}' RETURNING id"
        );
        self.number(&sql).await
    }

    /// Adds a recurring entry for Partner1.
    pub async fn recurring(
        &self,
        category: &str,
        start: &str,
        frequency: &str,
        amount: &str,
    ) -> i64 {
        let sql = format!(
            "INSERT INTO recurring_entries \
                 (category_id, amount, member_id, note, frequency, start_month) \
             SELECT c.id, {amount}, m.id, 'Invented', '{frequency}', '{start}-01' \
             FROM categories c, members m \
             WHERE c.name = '{category}' AND m.name = 'Partner1' RETURNING id"
        );
        self.number(&sql).await
    }

    /// Adds a subscription, with its recurring entry.
    pub async fn subscription(
        &self,
        name: &str,
        start: &str,
        day: u8,
        frequency: &str,
        amount: &str,
    ) -> i64 {
        let recurring = self
            .recurring("Subscriptions", start, frequency, amount)
            .await;
        let sql = format!(
            "INSERT INTO subscriptions (recurring_entry_id, name, day_of_month) \
             VALUES ({recurring}, '{name}', {day}) RETURNING id"
        );
        self.number(&sql).await
    }

    /// Site with its household: "partner1" is an administrator, "partner2" is not.
    pub async fn ready(db: PgPool) -> Self {
        let site = Self::empty(db);
        site.create_household().await;
        site
    }

    pub async fn create_household(&self) {
        let passwords = pecule::auth::PasswordHashing::default();
        let mut partners = Vec::new();
        for (number, password) in [(1, PASSWORD_1), (2, PASSWORD_2)] {
            partners.push(db::setup::NewPartner {
                name: format!("Partner{number}"),
                username: format!("partner{number}"),
                password_hash: passwords.hash(password.to_owned()).await.unwrap(),
                is_admin: number == 1,
            });
        }
        let partners = partners.try_into().unwrap_or_else(|_| panic!());
        assert!(
            db::setup::create_household(&self.db, Lang::En, ALL_ON, &partners)
                .await
                .unwrap()
        );
    }

    pub fn browser(&self) -> Browser {
        Browser {
            app: self.app.clone(),
            cookies: BTreeMap::new(),
            address: "198.51.100.10".to_owned(),
        }
    }

    pub async fn logged_in(&self, number: u8) -> Browser {
        let mut browser = self.browser();
        let password = if number == 1 { PASSWORD_1 } else { PASSWORD_2 };
        let answer = browser.login(&format!("partner{number}"), password).await;
        assert_eq!(answer.status, StatusCode::SEE_OTHER, "{}", answer.body);
        browser
    }
}

pub struct Browser {
    app: Router,
    pub cookies: BTreeMap<String, String>,
    pub address: String,
}

impl Browser {
    pub async fn send(
        &mut self,
        method: Method,
        path: &str,
        headers: &[(&str, &str)],
        body: String,
    ) -> Answer {
        self.send_bytes(method, path, headers, body.into_bytes())
            .await
    }

    pub async fn send_bytes(
        &mut self,
        method: Method,
        path: &str,
        headers: &[(&str, &str)],
        body: Vec<u8>,
    ) -> Answer {
        let cookies: Vec<_> = self
            .cookies
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect();
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, "localhost:8000");
        if !cookies.is_empty() {
            request = request.header(header::COOKIE, cookies.join("; "));
        }
        for (name, value) in headers {
            // A header given by the test replaces the usual one.
            if let Some(all) = request.headers_mut() {
                all.remove(*name);
            }
            request = request.header(*name, *value);
        }
        let mut request = request.body(Body::from(body)).unwrap();
        let peer: SocketAddr = format!("{}:40000", self.address).parse().unwrap();
        request.extensions_mut().insert(ConnectInfo(peer));
        let response = self.app.clone().oneshot(request).await.unwrap();
        let (parts, body) = response.into_parts();
        for cookie in parts.headers.get_all(header::SET_COOKIE) {
            let cookie = cookie.to_str().unwrap();
            let (name, value) = cookie.split(';').next().unwrap().split_once('=').unwrap();
            if value.is_empty() || cookie.contains("Max-Age=0") {
                self.cookies.remove(name);
            } else {
                self.cookies.insert(name.to_owned(), value.to_owned());
            }
        }
        let body = body.collect().await.unwrap().to_bytes();
        Answer {
            status: parts.status,
            headers: parts.headers,
            body: String::from_utf8_lossy(&body).into_owned(),
            bytes: body.to_vec(),
        }
    }

    pub async fn get(&mut self, path: &str) -> Answer {
        self.send(Method::GET, path, &[], String::new()).await
    }

    /// Posts a form exactly as given.
    pub async fn post_raw(&mut self, path: &str, fields: &[(&str, &str)]) -> Answer {
        let kind = ("content-type", "application/x-www-form-urlencoded");
        self.send(Method::POST, path, &[kind], encode(fields)).await
    }

    /// Token of the form shown by the page `path`.
    pub async fn token(&mut self, path: &str) -> String {
        let body = self.get(path).await.body;
        let marker = "name=\"csrf_token\" value=\"";
        let start = body.find(marker).expect("no token in the page") + marker.len();
        body[start..].split('"').next().unwrap().to_owned()
    }

    /// Opens the page `path`, then sends its form.
    pub async fn post(&mut self, path: &str, fields: &[(&str, &str)]) -> Answer {
        let token = self.token(path).await;
        let mut all = vec![("csrf_token", token.as_str())];
        all.extend(fields);
        self.post_raw(path, &all).await
    }

    /// Opens `page`, then sends one of its forms to `path`.
    pub async fn post_from(&mut self, page: &str, path: &str, fields: &[(&str, &str)]) -> Answer {
        let token = self.token(page).await;
        let mut all = vec![("csrf_token", token.as_str())];
        all.extend(fields);
        self.post_raw(path, &all).await
    }

    /// Posts a form as HTMX does. `page` gives the token.
    pub async fn htmx(&mut self, page: &str, path: &str, fields: &[(&str, &str)]) -> Answer {
        let token = self.token(page).await;
        let headers = [
            ("content-type", "application/x-www-form-urlencoded"),
            ("x-csrf-token", &token),
            ("hx-request", "true"),
        ];
        self.send(Method::POST, path, &headers, encode(fields))
            .await
    }

    pub async fn login(&mut self, username: &str, password: &str) -> Answer {
        self.post("/login", &[("username", username), ("password", password)])
            .await
    }

    pub async fn logout(&mut self) -> Answer {
        let token = self.token("/").await;
        self.post_raw("/logout", &[("csrf_token", &token)]).await
    }
}

/// The text of a page, without its tags, on one line.
pub fn plain(html: &str) -> String {
    let mut text = String::new();
    for part in html.split('<') {
        text.push_str(part.split_once('>').map_or(part, |(_, after)| after));
        text.push(' ');
    }
    let text = text
        .replace("&#39;", "'")
        .replace("&#38;", "&")
        .replace("&#34;", "\"");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn encode(fields: &[(&str, &str)]) -> String {
    let escape = |text: &str| -> String {
        text.bytes()
            .map(|byte| match byte {
                b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' => char::from(byte).to_string(),
                _ => format!("%{byte:02X}"),
            })
            .collect()
    };
    fields
        .iter()
        .map(|(name, value)| format!("{}={}", escape(name), escape(value)))
        .collect::<Vec<_>>()
        .join("&")
}
