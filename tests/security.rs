#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use axum::http::{Method, StatusCode, header};
use common::{PASSWORD_1, Site, encode};
use pecule::web::{self, RouteSet};
use sqlx::PgPool;

const FORM: (&str, &str) = ("content-type", "application/x-www-form-urlencoded");

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_change_needs_a_valid_token(db: PgPool) {
    let site = Site::ready(db).await;
    let mut admin = site.logged_in(1).await;
    let mut other = site.logged_in(1).await;
    let good = admin.token("/admin").await;
    let of_another_session = other.token("/admin").await;
    let before_login = site.browser().token("/login").await;
    for route in web::all_routes().infos() {
        if !route.methods.contains(&Method::POST) || route.path == "/setup" {
            continue;
        }
        for token in ["", "0", &of_another_session, &before_login] {
            let answer = admin.post_raw(route.path, &[("csrf_token", token)]).await;
            assert_eq!(
                answer.status,
                StatusCode::FORBIDDEN,
                "{} {token:?}",
                route.path
            );
            assert!(answer.body.contains("Expired form"), "{}", route.path);
        }
    }
    // Right token, but sent from another site.
    let body = encode(&[("csrf_token", &good), ("language", "fr")]);
    for foreign in [
        ("sec-fetch-site", "cross-site"),
        ("origin", "https://evil.example"),
        ("origin", "null"),
    ] {
        let answer = admin
            .send(Method::POST, "/admin", &[FORM, foreign], body.clone())
            .await;
        assert_eq!(answer.status, StatusCode::FORBIDDEN, "{foreign:?}");
    }
    let same = ("origin", "http://localhost:8000");
    let answer = admin
        .send(Method::POST, "/admin", &[FORM, same], body)
        .await;
    assert_eq!(answer.status, StatusCode::SEE_OTHER);
    // The way HTMX sends it.
    let answer = admin
        .send(
            Method::POST,
            "/admin",
            &[FORM, ("x-csrf-token", &good)],
            encode(&[("language", "en")]),
        )
        .await;
    assert_eq!(answer.status, StatusCode::SEE_OTHER);
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn every_answer_has_the_security_headers(db: PgPool) {
    let site = Site::ready(db).await;
    let mut browser = site.logged_in(1).await;
    let style = {
        let body = browser.get("/").await.body;
        let end = body.find("css/app.css").unwrap() + "css/app.css".len();
        let start = body[..end].rfind("\"/static").unwrap() + 1;
        body[start..end].to_owned()
    };
    for path in [
        "/",
        "/login",
        "/admin",
        "/nowhere",
        "/health",
        "/manifest.webmanifest",
        &style,
    ] {
        let answer = browser.get(path).await;
        let value = |name: &str| {
            answer
                .headers
                .get(name)
                .map_or("", |value| value.to_str().unwrap())
                .to_owned()
        };
        let policy = value("content-security-policy");
        assert!(policy.contains("default-src 'none'"), "{path}");
        assert!(!policy.contains("unsafe"), "{path}");
        assert_eq!(value("x-content-type-options"), "nosniff", "{path}");
        assert_eq!(value("x-frame-options"), "DENY", "{path}");
        assert_eq!(value("referrer-policy"), "same-origin", "{path}");
        if path != style {
            assert_eq!(value("cache-control"), "no-store", "{path}");
        }
    }
    let answer = browser.get(&style).await;
    assert_eq!(answer.status, StatusCode::OK);
    assert_eq!(
        answer.headers[header::CONTENT_TYPE],
        "text/css; charset=utf-8"
    );
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn pages_hold_no_code_nor_style_that_the_policy_would_block(db: PgPool) {
    let site = Site::ready(db).await;
    let mut admin = site.logged_in(1).await;
    for route in web::all_routes().infos() {
        if route.plain || !route.methods.contains(&Method::GET) {
            continue;
        }
        let body = admin.get(route.path).await.body;
        for forbidden in [
            "<style",
            " style=",
            " onclick=",
            "javascript:",
            "http://",
            "//cdn",
        ] {
            let body = body.replace("http://www.w3.org/2000/svg", "");
            assert!(!body.contains(forbidden), "{} has {forbidden}", route.path);
        }
        // Files, and data for the charts: the browser never runs those.
        let is_allowed = |script: &str| {
            script.starts_with(" src=") || script.starts_with(" type=\"application/json\"")
        };
        assert!(
            body.split("<script").skip(1).all(is_allowed),
            "{}",
            route.path
        );
    }
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn another_host_name_is_refused(db: PgPool) {
    let extra = [("PECULE_ALLOWED_HOSTS", "pecule.example.com")];
    let site = Site::with(db, &extra, web::all_routes());
    site.create_household().await;
    let mut browser = site.browser();
    for (host, expected) in [
        ("pecule.example.com", StatusCode::OK),
        ("PECULE.example.com:8443", StatusCode::OK),
        ("127.0.0.1:8000", StatusCode::OK),
        ("evil.example", StatusCode::BAD_REQUEST),
        ("pecule.example.com.evil.example", StatusCode::BAD_REQUEST),
        ("", StatusCode::BAD_REQUEST),
    ] {
        let answer = browser
            .send(Method::GET, "/login", &[("host", host)], String::new())
            .await;
        assert_eq!(answer.status, expected, "{host}");
    }
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn errors_have_a_page_and_no_technical_detail(db: PgPool) {
    async fn broken() -> Result<(), web::AppError> {
        Err(anyhow::anyhow!("password=hunter2 in table users").into())
    }
    async fn panics() {
        panic!("password=hunter2");
    }
    let routes = web::all_routes().merge(
        RouteSet::pages()
            .get("/broken", broken)
            .get("/panics", panics),
    );
    let site = Site::with(db, &[], routes);
    site.create_household().await;
    let mut browser = site.logged_in(1).await;
    for (path, status, title) in [
        ("/nowhere", StatusCode::NOT_FOUND, "Page not found"),
        (
            "/static/x/nothing.css",
            StatusCode::NOT_FOUND,
            "Page not found",
        ),
        (
            "/broken",
            StatusCode::INTERNAL_SERVER_ERROR,
            "ran into a problem",
        ),
        (
            "/panics",
            StatusCode::INTERNAL_SERVER_ERROR,
            "ran into a problem",
        ),
    ] {
        let answer = browser.get(path).await;
        assert_eq!(answer.status, status, "{path}");
        assert!(answer.body.contains(title), "{path}: {}", answer.body);
        assert!(!answer.body.contains("hunter2"), "{path}");
        assert!(
            answer.headers.contains_key("content-security-policy"),
            "{path}"
        );
    }
    // The menu stays on the error pages of a user who is logged in.
    assert!(
        browser
            .get("/nowhere")
            .await
            .body
            .contains("href=\"/budget\"")
    );
    let token = browser.token("/").await;
    let answer = browser
        .post_raw("/budget/month", &[("csrf_token", &token)])
        .await;
    assert_eq!(answer.status, StatusCode::METHOD_NOT_ALLOWED);
    assert!(answer.body.contains("Action not possible"));
    let huge = "x".repeat(1_100_000);
    let answer = browser
        .post_raw("/admin", &[("csrf_token", &token), ("language", &huge)])
        .await;
    assert_eq!(answer.status, StatusCode::PAYLOAD_TOO_LARGE);
    let answer = browser.post_raw("/admin", &[("csrf_token", &token)]).await;
    assert!(answer.status.is_client_error());
    assert!(
        answer.body.contains("Request not understood"),
        "{}",
        answer.body
    );
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn what_the_user_types_is_escaped(db: PgPool) {
    let site = Site::ready(db).await;
    let answer = site
        .browser()
        .login("\"><script>alert(1)</script>", "x")
        .await;
    assert!(!answer.body.contains("<script>alert"));
    sqlx::query("UPDATE members SET name = '<img src=x>' WHERE name = 'Partner1'")
        .execute(&site.db)
        .await
        .unwrap();
    let mut browser = site.browser();
    browser.login("partner1", PASSWORD_1).await;
    let home = browser.get("/").await.body;
    assert!(
        !home.contains("<img src=x>") && home.contains("Hello &#"),
        "{home}"
    );
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn without_a_database_the_error_page_still_shows(db: PgPool) {
    let site = Site::ready(db).await;
    assert_eq!(site.browser().get("/health").await.body, "ok");
    site.db.close().await;
    let answer = site.browser().get("/login").await;
    assert_eq!(answer.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(answer.body.contains("ran into a problem"));
    let health = site.browser().get("/health").await;
    assert_eq!(health.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(health.body, "database unavailable");
}
