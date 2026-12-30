#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use axum::http::{Method, StatusCode};
use common::{PASSWORD_1, PASSWORD_2, Site, config};
use pecule::{db, i18n::Lang, web};
use sqlx::PgPool;

fn form(code: &str) -> Vec<(&str, &str)> {
    vec![
        ("setup_code", code),
        ("language", "fr"),
        ("partner1_name", "Partner1"),
        ("partner1_username", "one"),
        ("partner1_password", PASSWORD_1),
        ("partner1_password_again", PASSWORD_1),
        ("partner2_name", "Partner2"),
        ("partner2_username", "two"),
        ("partner2_password", PASSWORD_2),
        ("partner2_password_again", PASSWORD_2),
        ("rental", "on"),
        ("income_tax", "on"),
    ]
}

async fn count(db: &PgPool) -> (i64, i64) {
    sqlx::query_as("SELECT (SELECT count(*) FROM users), (SELECT count(*) FROM members)")
        .fetch_one(db)
        .await
        .unwrap()
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_first_setup_creates_the_household_once(db: PgPool) {
    let site = Site::empty(db);
    let code = web::setup_code(&config(&[]));
    let mut browser = site.browser();
    for route in web::all_routes().infos() {
        if route.plain || route.path == "/setup" {
            continue;
        }
        assert_eq!(
            browser.get(route.path).await.location(),
            "/setup",
            "{}",
            route.path
        );
    }
    // Language of the browser, then the one chosen.
    let french = [("accept-language", "fr-FR,fr;q=0.9")];
    let page = browser
        .send(Method::GET, "/setup", &french, String::new())
        .await;
    assert!(page.body.contains("Cr\u{e9}er le foyer"));
    assert!(!page.body.contains(&code));
    assert!(
        browser
            .get("/setup?lang=en")
            .await
            .body
            .contains("First setup")
    );

    let answer = browser.post("/setup", &form(&code)).await;
    assert_eq!(answer.location(), "/login", "{}", answer.body);
    assert_eq!(count(&site.db).await, (2, 3));
    let settings = db::settings::load(&site.db).await.unwrap();
    assert_eq!(settings.lang, Lang::Fr);
    assert!(settings.modules.rental && !settings.modules.loan);

    // Closed for good, even with the right code.
    let token = browser.token("/login").await;
    let mut again = form(&code);
    again.push(("csrf_token", &token));
    assert_eq!(
        browser.post_raw("/setup", &again).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(browser.get("/setup").await.status, StatusCode::NOT_FOUND);
    assert_eq!(count(&site.db).await, (2, 3));

    // The first partner is an administrator, the second only when asked.
    assert_eq!(browser.login("one", PASSWORD_1).await.location(), "/");
    assert_eq!(browser.get("/admin").await.status, StatusCode::OK);
    let mut second = site.browser();
    assert_eq!(second.login("two", PASSWORD_2).await.location(), "/");
    assert_eq!(second.get("/admin").await.status, StatusCode::FORBIDDEN);
    assert!(second.get("/").await.body.contains("Bonjour Partner2"));
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_wrong_setup_is_explained_and_saves_nothing(db: PgPool) {
    let site = Site::empty(db);
    let code = web::setup_code(&config(&[]));
    let mut browser = site.browser();
    for (field, value, expected) in [
        (
            "setup_code",
            "0000-0000-0000-0000",
            "Le code de configuration",
        ),
        ("setup_code", "", "Le code de configuration"),
        ("partner1_name", " ", "Partenaire 1 : le nom"),
        ("partner2_name", "partner1", "des noms diff\u{e9}rents"),
        (
            "partner2_username",
            "ONE",
            "des identifiants diff\u{e9}rents",
        ),
        (
            "partner2_username",
            "a b",
            "Partenaire 2 : l&#39;identifiant",
        ),
        ("partner1_password", "short", "au moins 12 caract\u{e8}res"),
        (
            "partner2_password_again",
            "something else",
            "Partenaire 2 : les deux mots",
        ),
    ] {
        let mut fields = form(&code);
        fields
            .iter_mut()
            .find(|(name, _)| *name == field)
            .unwrap()
            .1 = value;
        let answer = browser.post("/setup", &fields).await;
        assert_eq!(answer.status, StatusCode::OK);
        assert!(answer.body.contains(expected), "{field}: {}", answer.body);
        // What was typed stays, except the passwords.
        assert!(
            answer.body.contains("id=\"partner1_username\"")
                && answer.body.contains("value=\"one\"")
        );
        assert!(!answer.body.contains(PASSWORD_1) && !answer.body.contains(PASSWORD_2));
        assert!(
            !answer
                .body
                .contains("id=\"loan\" class=\"form-check-input\" checked")
        );
    }
    assert_eq!(count(&site.db).await, (0, 0));
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn two_setups_sent_together_create_one_household(db: PgPool) {
    let site = Site::empty(db);
    let code = web::setup_code(&config(&[]));
    let mut first = site.browser();
    let mut second = site.browser();
    // Both have the page open before either sends it.
    let (token_1, token_2) = (first.token("/setup").await, second.token("/setup").await);
    let mut fields = form(&code).to_vec();
    let mut other = fields.clone();
    other[3].1 = "someone";
    other[7].1 = "else";
    fields.push(("csrf_token", &token_1));
    other.push(("csrf_token", &token_2));
    let (a, b) = tokio::join!(
        first.post_raw("/setup", &fields),
        second.post_raw("/setup", &other)
    );
    let mut statuses = [a.status, b.status];
    statuses.sort();
    assert_eq!(statuses, [StatusCode::SEE_OTHER, StatusCode::NOT_FOUND]);
    assert_eq!(count(&site.db).await, (2, 3));
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_setup_needs_its_token_too(db: PgPool) {
    let site = Site::empty(db);
    let code = web::setup_code(&config(&[]));
    let answer = site.browser().post_raw("/setup", &form(&code)).await;
    assert_eq!(answer.status, StatusCode::FORBIDDEN);
    assert_eq!(count(&site.db).await, (0, 0));
}
