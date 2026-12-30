#![allow(clippy::unwrap_used, clippy::expect_used)]
//! What the reading tools answer: the figures of the pages, and nothing is written. Each call
//! goes through the real server, with the restricted database role.

mod agent_support;
mod common;

use agent_support::Agent;
use common::{Browser, plain};
use serde_json::{Value, json};
use sqlx::PgPool;

/// "1234.5" as the English page writes it.
fn money(value: &Value) -> String {
    let text = value.as_str().unwrap_or_else(|| panic!("{value}"));
    let amount: rust_decimal::Decimal = text.parse().unwrap();
    pecule::i18n::Lang::En.money(amount)
}

async fn page(browser: &mut Browser, path: &str) -> String {
    plain(&browser.get(path).await.body)
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_household_is_described_as_it_is(db: PgPool) {
    let agent = Agent::new(db).await;
    let household = agent.call("household", json!({})).await;
    assert_eq!(household["today"], "2026-07-21");
    assert_eq!(
        household["members"],
        json!(["partner1", "partner2", "shared", "all"])
    );
    assert_eq!(
        household["simulators"],
        json!(["rental", "income_tax", "loan"])
    );
    assert_eq!(household["rights"]["propose_changes"], true);
    agent.close().await;
}

/// 2,500 comes in, 412.35 is spent, and a subscription of 10.99 is still expected.
#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_budget_has_the_figures_of_the_pages_and_nothing_is_written(db: PgPool) {
    let agent = Agent::new(db).await;
    agent.fill().await;
    let first = agent.call("budget_month", json!({})).await;
    let month = &first;
    assert_eq!(month["month"], "2026-07");
    assert_eq!(month["actual"]["balance"], "2087.65");
    assert_eq!(month["expected"]["balance"], "2076.66");
    let entries = month["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[1]["effect"], "-412.35");
    // The page would create the expected entry: the tool only tells it.
    assert_eq!(entries[2]["status"], "expected_not_created_yet");
    assert_eq!(entries[2]["number"], Value::Null);
    assert_eq!(
        agent
            .site
            .number("SELECT count(*) FROM budget_entries")
            .await,
        3
    );

    let shared = agent
        .call("budget_month", json!({"member": "SHARED"}))
        .await;
    assert_eq!(shared["actual"]["balance"], "-412.35");
    // Without any income, a rate means nothing.
    assert_eq!(shared["actual"]["savings_rate"], Value::Null);

    let mut browser = agent.site.logged_in(2).await;
    let shown = page(&mut browser, "/budget/month/2026-07").await;
    for (what, figure) in [
        ("actual", "balance"),
        ("expected", "balance"),
        ("actual", "debits"),
    ] {
        let figure = money(&month[what][figure]);
        assert!(shown.contains(&figure), "{what} {figure}: {shown}");
    }
    // Then created by the worker: same totals.
    let mut connection = agent.site.db.acquire().await.unwrap();
    let july = "2026-07-01".parse().unwrap();
    let report = pecule::db::budget::entries::sync_month(&mut connection, july).await;
    assert_eq!(report.unwrap().created, 1);
    drop(connection);
    let again = agent
        .call("budget_month", json!({"month": "2026-07"}))
        .await;
    assert_eq!(again["entries"][2]["status"], "expected");
    for part in ["actual", "expected"] {
        assert_eq!(again[part], first[part]);
    }

    let year = agent.call("budget_year", json!({"year": "2026"})).await;
    assert_eq!(year["month_count"], 7);
    let sections = year["sections"].as_array().unwrap();
    let groups = sections
        .iter()
        .flat_map(|part| part["groups"].as_array().unwrap());
    let categories = groups.flat_map(|group| group["categories"].as_array().unwrap());
    let groceries = categories.clone().find(|line| line["name"] == "Groceries");
    let groceries = groceries.unwrap();
    // 398.10 + 412.35 = 810.45, over 7 months: 115.78.
    assert_eq!(groceries["total"], "810.45");
    assert_eq!(groceries["average"], "115.78");
    assert_eq!(groceries["months"][5], "398.10");
    assert_eq!(groceries["months"][0], Value::Null);
    let shown = page(&mut browser, "/budget/year/2026").await;
    for line in categories.filter(|line| !line["total"].is_null()) {
        assert!(
            shown.contains(money(&line["total"]).trim_start_matches('\u{20ac}')),
            "{line}: {shown}"
        );
    }

    let list = agent
        .call("subscriptions", json!({"member": "partner1"}))
        .await;
    assert_eq!(list["per_month"], "10.99");
    assert_eq!(list["per_year"], "131.88");
    assert_eq!(list["subscriptions"][0]["next_payment"], "2026-08-05");
    let nobody = agent
        .call("subscriptions", json!({"member": "partner2"}))
        .await;
    assert_eq!(nobody["subscriptions"], json!([]));
    agent.close().await;
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_wealth_has_the_figures_of_the_page(db: PgPool) {
    let agent = Agent::new(db).await;
    agent.fill().await;
    let wealth = agent.call("wealth", json!({})).await;
    // 10 shares at 50, bought at 40, and 1,000 of savings.
    assert_eq!(wealth["total_eur"], "1500.00");
    assert_eq!(
        wealth["gain_eur"],
        json!({"amount": "100.00", "percentage": "25"})
    );
    assert_eq!(wealth["is_complete"], true);
    let mut browser = agent.site.logged_in(2).await;
    let shown = page(&mut browser, "/wealth").await;
    assert!(shown.contains(&money(&wealth["total_eur"])));
    for axis in wealth["allocation"].as_object().unwrap().values() {
        let axis = axis.as_array().unwrap().iter();
        let total: rust_decimal::Decimal = axis
            .map(|part| {
                part["amount"]
                    .as_str()
                    .unwrap()
                    .parse::<rust_decimal::Decimal>()
            })
            .map(Result::unwrap)
            .sum();
        assert_eq!(total.to_string(), "1500.00");
    }

    // An asset in dollars without a rate: not in the total, and the answer says so.
    agent
        .run(
            "INSERT INTO assets (name, kind, currency, asset_class, region, last_price, \
                  last_price_at, last_price_source) \
              VALUES ('Dollars', 'stock', 'USD', 'stocks', 'north_america', 10, \
                  '2026-07-21T09:00:00Z', 'manual')",
        )
        .await;
    agent
        .run(
            "INSERT INTO holdings (account_id, asset_id, quantity, average_cost) \
              SELECT a.id, s.id, 3, 10 FROM accounts a, assets s \
              WHERE a.name = 'My PEA' AND s.name = 'Dollars'",
        )
        .await;
    let wealth = agent.call("wealth", json!({"member": "partner1"})).await;
    assert_eq!(wealth["total_eur"], "500.00");
    assert_eq!(wealth["is_complete"], false);
    assert_eq!(wealth["unconverted"], json!({"USD": "30.00"}));

    for period in ["7d", "1m", "3m", "1y", "ytd", "all"] {
        let curve = agent
            .call("wealth_history", json!({"period": period}))
            .await;
        assert_eq!(curve["period"], period);
    }
    let asset = agent
        .call("asset", json!({"id": "1", "period": "all"}))
        .await;
    assert_eq!(asset["value_eur"], "500.00");
    assert_eq!(asset["price"], "50.000000");
    agent.close().await;
}

type Form<'a> = &'a [(&'a str, &'a str)];

/// Saves the example of a page, and returns the number of the scenario.
async fn save(browser: &mut Browser, module: &str, fields: Form<'_>) -> String {
    let path = format!("/{module}/scenarios/new");
    let answer = browser
        .post_from(&format!("/{module}"), &path, fields)
        .await;
    assert_eq!(answer.status, 303, "{}", plain(&answer.body));
    let number = answer.location().split(['/', '?']).nth(3).unwrap();
    number.to_owned()
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_scenarios_have_the_figures_of_their_pages(db: PgPool) {
    let agent = Agent::new(db).await;
    let mut browser = agent.site.logged_in(1).await;
    let mut rental: Vec<(&str, &str)> = pecule::simulators::rental::FIELDS
        .iter()
        .map(|field| (field.name.as_str(), field.example))
        .collect();
    rental.extend([("year", "2026"), ("name", "Studio")]);
    let income_tax = [
        ("name", "Couple"),
        ("year", "2026"),
        ("filing", "couple"),
        ("partner1_taxable_salary", "32000"),
        ("partner1_work_expenses_mode", "flat"),
        ("partner2_taxable_salary", "24000"),
        ("partner2_work_expenses_mode", "flat"),
    ];
    let loan = [
        ("name", "House"),
        ("situation", "new"),
        ("loan_kind", "mortgage"),
        ("solve_for", "monthly_payment"),
        ("current_solve_for", "monthly_payment"),
        ("principal", "200000"),
        ("duration", "20"),
        ("duration_unit", "years"),
        ("rate", "3.60"),
        ("insurance_mode", "initial_capital"),
        ("current_insurance_mode", "amount"),
        ("insurance_rate", "0.30"),
        ("insurance_amount", "50"),
        ("insurance_required", "on"),
        ("prepayment_keeps", "monthly_payment"),
        ("prepayment_fee_mode", "legal"),
        ("rent_share_counted", "70"),
    ];
    let cases: [(&str, &str, Form); 3] = [
        ("rental", "rental", &rental),
        ("income_tax", "income-tax", &income_tax),
        ("loan", "loan", &loan),
    ];
    for (module, address, fields) in cases {
        let id = save(&mut browser, address, fields).await;
        let list = agent.call("scenarios", json!({"module": module})).await;
        let listed = &list["scenarios"][0];
        assert_eq!(listed["state"], "calculated", "{list}");
        let one = agent
            .call("scenario", json!({"module": module, "id": id}))
            .await;
        assert_eq!(one["state"], "calculated");
        assert!(
            one["results"].is_object() && one["inputs"].is_array(),
            "{one}"
        );
        // Every main figure of the list is on the page of the scenario.
        let shown = page(&mut browser, &format!("/{address}/scenarios/{id}")).await;
        let mut amounts = Vec::new();
        collect_amounts(listed, &mut amounts);
        assert!(!amounts.is_empty(), "{listed}");
        for amount in amounts {
            let amount: rust_decimal::Decimal = amount.parse().unwrap();
            let lang = pecule::i18n::Lang::En;
            let written = [
                lang.money(amount),
                lang.money(amount.abs()),
                lang.whole_money(amount),
            ];
            assert!(
                written.iter().any(|text| shown.contains(text)),
                "{module} {amount}\n{shown}"
            );
        }
        let unknown = agent
            .refused("scenario", json!({"module": module, "id": 999}))
            .await;
        assert!(unknown.contains("999"), "{unknown}");
    }
    // 200,000 over 20 years at 3.6 %, and 50 a month of insurance.
    let loan = agent
        .call("scenario", json!({"module": "loan", "id": 3}))
        .await;
    assert!(loan.to_string().contains("1220.22"), "{loan}");
    agent.close().await;
}

/// The amounts, anywhere in a value.
fn collect_amounts(value: &Value, amounts: &mut Vec<String>) {
    match value {
        Value::String(text) => {
            // Shorter ones are durations and rates.
            if text.len() > 3 && text.parse::<rust_decimal::Decimal>().is_ok() {
                amounts.push(text.clone());
            }
        }
        Value::Array(all) => all.iter().for_each(|value| collect_amounts(value, amounts)),
        Value::Object(all) => all
            .values()
            .for_each(|value| collect_amounts(value, amounts)),
        _ => {}
    }
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_administration_shows_its_lists_and_no_account(db: PgPool) {
    let agent = Agent::new(db).await;
    agent.fill().await;
    agent
        .run("UPDATE users SET username = 'login.' || username")
        .await;
    for (section, name) in [
        ("members", "partner1"),
        ("categories", "Groceries"),
        ("recurring_entries", "Subscriptions"),
        ("assets", "World"),
        ("tax_parameters", "CGI"),
        ("accounts", "Example Bank"),
    ] {
        let list = agent
            .call("administration", json!({"section": section}))
            .await;
        let text = list.to_string();
        assert!(text.contains(name), "{section}: {text}");
        assert!(!text.contains("login."), "a user name in {section}: {text}");
        assert_eq!(list["page"], 1);
    }
    let arguments = json!({"section": "categories", "search": "GROCER"});
    let found = agent.call("administration", arguments).await;
    assert_eq!(found["total"], 1);
    let first = json!({"section": "tax_parameters", "search": "2026"});
    let first = agent.call("administration", first).await;
    let second = json!({"section": "tax_parameters", "search": "2026", "page": 2});
    let second = agent.call("administration", second).await;
    let count = |page: &Value| page["rows"].as_array().unwrap().len();
    assert_eq!(count(&first), 50);
    assert_eq!(
        count(&first) + count(&second),
        first["total"].as_u64().unwrap() as usize
    );
    agent.close().await;
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_bad_parameter_is_explained(db: PgPool) {
    let agent = Agent::new(db).await;
    for (tool, arguments, expected) in [
        ("budget_month", json!({"month": "July"}), "YYYY-MM"),
        (
            "budget_month",
            json!({"member": "nobody"}),
            "partner1, partner2, shared",
        ),
        ("budget_year", json!({"year": "12"}), "year"),
        (
            "wealth_history",
            json!({"period": "2w"}),
            "7d, 1m, 3m, 1y, ytd",
        ),
        ("asset", json!({}), "id"),
        ("asset", json!({"id": 99}), "99"),
        (
            "scenarios",
            json!({"module": "budget"}),
            "rental, income_tax",
        ),
        ("scenario", json!({"module": "loan"}), "id"),
        (
            "administration",
            json!({"section": "users"}),
            "members, categories",
        ),
        (
            "administration",
            json!({"section": "members", "page": 9}),
            "page",
        ),
        ("budget_month", json!({"month": 5}), "month"),
        ("my_proposals", json!({"proposal": 12}), "12"),
    ] {
        let message = agent.refused(tool, arguments.clone()).await;
        assert!(message.contains(expected), "{tool} {arguments}: {message}");
    }
    agent.close().await;
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_module_switched_off_does_not_exist(db: PgPool) {
    let agent = Agent::new(db).await;
    agent.set_modules(false).await;
    let household = agent.call("household", json!({})).await;
    assert_eq!(household["simulators"], json!([]));
    let forms = agent.call("forms", json!({})).await.to_string();
    let sections = agent.call("administration", json!({})).await.to_string();
    for hidden in ["scenario", "tax_parameter"] {
        assert!(!forms.contains(hidden) && !sections.contains(hidden));
    }
    for module in ["rental", "income_tax", "loan"] {
        agent.refused("scenarios", json!({"module": module})).await;
        agent
            .refused("scenario", json!({"module": module, "id": 1}))
            .await;
        let form = format!("{module}_scenario");
        agent.refused("forms", json!({"form": form})).await;
        agent
            .refused("propose", json!({"form": form, "values": {"name": "x"}}))
            .await;
    }
    agent
        .refused("administration", json!({"section": "tax_parameters"}))
        .await;
    agent.close().await;
}

/// Every tool and every form, in both languages.
#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn everything_answers_in_both_languages(db: PgPool) {
    let agent = Agent::new(db).await;
    agent.fill().await;
    for lang in ["fr", "en"] {
        agent.set_language(lang).await;
        assert_eq!(agent.call("household", json!({})).await["language"], lang);
        for tool in [
            "budget_month",
            "budget_year",
            "subscriptions",
            "wealth",
            "my_proposals",
        ] {
            agent.call(tool, json!({})).await;
        }
        let forms = agent.call("forms", json!({})).await;
        let forms = forms["forms"].as_array().unwrap();
        assert_eq!(forms.len(), 12);
        for form in forms {
            let form = agent.call("forms", json!({"form": form["form"]})).await;
            let text = form.to_string();
            // A key without a text would show its own name.
            assert!(
                !text.contains("agent.") && !text.contains("form."),
                "{text}"
            );
        }
    }
    agent.close().await;
}
