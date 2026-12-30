#![allow(clippy::unwrap_used, clippy::expect_used)]
//! What an agent proposes, and what an administrator does with it.

mod agent_support;
mod common;

use std::collections::BTreeMap;

use agent_support::{Agent, add};
use common::{Browser, plain};
use serde_json::{Map, Value, json};
use sqlx::PgPool;

const LIST: &str = "/admin/agent-proposals";

/// Every value of an example as an agent would send it: the inputs of a purchase.
fn rental() -> Map<String, Value> {
    let fields = pecule::simulators::rental::FIELDS.iter();
    let empty = ["purchase", ""];
    let owned = [
        "purchase_price",
        "purchase_date",
        "market_value",
        "letting_works",
        "letting_furniture",
        "works_done",
        "actual_purchase_costs",
        "was_main_home",
    ];
    let mut values: Map<_, _> = fields
        .filter(|field| !field.example.is_empty() && !empty.contains(&field.example))
        .filter(|field| !owned.contains(&field.name.as_str()))
        .filter(|field| !field.name.as_str().starts_with("loan"))
        .map(|field| (field.name.as_str().to_owned(), json!(field.example)))
        .collect();
    values.retain(|_, value| value != "on" && value != "false");
    values
}

struct Example {
    form: &'static str,
    /// Number of the object that exists.
    key: String,
    addition: Value,
    change: Value,
}

/// One object per form, and what to propose for it. JSON numbers, texts and names on purpose.
async fn examples(agent: &Agent) -> Vec<Example> {
    let site = &agent.site;
    agent.fill().await;
    for sql in [
        "INSERT INTO assets (name, kind, currency, asset_class, region)
         VALUES ('Free ETF', 'etf', 'EUR', 'stocks', 'world')",
        "INSERT INTO tax_parameters (year, key, value, source)
         SELECT 2031, key, value, 'Test' FROM tax_parameters
         WHERE year = 2026 AND key = 'micro_foncier_ceiling'",
        "INSERT INTO categories (name, group_id, direction, kind, sort_order)
         SELECT 'Invented', group_id, direction, kind, 99 FROM categories WHERE name = 'Leisure'",
    ] {
        agent.run(sql).await;
    }
    let recurring = site.recurring("Leisure", "2027-03", "yearly", "30").await;
    let mut examples = Vec::new();
    let mut example = |form, key: String, addition, change| {
        examples.push(Example {
            form,
            key,
            addition,
            change,
        });
    };
    let id = async |table: &str, name: &str| {
        let sql = format!("SELECT id FROM {table} WHERE name = '{name}'");
        site.number(&sql).await.to_string()
    };
    let entry = site.number("SELECT min(id) FROM budget_entries").await;
    example(
        "entry",
        entry.to_string(),
        json!({"amount": 45.90, "category": "Restaurants", "member": "shared", "month": "2026-07"}),
        json!({"amount": "41,50"}),
    );
    example(
        "subscription",
        id("subscriptions", "Music").await,
        json!({"name": "Films", "amount": "9,99", "category": "Subscriptions",
            "member": "Partner2", "first_payment_on": "2027-01-15"}),
        json!({"amount": 14.99, "name": "Radio"}),
    );
    example(
        "holding",
        site.number("SELECT min(id) FROM holdings")
            .await
            .to_string(),
        json!({"account": "My PEA", "asset": "Free ETF", "quantity": "1.234", "average_cost": "10,5"}),
        json!({"quantity": "2,5"}),
    );
    example(
        "balance",
        site.number("SELECT min(id) FROM manual_balances")
            .await
            .to_string(),
        json!({"account": "Savings", "balance": "5300", "date": "2026-07-20"}),
        json!({"balance": "5201,25"}),
    );
    example(
        "recurring_entry",
        recurring.to_string(),
        json!({"category": "Groceries", "amount": "12,50", "member": "Partner1",
            "frequency": "Monthly", "start_month": "2027-01"}),
        json!({"amount": "33,10", "end_month": "2028-03"}),
    );
    example(
        "category",
        id("categories", "Invented").await,
        json!({"name": "Another", "direction": "debit", "kind": "expense", "group": 1}),
        json!({"is_fixed_cost": true, "sort_order": 7}),
    );
    example(
        "account",
        id("accounts", "My PEA").await,
        json!({"name": "Second account", "kind": "CTO", "owner": "Partner1"}),
        json!({"institution": "Another Bank"}),
    );
    example(
        "asset",
        id("assets", "Free ETF").await,
        json!({"name": "Share", "kind": "stock", "asset_class": "stocks", "region": "france"}),
        json!({"last_price": "104,50"}),
    );
    example(
        "tax_parameter",
        "2031-micro_foncier_ceiling".to_owned(),
        json!({"year": 2032, "parameter": "micro_foncier_ceiling", "value": "17000"}),
        json!({"value": "18000,5"}),
    );
    let mut lodging = rental();
    lodging.insert("name".to_owned(), "Studio".into());
    lodging.insert("year".to_owned(), 2026.into());
    let scenarios = [
        (
            "rental_scenario",
            Value::Object(lodging),
            json!({"price": 160_000}),
        ),
        (
            "income_tax_scenario",
            json!({"name": "Family", "year": 2026, "filing": "couple",
                "partner1_taxable_salary": 30_000}),
            json!({"children": 1}),
        ),
        (
            "loan_scenario",
            json!({"name": "House", "principal": 150_000, "duration": 15, "rate": "3,5",
                "insurance_rate": "0.30"}),
            json!({"rate": 3.25}),
        ),
    ];
    for (form, addition, change) in scenarios {
        // The object to change is the one that is added first.
        example(form, String::new(), addition, change);
    }
    examples
}

/// Everything in the tables of the household, to see that nothing moved.
async fn photo(agent: &Agent) -> BTreeMap<&'static str, String> {
    let mut photo = BTreeMap::new();
    for table in pecule::agent::role::READABLE {
        let sql = format!(
            "SELECT COALESCE(md5(string_agg(t::text, '|' ORDER BY t::text)), '') FROM {table} t"
        );
        photo.insert(*table, agent.site.text(&sql).await);
    }
    photo
}

async fn approve(browser: &mut Browser, id: &Value, fields: &[(&str, &str)]) -> String {
    let page = format!("{LIST}/{id}");
    let answer = browser
        .post_from(&page, &format!("{page}/approve"), fields)
        .await;
    if answer.status == 200 {
        return plain(&answer.body);
    }
    assert_eq!(answer.status, 303, "{}", answer.body);
    let to = answer.location().to_owned();
    plain(&browser.get(&to).await.body)
}

async fn status(agent: &Agent, id: &Value) -> String {
    let sql = format!("SELECT status FROM agent_proposals WHERE id = {id}");
    agent.site.text(&sql).await
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn every_form_takes_an_addition_and_a_change_and_only_an_approval_writes(db: PgPool) {
    let agent = Agent::new(db).await;
    let mut admin = agent.site.logged_in(1).await;
    let mut seen = Vec::new();
    for Example {
        form,
        mut key,
        addition,
        change,
    } in examples(&agent).await
    {
        seen.push(form);
        for (is_change, values) in [(false, addition), (true, change)] {
            let mut arguments = json!({"form": form, "values": values, "reason": "Test"});
            if is_change {
                arguments["object_id"] = json!(key);
            }
            let before = photo(&agent).await;
            let answer = agent.call("propose", arguments.clone()).await;
            assert_eq!(photo(&agent).await, before, "{form}");
            assert_eq!(answer["state"], "waiting", "{answer}");
            assert!(
                answer["message"]
                    .as_str()
                    .unwrap()
                    .contains("has not changed yet")
            );
            let id = &answer["proposal"];

            // The page shows the change, the approval makes it.
            let page = plain(&admin.get(&format!("{LIST}/{id}")).await.body);
            assert!(
                page.contains("Test") && page.contains("Approve"),
                "{form}: {page}"
            );
            let edit = admin.get(&format!("{LIST}/{id}/edit")).await;
            assert_eq!(edit.status, 200, "{form}");
            let page = approve(&mut admin, id, &[]).await;
            assert_eq!(
                status(&agent, id).await,
                "approved",
                "{form} {is_change}: {page}"
            );
            assert_ne!(photo(&agent).await, before, "{form}");
            let mine = agent.call("my_proposals", json!({"proposal": id})).await;
            assert_eq!(mine["state"], "approved");
            if key.is_empty() {
                key = mine["object_id"].as_str().unwrap().to_owned();
            }

            // Twice is not possible.
            let page = format!("{LIST}/{id}");
            let after = photo(&agent).await;
            let again = admin.post_from(LIST, &format!("{page}/approve"), &[]).await;
            assert_eq!(again.status, 303);
            assert_eq!(photo(&agent).await, after, "{form}");

            // What is shown can be sent back: there is nothing to change.
            if is_change {
                let shown = agent
                    .call("forms", json!({"form": form, "object_id": key}))
                    .await;
                let fields = shown["fields"].as_array().unwrap().iter();
                let fields = fields.filter(|field| field["can_change"] != json!(false));
                let values: Map<_, _> = fields
                    .map(|field| {
                        let name = field["field"].as_str().unwrap().to_owned();
                        (name, field["present_value"].clone())
                    })
                    .collect();
                let same = json!({"form": form, "object_id": key, "values": values});
                let message = agent.refused("propose", same).await;
                assert!(message.contains("already those"), "{form}: {message}");
            }
        }
    }
    assert_eq!(seen.len(), 12);
    // 12 additions and 12 changes, in the log of the administrator too.
    let logged = "SELECT count(*) FROM admin_changes WHERE action = 'approved'";
    assert_eq!(agent.site.number(logged).await, 24);
    let expected = [
        (
            "SELECT amount::text FROM budget_entries ORDER BY id LIMIT 1",
            "41.50",
        ),
        (
            "SELECT amount::text FROM budget_entries WHERE status = 'actual' ORDER BY id DESC LIMIT 1",
            "45.90",
        ),
        (
            "SELECT quantity::text FROM holdings ORDER BY id LIMIT 1",
            "2.50000000",
        ),
        (
            "SELECT quantity::text FROM holdings ORDER BY id DESC LIMIT 1",
            "1.23400000",
        ),
        (
            "SELECT institution FROM accounts WHERE name = 'My PEA'",
            "Another Bank",
        ),
        (
            "SELECT value::text FROM tax_parameters WHERE year = 2031",
            "18000.5000",
        ),
        (
            "SELECT inputs ->> 'price' FROM scenarios WHERE module = 'rental'",
            "160000",
        ),
    ];
    for (sql, value) in expected {
        assert_eq!(agent.site.text(sql).await, value, "{sql}");
    }
    agent.close().await;
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn what_is_wrong_creates_nothing(db: PgPool) {
    let agent = Agent::new(db).await;
    agent.fill().await;
    let long = "x".repeat(201);
    for (form, key, values, expected) in [
        ("entry", "1", json!({"amount": "1.234,56"}), "amount:"),
        ("entry", "1", json!({"amount": "1e3"}), "amount:"),
        ("entry", "1", json!({"amount": true}), "amount:"),
        ("entry", "1", json!({"amount": ["1"]}), "amount:"),
        ("entry", "1", json!({"amount": 0}), "amount:"),
        ("entry", "1", json!({"amount": "1,234"}), "amount:"),
        ("entry", "1", json!({"month": "2026-12-01"}), "YYYY-MM"),
        ("entry", "1", json!({"category": "Grocery"}), "Groceries"),
        ("entry", "1", json!({"category": 999_999}), "category:"),
        (
            "entry",
            "1",
            json!({"status": "expected"}),
            "status: unknown field",
        ),
        (
            "entry",
            "1",
            json!({"created_by": 1}),
            "created_by: unknown field",
        ),
        ("entry", "1", json!({"note": "a\0b"}), "note:"),
        ("entry", "1", json!({"note": long}), "200"),
        ("category", "1", json!({"is_active": "no"}), "true or false"),
        (
            "asset",
            "1",
            json!({"icon_choice": "auto"}),
            "unknown field",
        ),
        ("asset", "1", json!({"logo_file": "x"}), "unknown field"),
        ("asset", "1", json!({"isin": "FR0000120272"}), "isin:"),
        (
            "holding",
            "1",
            json!({"quantity": 1.234_567_890_123_456_7}),
            "quantity:",
        ),
        ("holding", "1", json!({"account": 1}), "account:"),
        ("balance", "1", json!({"date": "2026-12-01"}), "date:"),
        ("entry", "999", json!({"amount": 1}), "999"),
        ("entry", "x", json!({"amount": 1}), "no object"),
        ("loan_scenario", "", json!({"name": "Empty"}), "principal:"),
        ("entry", "", json!({}), "amount:"),
        ("nothing", "", json!({}), "one of entry"),
        ("", "", json!({}), "form is missing"),
    ] {
        let arguments = json!({"form": form, "object_id": key, "values": values});
        let message = agent.refused("propose", arguments).await;
        assert!(message.contains(expected), "{form} {values}: {message}");
    }
    let too_long = "x".repeat(20_000);
    let arguments = json!({"form": "entry", "object_id": "1", "values": {"note": too_long}});
    assert!(
        agent
            .refused("propose", arguments)
            .await
            .contains("too long")
    );
    assert_eq!(
        agent
            .site
            .number("SELECT count(*) FROM agent_proposals")
            .await,
        0
    );
    agent.close().await;
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn an_ambiguous_name_asks_for_the_number(db: PgPool) {
    let agent = Agent::new(db).await;
    agent.fill().await;
    agent
        .run(
            "INSERT INTO accounts (name, kind, owner_id, tracking_mode)
              SELECT 'My PEA', 'pea', id, 'holdings' FROM members WHERE name = 'Partner2'",
        )
        .await;
    let values = json!({"account": "My PEA", "asset": "World", "quantity": 1, "average_cost": 1});
    let message = agent
        .refused("propose", json!({"form": "holding", "values": values}))
        .await;
    assert!(
        message.contains("3 = ") && message.contains("Partner2"),
        "{message}"
    );
    agent.close().await;
}

const GROCERIES: &str = r#"{"amount": 45.9, "category": "Groceries", "member": "Shared"}"#;

fn groceries() -> Value {
    json!({"form": "entry", "values": serde_json::from_str::<Value>(GROCERIES).unwrap()})
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_same_proposal_is_not_sent_twice_by_mistake(db: PgPool) {
    let agent = Agent::new(db).await;
    let first = agent.call("propose", groceries()).await;
    let mut same = groceries();
    same["values"]["amount"] = json!("45,90");
    let second = agent.call("propose", same).await;
    assert_eq!(second["proposal"], first["proposal"]);
    assert_eq!(second["already_proposed"], true);
    let mut wanted = groceries();
    wanted["confirm_duplicate"] = json!(true);
    let third = agent.call("propose", wanted.clone()).await;
    assert_ne!(third["proposal"], first["proposal"]);

    // Another token does not see them.
    let (_, other) = add(&agent.site.db, "Other", true, true).await;
    let arguments = json!({"proposal": first["proposal"]});
    assert!(!agent.try_call(&other, "my_proposals", arguments).await.1);

    // 100 at most, per token.
    agent
        .run(&format!(
            "INSERT INTO agent_proposals (token_id, agent_name, form, proposed, summary)
             SELECT {}, 'Assistant', 'entry', '{{}}', 'x' FROM generate_series(1, 98)",
            agent.token_id
        ))
        .await;
    let message = agent.refused("propose", wanted.clone()).await;
    assert!(message.contains("100 proposals"), "{message}");
    assert!(agent.try_call(&other, "propose", wanted).await.1);
    agent.close().await;
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_payment_that_is_already_there_is_told_to_both(db: PgPool) {
    let agent = Agent::new(db).await;
    agent.fill().await;
    let answer = agent.call("propose", groceries()).await;
    assert!(
        answer["warning"]
            .as_str()
            .unwrap()
            .contains("count it twice")
    );
    assert_eq!(answer["similar_entries"][0]["amount"], "412.35");
    let id = &answer["proposal"];
    let mut admin = agent.site.logged_in(1).await;

    // Without the confirmation, nothing changes.
    let page = approve(&mut admin, id, &[]).await;
    assert_eq!(status(&agent, id).await, "waiting", "{page}");
    let body = admin.get(&format!("{LIST}/{id}")).await.body;
    let (_, rest) = body.split_once("id=\"confirmed\" value=\"").unwrap();
    let seen = rest.split('"').next().unwrap().to_owned();
    // What was confirmed is not what is there any more.
    agent
        .run("UPDATE budget_entries SET amount = 400 WHERE amount = 412.35")
        .await;
    approve(&mut admin, id, &[("confirmed", &seen)]).await;
    assert_eq!(status(&agent, id).await, "waiting");
    let body = admin.get(&format!("{LIST}/{id}")).await.body;
    let (_, rest) = body.split_once("id=\"confirmed\" value=\"").unwrap();
    let seen = rest.split('"').next().unwrap().to_owned();
    approve(&mut admin, id, &[("confirmed", &seen)]).await;
    assert_eq!(status(&agent, id).await, "approved");
    agent.close().await;
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn what_changed_since_the_proposal_is_shown_and_the_rest_is_kept(db: PgPool) {
    let agent = Agent::new(db).await;
    agent.fill().await;
    let arguments = json!({"form": "entry", "object_id": "1", "values": {"amount": 2600}});
    let id = agent.call("propose", arguments).await["proposal"].clone();
    agent
        .run("UPDATE budget_entries SET note = 'Corrected' WHERE id = 1")
        .await;
    let mut admin = agent.site.logged_in(1).await;
    // Another field: no confirmation, and the correction stays.
    approve(&mut admin, &id, &[]).await;
    assert_eq!(status(&agent, &id).await, "approved");
    let row = "SELECT amount || ' ' || note FROM budget_entries WHERE id = 1";
    assert_eq!(agent.site.text(row).await, "2600.00 Corrected");

    // The same field.
    let arguments = json!({"form": "entry", "object_id": "1", "values": {"amount": 2700}});
    let id = agent.call("propose", arguments).await["proposal"].clone();
    agent
        .run("UPDATE budget_entries SET amount = 2650 WHERE id = 1")
        .await;
    approve(&mut admin, &id, &[]).await;
    assert_eq!(status(&agent, &id).await, "waiting");
    let page = plain(&admin.get(&format!("{LIST}/{id}")).await.body);
    assert!(page.contains("2,600") && page.contains("2,650"), "{page}");

    // The object is gone: a clear reason, never an error.
    agent.run("DELETE FROM budget_entries WHERE id = 1").await;
    let page = admin.get(&format!("{LIST}/{id}")).await;
    assert_eq!(page.status, 200);
    assert!(!plain(&page.body).contains("Approve "));
    let answer = admin
        .post_from(LIST, &format!("{LIST}/{id}/approve"), &[])
        .await;
    assert_eq!(answer.status, 303);
    assert_eq!(status(&agent, &id).await, "waiting");
    agent.close().await;
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn an_administrator_can_correct_approve_together_and_delete(db: PgPool) {
    let agent = Agent::new(db).await;
    let mut admin = agent.site.logged_in(1).await;
    let one = agent.call("propose", groceries()).await["proposal"].clone();
    let mut other = groceries();
    other["values"]["category"] = json!("Holidays");
    let two = agent.call("propose", other).await["proposal"].clone();
    let mut bad = groceries();
    bad["values"]["category"] = json!("Clothes");
    let three = agent.call("propose", bad).await["proposal"].clone();

    // The number of what waits is on the pages of an administrator, when the access is on.
    let page = format!("{LIST}/{one}/edit");
    let body = admin.get(&page).await.body;
    let (_, rest) = body.split_once("name=\"shown_values\" value=\"").unwrap();
    let shown = rest.split('"').next().unwrap().replace("&#34;", "\"");
    let category = agent.site.category("Groceries").await;
    let fields = [
        ("shown_values", shown.as_str()),
        ("amount", "50"),
        ("category", &category),
        ("member", "3"),
        ("month", "2026-07"),
        ("note", "Market"),
    ];
    let answer = admin.post(&page, &fields).await;
    assert_eq!(answer.status, 303, "{}", plain(&answer.body));
    assert_eq!(status(&agent, &one).await, "waiting");

    // The third one cannot be approved any more: the two others are.
    agent
        .run("UPDATE categories SET is_active = false WHERE name = 'Clothes'")
        .await;
    let chosen = [&one, &two, &three].map(ToString::to_string);
    let chosen = chosen.each_ref().map(|id| ("choice", id.as_str()));
    let answer = admin
        .post_from(LIST, &format!("{LIST}/approve"), &chosen)
        .await;
    assert_eq!(answer.status, 303);
    assert_eq!(status(&agent, &one).await, "approved");
    assert_eq!(status(&agent, &two).await, "approved");
    let row = "SELECT string_agg(amount || ' ' || note, ',' ORDER BY id) FROM budget_entries";
    assert_eq!(agent.site.text(row).await, "50.00 Market,45.90 ");

    let delete = format!("{LIST}/{three}/delete");
    assert_eq!(admin.post(&delete, &[]).await.status, 303);
    let message = agent
        .refused("my_proposals", json!({"proposal": three}))
        .await;
    assert!(message.contains("deleted"), "{message}");
    agent.close().await;
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn what_an_agent_wrote_is_never_trusted(db: PgPool) {
    let agent = Agent::new(db).await;
    let mut arguments = groceries();
    arguments["reason"] = json!("<script>alert(1)</script>");
    arguments["values"]["note"] = json!("<img src=x onerror=alert(1)>");
    let id = agent.call("propose", arguments).await["proposal"].clone();
    let mut admin = agent.site.logged_in(1).await;
    for page in [
        LIST.to_owned(),
        format!("{LIST}/{id}"),
        format!("{LIST}/{id}/edit"),
    ] {
        let body = admin.get(&page).await.body;
        assert!(
            !body.contains("<script>alert") && !body.contains("<img src=x"),
            "{page}"
        );
    }

    // Written straight in the table, as a hostile agent server could: shown, never approved.
    for (form, proposed) in [
        ("users", r#"{"is_admin": "true"}"#),
        ("entry", r#"{"amount": "1.234,56"}"#),
        ("entry", r#"{"amount": ["1"], "category": 1}"#),
        (
            "entry",
            r#"{"created_by": "1", "amount": "1", "category": "1", "member": "1"}"#,
        ),
        ("category", r#"{"logo_file": "x", "name": "y"}"#),
    ] {
        let sql = format!(
            "INSERT INTO agent_proposals (token_id, agent_name, form, proposed, summary) \
             VALUES ({}, 'x', '{form}', '{proposed}', 'x') RETURNING id",
            agent.token_id
        );
        let forged = json!(
            sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(sql))
                .fetch_one(&agent.db)
                .await
                .unwrap()
        );
        let before = photo(&agent).await;
        assert_eq!(
            admin.get(&format!("{LIST}/{forged}")).await.status,
            200,
            "{proposed}"
        );
        let answer = admin
            .post_from(LIST, &format!("{LIST}/{forged}/approve"), &[])
            .await;
        assert_eq!(answer.status, 303, "{proposed}");
        assert_eq!(status(&agent, &forged).await, "waiting", "{proposed}");
        assert_eq!(photo(&agent).await, before);
        assert_eq!(
            admin
                .post(&format!("{LIST}/{forged}/delete"), &[])
                .await
                .status,
            303
        );
    }
    agent.close().await;
}

/// The two pages at the same time: one does it, the other says that it is done.
#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn two_administrators_at_the_same_time_approve_once(db: PgPool) {
    let agent = Agent::new(db).await;
    agent.run("UPDATE users SET is_admin = true").await;
    let id = agent.call("propose", groceries()).await["proposal"].clone();
    let (mut one, mut two) = (agent.site.logged_in(1).await, agent.site.logged_in(2).await);
    let tokens = (one.token(LIST).await, two.token(LIST).await);
    let path = format!("{LIST}/{id}/approve");
    let (fields_one, fields_two) = (
        [("csrf_token", tokens.0.as_str())],
        [("csrf_token", tokens.1.as_str())],
    );
    let (first, second) = tokio::join!(
        one.post_raw(&path, &fields_one),
        two.post_raw(&path, &fields_two)
    );
    assert_eq!((first.status.as_u16(), second.status.as_u16()), (303, 303));
    assert_eq!(status(&agent, &id).await, "approved");
    assert_eq!(
        agent
            .site
            .number("SELECT count(*) FROM budget_entries")
            .await,
        1
    );
    agent.close().await;
}
