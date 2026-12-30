#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use axum::http::{Method, StatusCode, header};
use common::{PASSWORD_1, PASSWORD_2, Site};
use pecule::{db, web};
use sqlx::PgPool;

const SESSION: &str = "pecule_session";

fn cookies(answer: &common::Answer) -> String {
    answer
        .headers
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|value| value.to_str().unwrap())
        .collect::<Vec<_>>()
        .join("\n")
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn login_then_logout(db: PgPool) {
    let site = Site::ready(db).await;
    let mut browser = site.browser();
    // Upper or lower case does not matter in the user name.
    let answer = browser.login(" Partner1 ", PASSWORD_1).await;
    assert_eq!(answer.location(), "/");
    let sent = cookies(&answer);
    assert!(
        sent.contains("HttpOnly") && sent.contains("SameSite=Lax"),
        "{sent}"
    );
    // Without "remember me", the cookie goes away with the browser.
    assert!(!sent.contains("Max-Age"), "{sent}");
    assert!(browser.get("/").await.body.contains("Hello Partner1"));
    assert_eq!(browser.get("/login").await.location(), "/");

    let stolen = browser.cookies.clone();
    assert_eq!(browser.logout().await.location(), "/login");
    assert!(!browser.cookies.contains_key(SESSION));
    // A copy of the cookie is worth nothing after the logout.
    browser.cookies = stolen;
    assert_eq!(browser.get("/").await.location(), "/login");
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn remember_me_keeps_the_session_30_days(db: PgPool) {
    let site = Site::ready(db).await;
    let mut browser = site.browser();
    let fields = [
        ("username", "partner1"),
        ("password", PASSWORD_1),
        ("remember_me", "on"),
    ];
    let answer = browser.post("/login", &fields).await;
    assert!(
        cookies(&answer).contains("Max-Age=2592000"),
        "{}",
        cookies(&answer)
    );
    // Opening pages does not turn it into a short session.
    let page = browser.get("/").await;
    assert!(!cookies(&page).contains(SESSION));
    let days: Option<i32> = sqlx::query_scalar(
        "SELECT round(extract(epoch FROM expiry_date - now()) / 86400)::int FROM sessions",
    )
    .fetch_one(&site.db)
    .await
    .unwrap();
    assert_eq!(days, Some(30));
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_session_known_before_the_login_is_not_reused(db: PgPool) {
    let site = Site::ready(db).await;
    // Somebody plants a cookie of their own, real or invented, in the victim's browser.
    let mut attacker = site.logged_in(2).await;
    let planted = attacker.cookies[SESSION].clone();
    for planted in [planted, "AAAAAAAAAAAAAAAAAAAAAA".to_owned()] {
        let mut victim = site.browser();
        victim.cookies.insert(SESSION.to_owned(), planted.clone());
        let token = if victim.get("/login").await.location() == "/" {
            victim.token("/").await
        } else {
            victim.token("/login").await
        };
        let fields = [
            ("csrf_token", token.as_str()),
            ("username", "partner1"),
            ("password", PASSWORD_1),
        ];
        assert_eq!(victim.post_raw("/login", &fields).await.location(), "/");
        assert!(victim.get("/").await.body.contains("Hello Partner1"));
        assert_ne!(victim.cookies[SESSION], planted);
        attacker.cookies.insert(SESSION.to_owned(), planted);
        assert_eq!(attacker.get("/").await.location(), "/login");
    }
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_new_password_or_a_closed_account_ends_its_sessions(db: PgPool) {
    let site = Site::ready(db).await;
    let mut first = site.logged_in(1).await;
    let mut second = site.logged_in(2).await;
    assert!(
        db::users::set_password(&site.db, "PARTNER1", "unused")
            .await
            .unwrap()
    );
    assert_eq!(first.get("/").await.location(), "/login");
    assert_eq!(second.get("/").await.status, StatusCode::OK);
    sqlx::query("UPDATE users SET is_active = FALSE WHERE username = 'partner2'")
        .execute(&site.db)
        .await
        .unwrap();
    assert_eq!(second.get("/").await.location(), "/login");
    let answer = second.login("partner2", PASSWORD_2).await;
    assert!(answer.body.contains("Wrong user name or password."));
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_wrong_name_and_a_wrong_password_give_the_same_answer(db: PgPool) {
    let site = Site::ready(db).await;
    let mut answers = Vec::new();
    for username in ["partner1", "nobody"] {
        let answer = site.browser().login(username, "not the password").await;
        assert_eq!(answer.status, StatusCode::OK);
        assert!(!answer.body.contains("not the password"));
        // The token differs on each page.
        let token = answer.body.split("csrf_token\" value=\"").nth(1).unwrap();
        let token = token.split('"').next().unwrap();
        answers.push(
            answer
                .body
                .replace(username, "NAME")
                .replace(token, "TOKEN"),
        );
    }
    assert_eq!(answers[0], answers[1]);
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn five_failures_block_this_account_from_this_address(db: PgPool) {
    let site = Site::ready(db).await;
    let mut browser = site.browser();
    for _ in 0..5 {
        let answer = browser.login("partner1", "wrong password").await;
        assert_eq!(answer.status, StatusCode::OK);
    }
    // Now even the right password is refused, whatever the case of the name.
    let answer = browser.login("PARTNER1", PASSWORD_1).await;
    assert_eq!(answer.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(answer.body.contains("Too many login attempts."));
    assert_eq!(answer.headers[header::RETRY_AFTER], "900");
    // The other account, and the same account from elsewhere, still work.
    assert_eq!(browser.login("partner2", PASSWORD_2).await.location(), "/");
    let mut elsewhere = site.browser();
    elsewhere.address = "198.51.100.11".to_owned();
    assert_eq!(
        elsewhere.login("partner1", PASSWORD_1).await.location(),
        "/"
    );
    // 15 minutes later.
    sqlx::query("UPDATE login_attempts SET attempted_at = attempted_at - interval '16 minutes'")
        .execute(&site.db)
        .await
        .unwrap();
    let mut browser = site.browser();
    assert_eq!(browser.login("partner1", PASSWORD_1).await.location(), "/");
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn guessing_many_names_or_from_many_addresses_is_blocked_too(db: PgPool) {
    use db::login_attempts::{Attempt, PER_ACCOUNT, PER_ADDRESS, Step, begin};
    let site = Site::ready(db).await;
    for number in 0..PER_ADDRESS {
        let name = format!("name{number}");
        assert_eq!(
            begin(&site.db, &name, "a", Step::Password).await.unwrap(),
            Attempt::Allowed
        );
    }
    assert_eq!(
        begin(&site.db, "other", "a", Step::Password).await.unwrap(),
        Attempt::Blocked
    );
    for number in 0..PER_ACCOUNT {
        let address = format!("b{number}");
        assert_eq!(
            begin(&site.db, "target", &address, Step::Password)
                .await
                .unwrap(),
            Attempt::Allowed
        );
    }
    assert_eq!(
        begin(&site.db, "target", "c", Step::Password)
            .await
            .unwrap(),
        Attempt::Blocked
    );
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn attempts_sent_together_all_count(db: PgPool) {
    use db::login_attempts::{Attempt, Step, begin};
    let tasks: Vec<_> = (0..12)
        .map(|_| {
            let db = db.clone();
            tokio::spawn(async move {
                begin(&db, "account", "address", Step::Password)
                    .await
                    .unwrap()
            })
        })
        .collect();
    let mut allowed = 0;
    for task in tasks {
        allowed += usize::from(task.await.unwrap() == Attempt::Allowed);
    }
    assert_eq!(allowed, 5);
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_typed_name_is_not_stored_in_clear(db: PgPool) {
    let site = Site::ready(db).await;
    site.browser().login("my-secret-typed-here", "x").await;
    let key: String = sqlx::query_scalar("SELECT account_key FROM login_attempts")
        .fetch_one(&site.db)
        .await
        .unwrap();
    assert_eq!(key.len(), 64);
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn after_the_login_the_asked_page_opens_but_never_another_site(db: PgPool) {
    let site = Site::ready(db).await;
    let mut browser = site.browser();
    let asked = browser.get("/budget?month=2").await;
    assert_eq!(asked.location(), "/login?next=/budget%3Fmonth%3D2");
    let page = browser.get(asked.location()).await.body;
    assert!(
        page.contains("name=\"next\" value=\"/budget?month=2\""),
        "{page}"
    );
    for (next, expected) in [
        ("/budget?month=2", "/budget?month=2"),
        ("//evil.example", "/"),
        ("https://evil.example", "/"),
    ] {
        let mut browser = site.browser();
        let fields = [
            ("username", "partner1"),
            ("password", PASSWORD_1),
            ("next", next),
        ];
        assert_eq!(browser.post("/login", &fields).await.location(), expected);
    }
    // HTMX must change the whole page, not a part of it.
    let answer = site
        .browser()
        .send(
            Method::GET,
            "/budget",
            &[("hx-request", "true")],
            String::new(),
        )
        .await;
    assert_eq!(answer.headers["hx-redirect"], "/login");
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn in_prod_cookies_travel_over_https_only(db: PgPool) {
    let prod = [
        ("PECULE_ENV", "prod"),
        ("PECULE_ALLOWED_HOSTS", "pecule.example.com"),
    ];
    let site = Site::with(db, &prod, web::all_routes());
    site.create_household().await;
    let mut browser = site.browser();
    let answer = browser.login("partner1", PASSWORD_1).await;
    let sent = cookies(&answer);
    assert!(sent.starts_with("__Host-pecule_session="), "{sent}");
    assert!(sent.contains("Secure") && sent.contains("Path=/"), "{sent}");
    assert!(browser.cookies.contains_key("__Host-pecule_csrf"));
    let page = browser.get("/").await;
    assert!(page.headers.contains_key(header::STRICT_TRANSPORT_SECURITY));
    let out = browser.logout().await;
    assert!(
        cookies(&out)
            .lines()
            .any(|line| line.contains("Max-Age=0") && line.contains("Secure")),
        "{}",
        cookies(&out)
    );
}
