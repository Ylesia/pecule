#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The administration pages: each kind of object is added, changed, refused and deleted.

mod common;

use std::io::Cursor;

use axum::http::{Method, StatusCode};
use common::{Browser, PASSWORD_1, Site, plain};
use pecule::{db, i18n::Lang, modules::ModuleSwitches, web};
use sqlx::PgPool;

/// What the change log says, oldest first.
async fn log(site: &Site) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT trim(concat_ws(' ', action, subject, object_name, array_to_string(fields, ','), row_count))
         FROM admin_changes ORDER BY id",
    )
    .fetch_all(&site.db)
    .await
    .unwrap()
}

/// Sends a form that is accepted, and gives the address of the object: the one that has `name`
/// in the list.
async fn accepted(browser: &mut Browser, path: &str, fields: &[(&str, &str)]) -> String {
    let answer = browser.post(path, fields).await;
    assert_eq!(
        answer.status,
        StatusCode::SEE_OTHER,
        "{}",
        plain(&answer.body)
    );
    let list = answer.location().to_owned();
    let page = browser.get(&list).await;
    assert_eq!(page.status, StatusCode::OK);
    page.body
}

/// Sends a form that is refused, and gives the text of the page.
async fn refused(browser: &mut Browser, path: &str, fields: &[(&str, &str)]) -> String {
    let answer = browser.post(path, fields).await;
    assert_eq!(answer.status, StatusCode::OK, "{path}");
    plain(&answer.body)
}

/// Every page opens in both languages, and shows no name of a text instead of the text.
#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn every_page_is_written_in_both_languages(db: PgPool) {
    let site = Site::ready(db).await;
    assert!(db::wealth::demo::add(&site.db).await.unwrap());
    site.entry("Groceries", "2026-12", "50").await;
    site.subscription("Music", "2026-01", 5, "monthly", "10")
        .await;
    sqlx::raw_sql(
        "INSERT INTO price_update_runs (id, category, started_by, started_at, finished_at, error_count, lines)
             OVERRIDING SYSTEM VALUE VALUES (1, 'stocks', 'button', now(), now(), 1,
             '[{\"name\": \"A\", \"result\": \"failed\", \"detail\": {\"code\": \"unreachable\"}}]');
         INSERT INTO price_source_incidents (category, opened_at) VALUES ('crypto', now());
         INSERT INTO scenarios (module, name, inputs) VALUES ('loan', 'Example', '{}');
         INSERT INTO exchange_rates (currency, date, rate) VALUES ('USD', '2020-01-02', 1.1);
         INSERT INTO daily_prices (asset_id, date, price, currency, source)
             SELECT min(id), '2020-01-02', 10, 'EUR', 'manual' FROM assets;
         INSERT INTO snapshots (account_id, date, value_eur)
             SELECT min(id), '2020-01-02', 10 FROM accounts;",
    )
    .execute(&site.db)
    .await
    .unwrap();
    let mut admin = site.logged_in(1).await;
    // Fills the change log and the log of the logins.
    admin
        .post("/admin", &[("language", "en"), ("rental", "on")])
        .await;
    site.browser().login("nobody", "wrong").await;

    let number = |table: &'static str| {
        let site = &site;
        async move { site.number(&format!("SELECT min(id) FROM {table}")).await }
    };
    let mut pages = vec![
        "/admin/default-icons/asset.etf".to_owned(),
        "/admin/exchange-rates/USD-2020-01-02".to_owned(),
        "/admin/tax-parameters/2026-flat_tax_rate".to_owned(),
        "/admin/price-updates/1".to_owned(),
        format!(
            "/admin/daily-prices/{}-2020-01-02/delete",
            number("assets").await
        ),
        format!(
            "/admin/snapshots/{}-2020-01-02/delete",
            number("accounts").await
        ),
    ];
    for (list, table) in [
        ("users", "users"),
        ("members", "members"),
        ("category-groups", "category_groups"),
        ("categories", "categories"),
        ("recurring-entries", "recurring_entries"),
        ("subscriptions", "subscriptions"),
        ("accounts", "accounts"),
        ("assets", "assets"),
    ] {
        pages.push(format!("/admin/{list}/{}", number(table).await));
    }
    for route in web::all_routes().infos() {
        let is_page = route.methods.contains(&Method::GET) && !route.path.contains('{');
        if route.admin_only && is_page {
            pages.push(route.path.to_owned());
        }
    }
    let all_on = common::ALL_ON;
    for lang in Lang::ALL {
        db::settings::save(&site.db, lang, all_on).await.unwrap();
        for path in &pages {
            let answer = admin.get(path).await;
            assert_eq!(answer.status, StatusCode::OK, "{path}");
            let text = plain(&answer.body);
            for section in [
                "admin",
                "budget",
                "wealth",
                "pictogram",
                "price_category",
                "tax_parameter",
                "icon_choice",
                "export",
                "setup",
                "form",
            ] {
                // A dot at the end of a sentence is followed by a space.
                let start = format!("{section}.");
                let mut ends = text.split(&start).skip(1);
                let is_key = ends.any(|end| end.starts_with(|c: char| c.is_ascii_lowercase()));
                assert!(!is_key, "{path}: {section} in {text}");
            }
            assert!(!text.contains("%{"), "{path}");
        }
    }
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn users_are_added_closed_and_never_all_locked_out(db: PgPool) {
    let site = Site::ready(db).await;
    let mut admin = site.logged_in(1).await;
    let text = refused(
        &mut admin,
        "/admin/users/new",
        &[
            ("username", "guest"),
            ("password", "short"),
            ("password_again", "short"),
        ],
    )
    .await;
    assert!(text.contains("12 characters"), "{text}");
    let long = "a third long password";
    let guest = [
        ("username", "guest"),
        ("password", long),
        ("password_again", long),
        ("is_active", "on"),
    ];
    let page = accepted(&mut admin, "/admin/users/new", &guest).await;
    assert!(plain(&page).contains("Saved: guest."));
    let text = refused(&mut admin, "/admin/users/new", &guest).await;
    assert!(text.contains("This already exists."), "{text}");

    let id = site
        .number("SELECT id FROM users WHERE username = 'guest'")
        .await;
    let mut other = site.browser();
    assert_eq!(
        other.login("guest", long).await.status,
        StatusCode::SEE_OTHER
    );
    assert_eq!(other.get("/").await.status, StatusCode::OK);
    // Closed: the session ends at once, the right password is refused.
    let address = format!("/admin/users/{id}");
    accepted(&mut admin, &address, &[("username", "guest")]).await;
    assert!(other.get("/").await.location().starts_with("/login"));
    assert_ne!(
        other.login("guest", long).await.status,
        StatusCode::SEE_OTHER
    );

    // The last administrator stays one, whatever is unticked.
    let id = site
        .number("SELECT id FROM users WHERE username = 'partner1'")
        .await;
    let address = format!("/admin/users/{id}");
    for fields in [
        [("username", "partner1"), ("is_active", "on")],
        [("username", "partner1"), ("is_admin", "on")],
    ] {
        let text = refused(&mut admin, &address, &fields).await;
        assert!(text.contains("last active administrator"), "{text}");
    }
    // A new password logs its owner out everywhere.
    let new = "one more long password";
    let fields = [
        ("username", "partner1"),
        ("is_active", "on"),
        ("is_admin", "on"),
        ("password", new),
        ("password_again", new),
    ];
    let mut same_person = site.logged_in(1).await;
    assert_eq!(
        admin.post(&address, &fields).await.status,
        StatusCode::SEE_OTHER
    );
    assert!(same_person.get("/").await.location().starts_with("/login"));
    assert_ne!(
        site.browser().login("partner1", PASSWORD_1).await.status,
        StatusCode::SEE_OTHER
    );
    let log = log(&site).await;
    assert_eq!(log[0], "created users guest is_active,username,password");
    assert_eq!(log[1], "changed users guest is_active");
    assert_eq!(log[2], "changed users partner1 password");
    assert!(!log.join(" ").contains(new));
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn members_and_budget_lists_are_managed(db: PgPool) {
    let site = Site::ready(db).await;
    let mut admin = site.logged_in(1).await;
    accepted(
        &mut admin,
        "/admin/members/new",
        &[("name", "Child"), ("sort_order", "4")],
    )
    .await;
    let child = site
        .number("SELECT id FROM members WHERE name = 'Child'")
        .await;
    accepted(&mut admin, &format!("/admin/members/{child}/delete"), &[]).await;
    assert_eq!(
        site.number("SELECT count(*) FROM members WHERE name = 'Child'")
            .await,
        0
    );
    let shared = site
        .number("SELECT id FROM members WHERE kind = 'shared'")
        .await;
    let page = accepted(&mut admin, &format!("/admin/members/{shared}/delete"), &[]).await;
    assert!(plain(&page).contains("cannot be deleted"));

    let text = refused(
        &mut admin,
        "/admin/category-groups/new",
        &[
            ("name", "Pets"),
            ("color", "red"),
            ("section", "everyday"),
            ("sort_order", "9"),
        ],
    )
    .await;
    assert!(text.contains("#1F77B4"), "{text}");
    accepted(
        &mut admin,
        "/admin/category-groups/new",
        &[
            ("name", "Pets"),
            ("color", "#112233"),
            ("section", "everyday"),
            ("sort_order", "9"),
        ],
    )
    .await;
    let group = site
        .number("SELECT id FROM category_groups WHERE name = 'Pets'")
        .await;
    let group_text = group.to_string();
    accepted(
        &mut admin,
        "/admin/categories/new",
        &[
            ("name", "Vet"),
            ("group", &group_text),
            ("direction", "debit"),
            ("kind", "expense"),
            ("sort_order", "1"),
            ("is_active", "on"),
        ],
    )
    .await;
    // Used: it stays, and the page says why.
    let page = accepted(
        &mut admin,
        &format!("/admin/category-groups/{group}/delete"),
        &[],
    )
    .await;
    assert!(
        plain(&page).contains("Pets is still used"),
        "{}",
        plain(&page)
    );

    let vet = site.category("Vet").await;
    let member = site
        .number("SELECT id FROM members WHERE name = 'Partner1'")
        .await
        .to_string();
    let mut recurring = vec![
        ("category", vet.as_str()),
        ("amount", "30.50"),
        ("member", &member),
        ("frequency", "monthly"),
        ("start_month", "2026-05"),
        ("end_month", "2026-04"),
        ("is_active", "on"),
    ];
    let text = refused(&mut admin, "/admin/recurring-entries/new", &recurring).await;
    assert!(text.contains("cannot be before the first one"), "{text}");
    recurring.retain(|(name, _)| *name != "end_month");
    accepted(&mut admin, "/admin/recurring-entries/new", &recurring).await;
    assert_eq!(
        site.text("SELECT amount::text FROM recurring_entries WHERE start_month = '2026-05-01'")
            .await,
        "30.50"
    );
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn accounts_and_assets_follow_the_rules_of_their_prices(db: PgPool) {
    let site = Site::ready(db).await;
    let mut admin = site.logged_in(1).await;
    let member = site
        .number("SELECT id FROM members WHERE name = 'Partner1'")
        .await
        .to_string();
    let account = [
        ("name", "Plan"),
        ("kind", "pea"),
        ("owner", member.as_str()),
        ("currency", "eur"),
        ("tracking_mode", "holdings"),
        ("sort_order", "0"),
        ("is_active", "on"),
    ];
    accepted(&mut admin, "/admin/accounts/new", &account).await;
    let account_id = site
        .number("SELECT id FROM accounts WHERE currency = 'EUR'")
        .await;

    let asset = |changes: &[(&'static str, &'static str)]| {
        let mut fields = vec![
            ("name", "World fund"),
            ("kind", "etf"),
            ("isin", "FR0000120271"),
            ("currency", "EUR"),
            ("price_source", "manual"),
            ("asset_class", "stocks"),
            ("region", "world"),
        ];
        fields.retain(|(name, _)| !changes.iter().any(|(changed, _)| changed == name));
        fields.extend(changes);
        fields
    };
    for (changes, reason) in [
        (vec![("isin", "FR0000120272")], "last digit"),
        (vec![("isin", "FR1")], "12 characters"),
        (vec![("price_source", "yahoo")], "Type the Yahoo symbol"),
        (
            vec![("price_source", "coinmarketcap"), ("symbol", "BTC")],
            "number of the coin",
        ),
        (
            vec![
                ("price_source", "coinmarketcap"),
                ("symbol", "1"),
                ("currency", "USD"),
            ],
            "asked for in EUR",
        ),
        (vec![("currency", "E")], "3-letter code"),
        (vec![("last_price", "-1")], "cannot be negative"),
    ] {
        let text = refused(&mut admin, "/admin/assets/new", &asset(&changes)).await;
        assert!(text.contains(reason), "{reason}: {text}");
    }
    accepted(
        &mut admin,
        "/admin/assets/new",
        &asset(&[("last_price", "12.5")]),
    )
    .await;
    let asset_id = site.number("SELECT id FROM assets").await;
    let price = "SELECT last_price_source || ' ' || last_price || ' ' || last_price_at FROM assets";
    let typed = site.text(price).await;
    assert!(typed.starts_with("manual 12.500000 "), "{typed}");
    // Saved again without a change: the price keeps its date.
    let same = asset(&[("last_price", "12.50")]);
    accepted(&mut admin, &format!("/admin/assets/{asset_id}"), &same).await;
    assert_eq!(site.text(price).await, typed);

    sqlx::query(
        "INSERT INTO holdings (account_id, asset_id, quantity, average_cost) VALUES ($1, $2, 1, 1)",
    )
    .bind(account_id)
    .bind(asset_id)
    .execute(&site.db)
    .await
    .unwrap();
    let address = format!("/admin/accounts/{account_id}");
    let mut manual = account.to_vec();
    manual[4].1 = "manual_balance";
    let text = refused(&mut admin, &address, &manual).await;
    assert!(text.contains("contains holdings"), "{text}");
    let page = accepted(&mut admin, &format!("/admin/assets/{asset_id}/delete"), &[]).await;
    assert!(plain(&page).contains("World fund is still used"));
    // The wealth pages lead to these ones, for an administrator only.
    let link = format!("href=\"{address}\"");
    let page = format!("/wealth/accounts/{account_id}");
    assert!(admin.get(&page).await.body.contains(&link));
    assert!(
        !site
            .logged_in(2)
            .await
            .get(&page)
            .await
            .body
            .contains(&link)
    );
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn tax_parameters_are_copied_to_the_next_year_without_replacing_any(db: PgPool) {
    let site = Site::ready(db).await;
    let mut admin = site.logged_in(1).await;
    let address = "/admin/tax-parameters/2027-flat_tax_rate";
    for (value, reason) in [("101", "above 100"), ("-1", "negative"), ("", "")] {
        let text = refused(&mut admin, address, &[("value", value)]).await;
        assert!(text.contains(reason), "{text}");
    }
    accepted(
        &mut admin,
        address,
        &[("value", "31.4"), ("legal_source", "Invented law")],
    )
    .await;
    let count = "SELECT count(*) FROM tax_parameters WHERE year = 2028";
    assert_eq!(site.number(count).await, 0);
    let list = "/admin/tax-parameters?year=2027";
    let copy = "/admin/tax-parameters/copy?year=2027";
    let answer = admin.post_from(list, copy, &[]).await;
    assert_eq!(answer.location(), "/admin/tax-parameters?year=2028");
    let copied = site.number(count).await;
    assert_eq!(
        copied,
        site.number("SELECT count(*) FROM tax_parameters WHERE year = 2027")
            .await
    );
    let row = "SELECT value::text || ' ' || is_estimate FROM tax_parameters
               WHERE year = 2028 AND key = 'flat_tax_rate'";
    assert_eq!(site.text(row).await, "31.4000 true");
    // A second time: nothing changes.
    accepted(
        &mut admin,
        "/admin/tax-parameters/2028-flat_tax_rate",
        &[("value", "5")],
    )
    .await;
    admin.post_from(list, copy, &[]).await;
    assert_eq!(site.text(row).await, "5.0000 false");

    // The page goes away with the modules, and follows those that stay.
    let loan_only = ModuleSwitches {
        rental: false,
        income_tax: false,
        loan: true,
    };
    db::settings::save(&site.db, Lang::En, loan_only)
        .await
        .unwrap();
    assert_eq!(admin.get(address).await.status, StatusCode::NOT_FOUND);
    let page = plain(&admin.get(list).await.body);
    assert!(page.contains("debt") && !page.contains("rental"), "{page}");
    let none = ModuleSwitches {
        loan: false,
        ..loan_only
    };
    db::settings::save(&site.db, Lang::En, none).await.unwrap();
    assert_eq!(admin.get(list).await.status, StatusCode::NOT_FOUND);
    assert!(
        !admin
            .get("/admin")
            .await
            .body
            .contains("/admin/tax-parameters")
    );
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_price_history_is_reset_for_the_chosen_assets_only(db: PgPool) {
    let site = Site::ready(db).await;
    sqlx::raw_sql(
        "INSERT INTO assets (id, name, kind, asset_class, region) OVERRIDING SYSTEM VALUE
             VALUES (1, 'One', 'stock', 'stocks', 'world'), (2, 'Two', 'stock', 'stocks', 'world');
         INSERT INTO daily_prices (asset_id, date, price, currency, source)
             SELECT a, d::date, 10, 'EUR', 'manual' FROM generate_series(1, 2) a,
             generate_series('2026-12-01'::date, '2026-12-03', '1 day') d;
         INSERT INTO prices (asset_id, priced_at, price, source) VALUES (1, now(), 10, 'manual');",
    )
    .execute(&site.db)
    .await
    .unwrap();
    let mut admin = site.logged_in(1).await;
    let address = "/admin/price-history/reset";
    let answer = admin.post(address, &[]).await;
    assert!(answer.body.contains("Choose at least one asset"));
    admin.post(address, &[("asset", "1")]).await;
    assert_eq!(
        site.number("SELECT count(*) FROM daily_prices WHERE asset_id = 1")
            .await,
        0
    );
    assert_eq!(
        site.number("SELECT count(*) FROM daily_prices WHERE asset_id = 2")
            .await,
        3
    );
    assert_eq!(site.number("SELECT count(*) FROM prices").await, 1);
    let delete = "/admin/daily-prices/2-2026-12-02/delete";
    accepted(&mut admin, delete, &[]).await;
    assert_eq!(site.number("SELECT count(*) FROM daily_prices").await, 2);
    assert_eq!(admin.get(delete).await.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_skipped_entry_can_come_back(db: PgPool) {
    let site = Site::ready(db).await;
    let id = site.entry("Groceries", "2026-12", "50").await;
    let mut admin = site.logged_in(1).await;
    let path = format!("/admin/budget-entries/{id}/restore");
    let status = "SELECT status FROM budget_entries";
    // Only a skipped one.
    admin.post_from("/admin/budget-entries", &path, &[]).await;
    assert_eq!(site.text(status).await, "actual");
    sqlx::query("UPDATE budget_entries SET status = 'skipped'")
        .execute(&site.db)
        .await
        .unwrap();
    admin.post_from("/admin/budget-entries", &path, &[]).await;
    assert_eq!(site.text(status).await, "expected");
}

fn png(side: u32) -> Vec<u8> {
    let picture = image::RgbaImage::from_pixel(side, side, image::Rgba([10, 120, 60, 255]));
    let mut file = Cursor::new(Vec::new());
    picture
        .write_to(&mut file, image::ImageFormat::Png)
        .unwrap();
    file.into_inner()
}

/// Sends a form with a file, as a browser does.
async fn upload(
    browser: &mut Browser,
    path: &str,
    fields: &[(&str, &str)],
    file: &[u8],
) -> common::Answer {
    let token = browser.token(path).await;
    let mut body = Vec::new();
    for (name, value) in fields.iter().chain(&[("csrf_token", token.as_str())]) {
        let part =
            format!("--x\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n");
        body.extend(part.into_bytes());
    }
    body.extend(
        b"--x\r\nContent-Disposition: form-data; name=\"logo_file\"; filename=\"a.svg\"\r\n\r\n",
    );
    body.extend(file);
    body.extend(b"\r\n--x--\r\n");
    let kind = "multipart/form-data; boundary=x";
    browser
        .send_bytes(Method::POST, path, &[("content-type", kind)], body)
        .await
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_logo_is_drawn_again_shown_and_removed(db: PgPool) {
    let site = Site::ready(db).await;
    let id = site
        .subscription("Music", "2026-01", 5, "monthly", "10")
        .await;
    let mut admin = site.logged_in(1).await;
    let address = format!("/admin/subscriptions/{id}");
    for (file, reason) in [
        (
            b"<svg xmlns='http://www.w3.org/2000/svg'/>".to_vec(),
            "Format not accepted",
        ),
        (png(32), "between 64 and 1024"),
        (vec![0; 300 * 1024], "larger than 200 KB"),
    ] {
        let answer = upload(&mut admin, &address, &[], &file).await;
        assert_eq!(answer.status, StatusCode::OK);
        assert!(plain(&answer.body).contains(reason), "{reason}");
    }
    let answer = upload(&mut admin, &address, &[("icon_choice", "auto")], &png(128)).await;
    assert_eq!(
        answer.status,
        StatusCode::SEE_OTHER,
        "{}",
        plain(&answer.body)
    );
    let hash = site.text("SELECT hash FROM logos").await;
    let link = format!("/icons/{hash}");
    let page = admin.get("/budget/subscriptions").await.body;
    assert!(page.contains(&link));
    let logo = admin.get(&link).await;
    assert_eq!(logo.headers["content-type"], "image/png");
    assert!(
        site.browser()
            .get(&link)
            .await
            .location()
            .starts_with("/login")
    );

    accepted(&mut admin, &address, &[("remove_logo", "on")]).await;
    assert_eq!(site.number("SELECT count(*) FROM logos").await, 0);
    assert_eq!(admin.get(&link).await.status, StatusCode::NOT_FOUND);

    // Without the token of the form, the file is not even read.
    let kind = "multipart/form-data; boundary=x";
    let body =
        "--x\r\nContent-Disposition: form-data; name=\"icon_choice\"\r\n\r\nauto\r\n--x--\r\n";
    let answer = admin
        .send(
            Method::POST,
            &address,
            &[("content-type", kind)],
            body.to_owned(),
        )
        .await;
    assert_eq!(answer.status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn an_account_locked_by_wrong_passwords_can_be_unlocked(db: PgPool) {
    let site = Site::ready(db).await;
    let mut stranger = site.browser();
    stranger.address = "203.0.113.7".to_owned();
    for _ in 0..6 {
        stranger.login("partner2", "wrong password").await;
    }
    stranger.login("a password typed as a name", "x").await;
    let right = common::PASSWORD_2;
    assert_ne!(
        stranger.login("partner2", right).await.status,
        StatusCode::SEE_OTHER
    );

    let mut admin = site.logged_in(1).await;
    let page = plain(&admin.get("/admin/logins").await.body);
    assert!(
        page.contains("partner2") && page.contains("203.0.113.7"),
        "{page}"
    );
    assert!(
        page.contains("Locked") && page.contains("Blocked"),
        "{page}"
    );
    assert!(!page.contains("a password typed"), "{page}");
    let id = site.number("SELECT max(id) FROM login_attempts").await;
    let path = format!("/admin/logins/{id}/unlock");
    admin.post_from("/admin/logins", &path, &[]).await;
    assert_eq!(
        stranger.login("partner2", right).await.status,
        StatusCode::SEE_OTHER
    );
    assert!(
        log(&site)
            .await
            .contains(&"unlocked logins 203.0.113.7".to_owned())
    );
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn an_unknown_object_is_not_found_and_odd_searches_are_harmless(db: PgPool) {
    let site = Site::ready(db).await;
    let mut admin = site.logged_in(1).await;
    for route in web::all_routes().infos() {
        if !route.admin_only || !route.methods.contains(&Method::GET) {
            continue;
        }
        if route.path.contains('{') {
            for key in ["999999", "x", "-1", "%00", "2026-x", "99999999999999999999"] {
                let path = route.path.replace("{key}", key).replace("{id}", key);
                let status = admin.get(&path).await.status;
                let is_right = [StatusCode::NOT_FOUND, StatusCode::BAD_REQUEST].contains(&status);
                assert!(is_right, "{path}: {status}");
            }
        } else {
            let query = "?page=99999999999&search=%25%27%22&year=x&asset=x&account=x&user=x&month=x\
                         &status=x&outcome=x&subject=x&update_category=x&module=x&currency=x";
            let path = format!("{}{query}", route.path);
            assert_eq!(admin.get(&path).await.status, StatusCode::OK, "{path}");
        }
    }
}
