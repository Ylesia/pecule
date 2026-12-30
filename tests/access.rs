#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Who can open what. These tests walk every route of the application, so a new page is
//! covered on the day it is added.

mod common;

use axum::http::{Method, StatusCode};
use common::{ALL_ON, Site};
use pecule::{
    db,
    i18n::Lang,
    modules::{Module, ModuleSwitches},
    web::{self, PUBLIC_ROUTES, RouteInfo},
};
use sqlx::PgPool;

/// A real address for a route: `/budget/{id}` gives `/budget/1`.
fn address(route: &RouteInfo) -> String {
    route
        .path
        .split('/')
        .map(|part| if part.starts_with('{') { "1" } else { part })
        .collect::<Vec<_>>()
        .join("/")
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn every_route_needs_a_login_unless_it_is_public(db: PgPool) {
    let site = Site::ready(db).await;
    let mut closed = 0;
    for route in web::all_routes().infos() {
        if PUBLIC_ROUTES.contains(&route.path) {
            continue;
        }
        closed += 1;
        for method in [Method::GET, Method::POST, Method::PUT, Method::DELETE] {
            let answer = site
                .browser()
                .send(method.clone(), &address(route), &[], String::new())
                .await;
            assert_eq!(
                answer.status,
                StatusCode::SEE_OTHER,
                "{method} {}",
                route.path
            );
            assert!(answer.location().starts_with("/login"), "{}", route.path);
            assert!(answer.body.is_empty(), "{}", route.path);
        }
    }
    assert!(closed >= 8);
}

#[test]
fn the_public_list_holds_only_real_and_expected_routes() {
    let routes = web::all_routes();
    for public in PUBLIC_ROUTES {
        let route = routes.infos().iter().find(|route| route.path == *public);
        let route = route.unwrap_or_else(|| panic!("{public} is not a route"));
        assert!(route.module.is_none() && !route.admin_only, "{public}");
    }
    for route in routes.infos() {
        assert!(
            !route.plain || PUBLIC_ROUTES.contains(&route.path),
            "{} skips the login without being public",
            route.path
        );
    }
}

#[test]
fn module_pages_are_under_the_address_of_their_module() {
    let routes = web::all_routes();
    for module in Module::ALL {
        assert!(
            routes
                .infos()
                .iter()
                .any(|route| route.module == Some(module))
        );
    }
    for route in routes.infos() {
        let under = Module::ALL.into_iter().find(|module| {
            route.path == module.path() || route.path.starts_with(&format!("{}/", module.path()))
        });
        assert_eq!(under, route.module, "{} is in the wrong group", route.path);
    }
}

const FRENCH: [Module; 3] = [Module::Rental, Module::IncomeTax, Module::Loan];

/// A saved scenario of this module, for the addresses with a number. Without it, a page that is
/// switched on would answer 404 too, and the test would prove nothing.
async fn put_scenario(db: &PgPool, module: Module) {
    sqlx::query(
        "INSERT INTO scenarios (id, module, name, inputs) OVERRIDING SYSTEM VALUE \
         VALUES (1, $1, 'Example', '{}') ON CONFLICT (id) DO UPDATE SET module = $1",
    )
    .bind(module.code())
    .execute(db)
    .await
    .unwrap();
}

/// The eight combinations of the three switches, every route, every kind of visitor.
#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_module_switched_off_answers_404_to_everybody(db: PgPool) {
    let site = Site::ready(db).await;
    // The copies must not take the number of the example.
    sqlx::query("ALTER TABLE scenarios ALTER COLUMN id RESTART WITH 100")
        .execute(&site.db)
        .await
        .unwrap();
    let mut visitors = [
        ("admin", site.logged_in(1).await),
        ("user", site.logged_in(2).await),
        ("stranger", site.browser()),
    ];
    let routes = web::all_routes();
    let mut closed = 0;
    for combination in 0..8 {
        let is_on = |module| {
            let rank = FRENCH.iter().position(|french| *french == module).unwrap();
            combination & (1 << rank) != 0
        };
        let switches = ModuleSwitches {
            rental: is_on(Module::Rental),
            income_tax: is_on(Module::IncomeTax),
            loan: is_on(Module::Loan),
        };
        db::settings::save(&site.db, Lang::En, switches)
            .await
            .unwrap();
        for (who, browser) in &mut visitors {
            // The login form for a stranger, the logout form for a user.
            let is_stranger = *who == "stranger";
            let token = browser
                .token(if is_stranger { "/login" } else { "/" })
                .await;
            for route in routes.infos() {
                // The others cannot be switched off, and have their own tests.
                let Some(module) = route.module.filter(|module| FRENCH.contains(module)) else {
                    continue;
                };
                for method in &route.methods {
                    put_scenario(&site.db, module).await;
                    let headers = [
                        ("x-csrf-token", token.as_str()),
                        ("content-type", "application/x-www-form-urlencoded"),
                    ];
                    let answer = browser
                        .send(method.clone(), &address(route), &headers, String::new())
                        .await;
                    let status = answer.status;
                    let is_right = if !is_on(module) {
                        closed += 1;
                        status == StatusCode::NOT_FOUND
                    } else if is_stranger {
                        status == StatusCode::SEE_OTHER && answer.location().starts_with("/login")
                    } else {
                        // A page, or the way back after a change.
                        status == StatusCode::OK || status == StatusCode::SEE_OTHER
                    };
                    assert!(
                        is_right,
                        "{who}: {method} {} answers {status} with {switches:?}",
                        route.path
                    );
                }
            }
        }
    }
    assert!(closed > 100);
    // What was saved is kept while the module is off.
    assert_eq!(
        site.number("SELECT count(*) FROM scenarios WHERE id = 1")
            .await,
        1
    );
    // Back on: everything works again, without a restart.
    db::settings::save(&site.db, Lang::En, ALL_ON)
        .await
        .unwrap();
    for path in ["/rental", "/income-tax", "/loan"] {
        assert_eq!(visitors[1].1.get(path).await.status, StatusCode::OK);
    }
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_button_of_a_module_switched_off_is_grey_and_is_not_a_link(db: PgPool) {
    let site = Site::ready(db).await;
    let mut browser = site.logged_in(2).await;
    let home = browser.get("/").await.body;
    // Menu and tile.
    assert_eq!(home.matches("href=\"/rental\"").count(), 2);
    assert!(!home.contains("is-disabled"));
    let switches = ModuleSwitches {
        rental: false,
        ..ALL_ON
    };
    db::settings::save(&site.db, Lang::En, switches)
        .await
        .unwrap();
    let home = browser.get("/").await.body;
    assert!(!home.contains("/rental\""));
    assert_eq!(home.matches("is-disabled").count(), 2);
    assert_eq!(home.matches("<span>Rental</span>").count(), 1);
    assert!(home.contains("<span class=\"tile-name\">Rental</span>"));
    assert!(home.contains("Disabled by the administrator"));
    assert_eq!(home.matches("href=\"/loan\"").count(), 2);
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_admin_page_is_for_administrators(db: PgPool) {
    let site = Site::ready(db).await;
    let mut user = site.logged_in(2).await;
    for route in web::all_routes().infos().iter().filter(|r| r.admin_only) {
        for method in &route.methods {
            let answer = user
                .send(method.clone(), &address(route), &[], String::new())
                .await;
            assert_eq!(
                answer.status,
                StatusCode::FORBIDDEN,
                "{method} {}",
                route.path
            );
            assert!(answer.body.contains("Access denied"));
        }
    }
    assert!(!user.get("/").await.body.contains("href=\"/admin\""));
    let mut admin = site.logged_in(1).await;
    assert!(admin.get("/").await.body.contains("href=\"/admin\""));
    assert_eq!(admin.get("/admin").await.status, StatusCode::OK);
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_admin_changes_language_and_modules_for_both_users(db: PgPool) {
    let site = Site::ready(db).await;
    let mut admin = site.logged_in(1).await;
    let mut user = site.logged_in(2).await;
    assert!(user.get("/").await.body.contains("Hello Partner2"));

    let answer = admin
        .post(
            "/admin",
            &[("language", "fr"), ("rental", "on"), ("loan", "on")],
        )
        .await;
    assert_eq!(answer.status, StatusCode::SEE_OTHER);
    assert!(
        admin
            .get(answer.location())
            .await
            .body
            .contains("R\u{e9}glages enregistr\u{e9}s")
    );
    let settings = db::settings::load(&site.db).await.unwrap();
    assert_eq!(settings.lang, Lang::Fr);
    assert!(settings.modules.rental && !settings.modules.income_tax && settings.modules.loan);

    // Every page, for both users and for a visitor.
    let mut visitors = [admin, user, site.browser()];
    let (admin, user, stranger) = (0, 1, 2);
    for (visitor, path, french) in [
        (user, "/", "Bonjour Partner2"),
        (user, "/wealth", "<h1 class=\"page-title\">Patrimoine</h1>"),
        (user, "/admin", "Acc\u{e8}s refus\u{e9}"),
        (user, "/income-tax", "Page introuvable"),
        (admin, "/", "Bonjour Partner1"),
        (admin, "/admin", "Modules fran\u{e7}ais"),
        (stranger, "/login", "Se connecter"),
        (stranger, "/nowhere", "Page introuvable"),
        (stranger, "/manifest.webmanifest", "finances du foyer"),
    ] {
        let body = visitors[visitor].get(path).await.body;
        assert!(body.contains(french), "{path}: {body}");
        assert!(!body.contains("lang=\"en\""), "{path}");
    }
    assert_eq!(
        visitors[admin]
            .post("/admin", &[("language", "de")])
            .await
            .status,
        StatusCode::BAD_REQUEST
    );
}
