#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Second factor of the login, seen from a browser, and what somebody with a stolen password can do.

mod common;

use axum::http::StatusCode;
use common::{Browser, PASSWORD_1, PASSWORD_2, Site, config};
use jiff::Timestamp;
use pecule::two_factor::TotpSecret;
use sqlx::PgPool;

/// Code of the account at a number of periods of 30 seconds from now, as its phone shows it.
async fn code(site: &Site, username: &str, periods: i64) -> String {
    let (id, salt): (i64, Vec<u8>) = sqlx::query_as(
        "SELECT u.id, t.salt FROM users u JOIN two_factor t ON t.user_id = u.id \
         WHERE u.username = $1",
    )
    .bind(username)
    .fetch_one(&site.db)
    .await
    .unwrap();
    let secret = TotpSecret::new(&config(&[]).secret_key, id, &salt);
    secret.code(Timestamp::now().as_second() / 30 + periods)
}

/// Lets a code be used again, as if 30 seconds had passed since the last one.
async fn next_period(site: &Site) {
    sqlx::query("UPDATE two_factor SET last_step = last_step - 5")
        .execute(&site.db)
        .await
        .unwrap();
}

/// Switches it on for "partner1". Gives the recovery codes.
async fn switch_on(site: &Site, browser: &mut Browser) -> Vec<String> {
    let answer = browser
        .post_from(
            "/account",
            "/account/two-factor/start",
            &[("password", PASSWORD_1)],
        )
        .await;
    assert_eq!(answer.location(), "/account");
    let page = browser.get("/account").await.body;
    assert!(page.contains("Link your phone") && page.contains("<path fill=\"black\" d=\"M4 4h1"));
    let code = code(site, "partner1", 0).await;
    let answer = browser
        .post_from(
            "/account",
            "/account/two-factor/confirm",
            &[("code", &code)],
        )
        .await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    let codes: Vec<_> = answer
        .body
        .split("<li><code>")
        .skip(1)
        .map(|part| part.split('<').next().unwrap().to_owned())
        .collect();
    assert_eq!(codes.len(), 10);
    next_period(site).await;
    codes
}

/// Types the password, then this code.
async fn log_in(site: &Site, code: &str) -> (Browser, common::Answer) {
    let mut browser = site.browser();
    let answer = browser.login("partner1", PASSWORD_1).await;
    assert_eq!(answer.location(), "/login/code");
    let answer = browser
        .post_from("/login/code", "/login/code", &[("code", code)])
        .await;
    (browser, answer)
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_login_asks_for_the_code_of_the_phone(db: PgPool) {
    let site = Site::ready(db).await;
    let mut browser = site.logged_in(1).await;
    let mut other_device = site.logged_in(1).await;
    switch_on(&site, &mut browser).await;
    // This session goes on, the others of the account end.
    assert_eq!(browser.get("/").await.status, StatusCode::OK);
    assert_eq!(other_device.get("/").await.location(), "/login");
    // Without the code, a right password opens nothing.
    let mut half = site.browser();
    let answer = half.login("partner1", PASSWORD_1).await;
    assert_eq!(answer.location(), "/login/code");
    for path in ["/", "/budget", "/admin", "/account"] {
        assert!(
            half.get(path).await.location().starts_with("/login"),
            "{path}"
        );
    }
    let (mut browser, answer) = log_in(&site, &code(&site, "partner1", 0).await).await;
    assert_eq!(answer.location(), "/");
    assert!(browser.get("/").await.body.contains("Hello Partner1"));
    // The account without a second factor logs in as before.
    let answer = site.browser().login("partner2", PASSWORD_2).await;
    assert_eq!(answer.location(), "/");
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_code_works_once(db: PgPool) {
    let site = Site::ready(db).await;
    let recovery = switch_on(&site, &mut site.logged_in(1).await).await;
    let now = code(&site, "partner1", 0).await;
    assert_eq!(log_in(&site, &now).await.1.location(), "/");
    // Somebody looked over the shoulder.
    let answer = log_in(&site, &now).await.1;
    assert!(
        answer
            .body
            .contains("This code is wrong or was already used.")
    );
    // Nor an older one.
    let old = code(&site, "partner1", -1).await;
    assert_eq!(log_in(&site, &old).await.1.status, StatusCode::OK);
    // A recovery code, typed without its dashes, once too. The limit of the tries has its own test.
    sqlx::query("DELETE FROM login_attempts")
        .execute(&site.db)
        .await
        .unwrap();
    let typed = recovery[3].replace('-', " ").to_lowercase();
    assert_eq!(log_in(&site, &typed).await.1.location(), "/");
    assert_eq!(log_in(&site, &typed).await.1.status, StatusCode::OK);
    assert_eq!(
        site.number("SELECT count(*) FROM recovery_codes WHERE used_at IS NULL")
            .await,
        9
    );
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn codes_cannot_be_guessed(db: PgPool) {
    let site = Site::ready(db).await;
    switch_on(&site, &mut site.logged_in(1).await).await;
    // A thief with the password, who changes address at each try.
    let mut blocked = 0;
    for number in 0..12 {
        let mut thief = site.browser();
        thief.address = format!("203.0.113.{number}");
        assert_eq!(
            thief.login("partner1", PASSWORD_1).await.location(),
            "/login/code"
        );
        let answer = thief
            .post_from("/login/code", "/login/code", &[("code", "not it")])
            .await;
        blocked += usize::from(answer.status == StatusCode::TOO_MANY_REQUESTS);
    }
    assert_eq!(blocked, 2);
    // Now even the right one is refused.
    let mut thief = site.browser();
    thief.login("partner1", PASSWORD_1).await;
    let right = code(&site, "partner1", 0).await;
    let answer = thief
        .post_from("/login/code", "/login/code", &[("code", &right)])
        .await;
    assert_eq!(answer.status, StatusCode::TOO_MANY_REQUESTS);
    // The administrator sees that somebody knows the password.
    assert_eq!(
        site.number("SELECT count(*) FROM login_log WHERE outcome = 'wrong_code'")
            .await,
        10
    );
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn typing_the_password_again_does_not_reset_the_count(db: PgPool) {
    let site = Site::ready(db).await;
    switch_on(&site, &mut site.logged_in(1).await).await;
    let mut tries = 0;
    loop {
        let mut thief = site.browser();
        let answer = thief.login("partner1", PASSWORD_1).await;
        if answer.status == StatusCode::TOO_MANY_REQUESTS {
            break;
        }
        thief
            .post_from("/login/code", "/login/code", &[("code", "000000")])
            .await;
        tries += 1;
        assert!(tries < 6, "never blocked");
    }
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_first_step_does_not_last(db: PgPool) {
    let site = Site::ready(db).await;
    switch_on(&site, &mut site.logged_in(1).await).await;
    // Nobody typed a password.
    assert_eq!(site.browser().get("/login/code").await.location(), "/login");
    // The password was changed between the two steps.
    let mut browser = site.browser();
    browser.login("partner1", PASSWORD_1).await;
    let token = browser.token("/login/code").await;
    pecule::db::users::set_password(&site.db, "partner1", "unused")
        .await
        .unwrap();
    let right = code(&site, "partner1", 0).await;
    let answer = browser
        .post_raw("/login/code", &[("csrf_token", &token), ("code", &right)])
        .await;
    assert_eq!(answer.location(), "/login");
    assert_eq!(browser.get("/").await.location(), "/login");
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_page_asked_for_opens_after_the_code(db: PgPool) {
    let site = Site::ready(db).await;
    switch_on(&site, &mut site.logged_in(1).await).await;
    for (next, expected) in [
        ("/budget?month=2", "/budget?month=2"),
        ("//evil.example", "/"),
    ] {
        let mut browser = site.browser();
        let fields = [
            ("username", "partner1"),
            ("password", PASSWORD_1),
            ("next", next),
        ];
        let step = browser.post_from("/login", "/login", &fields).await;
        let address = step.location().to_owned();
        assert!(address.starts_with("/login/code") && !address.contains("evil"));
        let right = code(&site, "partner1", 0).await;
        let answer = browser
            .post_from("/login/code", &address, &[("code", &right), ("next", next)])
            .await;
        assert_eq!(answer.location(), expected);
        next_period(&site).await;
    }
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn an_open_screen_is_not_enough_to_change_it(db: PgPool) {
    let site = Site::ready(db).await;
    let mut browser = site.logged_in(1).await;
    for path in ["start", "stop", "recovery-codes"] {
        let path = format!("/account/two-factor/{path}");
        let answer = browser
            .post_from("/account", &path, &[("password", "wrong one")])
            .await;
        assert_eq!(answer.location(), "/account");
        let page = browser.get("/account").await.body;
        assert!(page.contains("Wrong password. Nothing changed."), "{path}");
        assert!(page.contains("Off."), "{path}");
    }
    assert_eq!(site.number("SELECT count(*) FROM two_factor").await, 0);
    // A wrong first code switches nothing on.
    browser
        .post_from(
            "/account",
            "/account/two-factor/start",
            &[("password", PASSWORD_1)],
        )
        .await;
    browser
        .post_from(
            "/account",
            "/account/two-factor/confirm",
            &[("code", "nothing")],
        )
        .await;
    let page = browser.get("/account").await.body;
    assert!(page.contains("This code is not right") && page.contains("Link your phone"));
    assert_eq!(
        site.browser()
            .login("partner1", PASSWORD_1)
            .await
            .location(),
        "/"
    );
    // On, then off with the password.
    let code = code(&site, "partner1", 0).await;
    browser
        .post_from(
            "/account",
            "/account/two-factor/confirm",
            &[("code", &code)],
        )
        .await;
    // Starting again cannot replace the phone that is linked.
    browser
        .post_from(
            "/account",
            "/account/two-factor/start",
            &[("password", PASSWORD_1)],
        )
        .await;
    assert!(browser.get("/account").await.body.contains("On since"));
    let old: Vec<u8> = sqlx::query_scalar("SELECT code_hash FROM recovery_codes LIMIT 1")
        .fetch_one(&site.db)
        .await
        .unwrap();
    let answer = browser
        .post_from(
            "/account",
            "/account/two-factor/recovery-codes",
            &[("password", PASSWORD_1)],
        )
        .await;
    assert_eq!(answer.body.matches("<li><code>").count(), 10);
    let still: i64 = sqlx::query_scalar("SELECT count(*) FROM recovery_codes WHERE code_hash = $1")
        .bind(old)
        .fetch_one(&site.db)
        .await
        .unwrap();
    assert_eq!(still, 0);
    browser
        .post_from(
            "/account",
            "/account/two-factor/stop",
            &[("password", PASSWORD_1)],
        )
        .await;
    assert!(
        browser
            .get("/account")
            .await
            .body
            .contains("Two-factor login is off.")
    );
    assert_eq!(
        site.browser()
            .login("partner1", PASSWORD_1)
            .await
            .location(),
        "/"
    );
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn an_administrator_helps_who_lost_the_phone(db: PgPool) {
    let site = Site::ready(db).await;
    let mut admin = site.logged_in(1).await;
    switch_on(&site, &mut admin).await;
    let id = site
        .number("SELECT id FROM users WHERE username = 'partner1'")
        .await;
    let address = format!("/admin/users/{id}");
    let page = admin.get(&address).await.body;
    assert!(page.contains("Switch off two-factor login"));
    // Saving something else leaves it on.
    let fields = [
        ("username", "partner1"),
        ("is_admin", "on"),
        ("is_active", "on"),
    ];
    admin.post(&address, &fields).await;
    assert_eq!(site.number("SELECT count(*) FROM two_factor").await, 1);
    let mut reset = fields.to_vec();
    reset.push(("reset_two_factor", "on"));
    let answer = admin.post(&address, &reset).await;
    assert_eq!(answer.status, StatusCode::SEE_OTHER, "{}", answer.body);
    assert_eq!(site.number("SELECT count(*) FROM two_factor").await, 0);
    assert_eq!(site.number("SELECT count(*) FROM recovery_codes").await, 0);
    let logged = site
        .text("SELECT fields::text FROM admin_changes ORDER BY id DESC LIMIT 1")
        .await;
    assert!(logged.contains("two_factor"), "{logged}");
    assert!(
        !admin
            .get(&address)
            .await
            .body
            .contains("Switch off two-factor login")
    );
}

/// A stolen copy of the database gives no code: half of the secret is the key of the server.
#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_database_alone_gives_no_code(db: PgPool) {
    let site = Site::ready(db).await;
    let codes = switch_on(&site, &mut site.logged_in(1).await).await;
    let salt: Vec<u8> = sqlx::query_scalar("SELECT salt FROM two_factor")
        .fetch_one(&site.db)
        .await
        .unwrap();
    let other_key = config(&[("PECULE_SECRET_KEY", "another key")]).secret_key;
    let with_key = |key| TotpSecret::new(key, 1, &salt).to_base32();
    assert_ne!(with_key(&config(&[]).secret_key), with_key(&other_key));
    let stored = site
        .text("SELECT string_agg(encode(code_hash, 'escape'), ' ') FROM recovery_codes")
        .await;
    assert!(codes.iter().all(|code| !stored.contains(code.as_str())));
}
