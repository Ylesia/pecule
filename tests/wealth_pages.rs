#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Dashboard, account and asset pages, and their forms. Today is 21 July 2026.

mod common;

use axum::http::{Method, StatusCode};
use common::{Browser, Site, plain};
use pecule::db;
use sqlx::PgPool;

/// An account of Partner1 with two holdings, one of them in dollars, and a shared savings book.
struct Example {
    site: Site,
    account: i64,
    savings: i64,
    world: i64,
    dollars: i64,
}

impl Example {
    async fn new(db: PgPool) -> Self {
        let site = Site::in_july_2026(db).await;
        let asset = |name: &str, currency: &str, region: &str, price: &str| {
            format!(
                "INSERT INTO assets (name, kind, currency, asset_class, region, last_price, \
                     last_price_at, last_price_source) \
                 VALUES ('{name}', 'stock', '{currency}', 'stocks', '{region}', {price}, \
                     '2026-07-21T09:00:00Z', 'manual') RETURNING id"
            )
        };
        let account = |name: &str, kind: &str, member: &str, mode: &str| {
            format!(
                "INSERT INTO accounts (name, kind, institution, owner_id, tracking_mode) \
                 SELECT '{name}', '{kind}', 'Example Bank', id, '{mode}' FROM members \
                 WHERE COALESCE(name, 'Shared') = '{member}' RETURNING id"
            )
        };
        let world = site.number(&asset("World", "EUR", "world", "50")).await;
        let dollars = site
            .number(&asset("Dollars & Co", "USD", "north_america", "110"))
            .await;
        let pea = site
            .number(&account("My PEA", "pea", "Partner1", "holdings"))
            .await;
        let savings = site
            .number(&account(
                "Savings",
                "savings_book",
                "Shared",
                "manual_balance",
            ))
            .await;
        let example = Self {
            site,
            account: pea,
            savings,
            world,
            dollars,
        };
        example
            .run(&format!(
                "INSERT INTO holdings (account_id, asset_id, quantity, average_cost) \
                 VALUES ({pea}, {world}, 10, 40), ({pea}, {dollars}, 2, 100)"
            ))
            .await;
        example
            .run(&format!(
                "INSERT INTO manual_balances (account_id, date, value) \
                 VALUES ({savings}, '2026-06-30', 1000)"
            ))
            .await;
        example
    }

    async fn run(&self, sql: &str) {
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .execute(&self.site.db)
            .await
            .unwrap();
    }

    async fn add_rate(&self) {
        self.run(
            "INSERT INTO exchange_rates (currency, date, rate) VALUES ('USD', '2026-07-20', 1.1)",
        )
        .await;
    }
}

async fn text(browser: &mut Browser, path: &str) -> String {
    let answer = browser.get(path).await;
    assert_eq!(answer.status, StatusCode::OK, "{path}");
    plain(&answer.body)
}

#[track_caller]
fn assert_says(text: &str, expected: &[&str]) {
    for part in expected {
        assert!(text.contains(part), "\"{part}\" is not in: {text}");
    }
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn nothing_typed_yet(db: PgPool) {
    let site = Site::in_july_2026(db).await;
    let mut browser = site.logged_in(2).await;
    let page = text(&mut browser, "/wealth").await;
    assert_says(
        &page,
        &["No account for now.", "Nothing to divide for now."],
    );
    let page = text(&mut browser, "/wealth?member=1&axis=wrong&period=wrong").await;
    assert_says(&page, &["\u{20ac}0.00"]);
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_currency_without_a_rate_stays_out_of_the_total(db: PgPool) {
    let example = Example::new(db).await;
    let mut browser = example.site.logged_in(1).await;
    let page = text(&mut browser, "/wealth").await;
    assert_says(
        &page,
        &[
            "\u{20ac}1,500.00",
            "Not counted:",
            "220.00 USD (no exchange rate)",
        ],
    );
    assert_says(
        &text(&mut browser, "/").await,
        &["\u{20ac}1,500.00", "partial total"],
    );

    // 220 USD at 1.10 are 200 euros.
    example.add_rate().await;
    let page = text(&mut browser, "/wealth").await;
    assert_says(
        &page,
        &["\u{20ac}1,700.00", "reference rate of 20 Jul 2026"],
    );
    assert!(!page.contains("Not counted:"), "{page}");
    assert!(!text(&mut browser, "/").await.contains("partial total"));
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_dashboard_follows_the_choices(db: PgPool) {
    let example = Example::new(db).await;
    example.add_rate().await;
    let mut browser = example.site.logged_in(1).await;
    let partner1 = example
        .site
        .number("SELECT id FROM members WHERE name = 'Partner1'")
        .await;
    let query = format!("member={partner1}&axis=currency&period=1y");
    let page = text(&mut browser, &format!("/wealth?{query}")).await;
    assert_says(
        &page,
        &["Total \u{b7} Partner1", "\u{20ac}700.00", "71.4%", "28.6%"],
    );
    // The account of the other member is not in the list.
    assert!(!page.contains("Savings"), "{page}");

    // The part replaced by HTMX keeps the choices in its links, and is not a whole page.
    let part = browser
        .send(
            Method::GET,
            &format!("/wealth/dashboard?{query}"),
            &[("hx-request", "true")],
            String::new(),
        )
        .await;
    assert!(part.body.contains("id=\"dashboard\""));
    assert!(!part.body.contains("<html"));
    assert!(part.body.contains("axis=currency"));
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_curve_needs_two_days(db: PgPool) {
    let example = Example::new(db).await;
    let mut browser = example.site.logged_in(1).await;
    let address = format!("/wealth/accounts/{}", example.account);
    let page = browser.get(&address).await.body;
    assert!(plain(&page).contains("The history is being built"));
    assert!(!page.contains("curve-data"));

    example.add_rate().await;
    example
        .run(&format!(
            "INSERT INTO snapshots (account_id, date, value_eur) \
             VALUES ({0}, '2026-07-01', 600), ({0}, '2026-07-10', 650)",
            example.account
        ))
        .await;
    let page = browser.get(&address).await.body;
    assert_says(
        &plain(&page),
        &[
            "+\u{20ac}100.00 (+16.7%) since 1 Jul 2026",
            "Table of values",
        ],
    );
    let data = page.split("id=\"curve-data\">").nth(1).unwrap();
    let data: serde_json::Value =
        serde_json::from_str(data.split("</script>").next().unwrap()).unwrap();
    assert_eq!(data["points"].as_array().unwrap().len(), 3);
    assert_eq!(data["points"][2]["value"], "700.00");
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_holding_is_added_changed_and_deleted(db: PgPool) {
    let example = Example::new(db).await;
    let site = &example.site;
    let mut browser = site.logged_in(1).await;
    let other = site
        .number(
            "INSERT INTO assets (name, kind, asset_class, region) \
             VALUES ('Other <b>', 'etf', 'stocks', 'world') RETURNING id",
        )
        .await
        .to_string();
    let new = format!("/wealth/accounts/{}/holdings/new", example.account);
    let world = example.world.to_string();
    for (asset, quantity, cost, error) in [
        (&world, "1", "1", "This asset is already in the account"),
        (&other, "0", "1", "The quantity must be above zero."),
        (&other, "1", "-1", "The average cost cannot be negative."),
    ] {
        let fields = [
            ("asset", asset.as_str()),
            ("quantity", quantity),
            ("average_cost", cost),
        ];
        let answer = browser.post(&new, &fields).await;
        assert_eq!(answer.status, StatusCode::OK);
        assert_says(&plain(&answer.body), &[error]);
    }
    let fields = [
        ("asset", other.as_str()),
        ("quantity", "1.5"),
        ("average_cost", "0"),
    ];
    let answer = browser.post(&new, &fields).await;
    assert_eq!(
        answer.location(),
        format!("/wealth/accounts/{}", example.account)
    );
    let page = browser.get(answer.location()).await.body;
    assert!(page.contains("Holding saved: Other &#60;b&#62;."), "{page}");

    let id = site
        .number(&format!("SELECT id FROM holdings WHERE asset_id = {other}"))
        .await;
    let fields = [
        ("asset", other.as_str()),
        ("quantity", "2"),
        ("average_cost", "3.5"),
    ];
    browser
        .post(&format!("/wealth/holdings/{id}/edit"), &fields)
        .await;
    let saved = format!(
        "SELECT trim_scale(quantity) || '/' || trim_scale(average_cost) FROM holdings \
         WHERE id = {id}"
    );
    assert_eq!(site.text(&saved).await, "2/3.5");

    let delete = format!("/wealth/holdings/{id}/delete");
    assert_says(
        &text(&mut browser, &delete).await,
        &["Delete this holding?"],
    );
    browser.post(&delete, &[]).await;
    assert_eq!(browser.get(&delete).await.status, StatusCode::NOT_FOUND);

    // An account valued by hand has no holding.
    let wrong = format!("/wealth/accounts/{}/holdings/new", example.savings);
    assert_eq!(browser.get(&wrong).await.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_balance_is_added_replaced_and_corrected(db: PgPool) {
    let example = Example::new(db).await;
    let site = &example.site;
    let mut browser = site.logged_in(2).await;
    let address = format!("/wealth/accounts/{}", example.savings);
    for (value, message) in [
        (
            "1,200.00",
            "Balance of 21 Jul 2026 saved: \u{20ac}1,200.00.",
        ),
        (
            "-5",
            "Balance of 21 Jul 2026 replaced: \u{2212}\u{20ac}5.00.",
        ),
    ] {
        let fields = [("balance", value), ("date", "2026-07-21"), ("note", "")];
        let answer = browser.post(&address, &fields).await;
        assert_says(&text(&mut browser, answer.location()).await, &[message]);
    }
    assert_eq!(site.number("SELECT count(*) FROM manual_balances").await, 2);

    let wrong = [("balance", "abc"), ("date", "1899-12-31"), ("note", "kept")];
    let answer = browser.post(&address, &wrong).await;
    assert_eq!(answer.status, StatusCode::OK);
    assert!(answer.body.contains("value=\"abc\"") && answer.body.contains("value=\"kept\""));
    assert_eq!(answer.body.matches("error-text").count(), 2);

    // A correction keeps its date, whatever is sent.
    let id = site.number("SELECT min(id) FROM manual_balances").await;
    let fields = [
        ("balance", "999"),
        ("date", "2020-01-01"),
        ("note", "Corrected"),
    ];
    browser
        .post(&format!("{address}?balance={id}"), &fields)
        .await;
    let saved =
        format!("SELECT date || ' ' || value || ' ' || note FROM manual_balances WHERE id = {id}");
    assert_eq!(site.text(&saved).await, "2026-06-30 999.00 Corrected");

    browser
        .post(&format!("/wealth/balances/{id}/delete"), &[])
        .await;
    assert_eq!(site.number("SELECT count(*) FROM manual_balances").await, 1);

    // The value of an account with holdings is calculated.
    let answer = browser
        .post_from(
            &address,
            &format!("/wealth/accounts/{}", example.account),
            &wrong,
        )
        .await;
    assert_eq!(answer.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn contributions_follow_the_opening_amount(db: PgPool) {
    let example = Example::new(db).await;
    let site = &example.site;
    let mut browser = site.logged_in(1).await;
    let new = format!("/wealth/accounts/{}/contributions/new", example.savings);
    assert!(
        browser
            .get(&new)
            .await
            .body
            .contains("value=\"2026-07-21\"")
    );
    for (kind, amount, date, expected) in [
        ("opening_amount", "800", "2026-01-01", ""),
        ("withdrawal", "50.5", "2026-03-01", ""),
        ("contribution", "0", "2026-03-01", "Type a positive amount"),
        (
            "opening_amount",
            "5",
            "2025-01-01",
            "already has an opening amount",
        ),
        (
            "contribution",
            "5",
            "2025-12-31",
            "The opening amount is on 1 Jan 2026",
        ),
        ("gift", "5", "2026-03-01", "choice"),
    ] {
        let fields = [
            ("kind", kind),
            ("amount", amount),
            ("date", date),
            ("label", ""),
        ];
        let answer = browser.post(&new, &fields).await;
        if expected.is_empty() {
            assert_eq!(
                answer.status,
                StatusCode::SEE_OTHER,
                "{}",
                plain(&answer.body)
            );
        } else {
            assert_says(&plain(&answer.body), &[expected]);
        }
    }
    let kept = "SELECT string_agg(amount::text, ' ' ORDER BY date) FROM contributions";
    assert_eq!(site.text(kept).await, "800.00 -50.50");
    // 1,000 on 30 June against 749.50 put in.
    let page = text(
        &mut browser,
        &format!("/wealth/accounts/{}", example.savings),
    )
    .await;
    assert_says(&page, &["\u{20ac}749.50", "+\u{20ac}250.50 (+33.4%)"]);

    // A withdrawal is typed, and shown again, without its sign.
    let id = site.number("SELECT max(id) FROM contributions").await;
    let edit = format!("/wealth/contributions/{id}/edit");
    assert!(browser.get(&edit).await.body.contains("value=\"50.50\""));
    browser
        .post(&format!("/wealth/contributions/{id}/delete"), &[])
        .await;
    assert_eq!(site.text(kept).await, "800.00");
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_price_is_typed_by_hand(db: PgPool) {
    let example = Example::new(db).await;
    let site = &example.site;
    let mut browser = site.logged_in(1).await;
    let price = format!("/wealth/assets/{}/price", example.world);
    let answer = browser.post(&price, &[("price", "-1")]).await;
    assert_says(&plain(&answer.body), &["The price cannot be negative."]);
    let back = format!("{price}?account={}", example.account);
    let answer = browser.post(&back, &[("price", "60.123456")]).await;
    assert_eq!(
        answer.location(),
        format!("/wealth/accounts/{}", example.account)
    );
    // Kept in the history too, with the time of the page.
    let kept = "SELECT price || ' ' || source || ' ' || (priced_at = '2026-07-21T10:00:00Z') \
                FROM prices";
    assert_eq!(site.text(kept).await, "60.123456 manual true");
    assert_says(
        &text(&mut browser, &format!("/wealth/assets/{}", example.world)).await,
        &["60.12", "\u{20ac}601.23", "My PEA"],
    );
    let answer = browser
        .post(&format!("{price}?account=999"), &[("price", "1")])
        .await;
    assert_eq!(answer.location(), "/wealth");
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_pages_speak_french(db: PgPool) {
    let example = Example::new(db).await;
    example.run("UPDATE settings SET language = 'fr'").await;
    let mut browser = example.site.logged_in(1).await;
    let page = text(&mut browser, "/wealth").await;
    assert_says(
        &page,
        &[
            "Total du foyer",
            "1 500,00 \u{20ac}",
            "Commun",
            "(pas de taux)",
        ],
    );
    let page = text(&mut browser, &format!("/wealth/assets/{}", example.dollars)).await;
    assert_says(&page, &["PRU", "110,00", "non converti", "saisie manuelle"]);
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_demonstration_data_is_added_once(db: PgPool) {
    let site = Site::ready(db).await;
    assert!(db::wealth::demo::add(&site.db).await.unwrap());
    assert!(!db::wealth::demo::add(&site.db).await.unwrap());
    let mut browser = site.logged_in(1).await;
    let page = text(&mut browser, "/wealth?period=all&detail=1").await;
    assert_says(
        &page,
        &["Crypto wallet", "Partner2", "Life insurance", "Allocation"],
    );
    for (table, page) in [("accounts", "accounts"), ("assets", "assets")] {
        let ids: Vec<i64> =
            sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT id FROM {table}")))
                .fetch_all(&site.db)
                .await
                .unwrap();
        for id in ids {
            text(&mut browser, &format!("/wealth/{page}/{id}")).await;
        }
    }
}
