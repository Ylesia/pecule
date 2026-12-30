#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Entry, month and year pages. Today is 21 July 2026.

mod common;

use axum::http::{Method, StatusCode};
use common::{Answer, Browser, Site, plain};
use sqlx::PgPool;

const HTMX: (&str, &str) = ("hx-request", "true");

/// A month with a bit of everything.
async fn example_month(site: &Site) {
    for (category, amount) in [
        ("Salary", "3000"),
        ("Employer top-up", "100"),
        ("Rent@Shared", "900"),
        ("Groceries", "450.50"),
        ("Income tax", "200"),
        ("Investments", "500"),
    ] {
        site.entry(category, "2026-07", amount).await;
    }
}

async fn ask(browser: &mut Browser, path: &str) -> Answer {
    browser
        .send(Method::GET, path, &[HTMX], String::new())
        .await
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn an_entry_is_typed_then_shown(db: PgPool) {
    let site = Site::in_july_2026(db).await;
    let mut browser = site.logged_in(2).await;
    let page = browser.get("/budget").await;
    assert_eq!(page.status, StatusCode::OK);
    // The current month and the member of the user are already chosen.
    assert!(page.body.contains("value=\"2026-07\""));
    let partner2 = site
        .number("SELECT id FROM members WHERE name = 'Partner2'")
        .await;
    assert!(page.body.contains(&format!("value=\"{partner2}\" checked")));
    assert!(plain(&page.body).contains("No entry for July 2026."));

    let (category, member) = (site.category("Groceries").await, partner2.to_string());
    let answer = browser
        .post(
            "/budget",
            &[
                ("amount", "1,234.5"),
                ("category", &category),
                ("member", &member),
                ("month", "2026-10"),
                ("note", " Market <b> "),
            ],
        )
        .await;
    assert_eq!(
        answer.location(),
        format!("/budget?month=2026-10&member={partner2}")
    );
    let page = browser.get(answer.location()).await.body;
    let text = plain(&page);
    assert!(text.contains("Entry saved: Groceries, \u{20ac}1,234.50 (October 2026)."));
    assert!(text.contains("Entries of October 2026"));
    assert!(text.contains("\u{2212}\u{20ac}1,234.50"));
    assert!(page.contains("Market &#60;b&#62;"));
    // The message shows once.
    assert!(!plain(&browser.get("/budget").await.body).contains("Entry saved"));
    let saved = site
        .text(
            "SELECT status || source || (created_by = u.id) FROM budget_entries, users u \
             WHERE username = 'partner2'",
        )
        .await;
    assert_eq!(saved, "actualmanualtrue");
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_wrong_entry_is_explained_and_not_saved(db: PgPool) {
    let site = Site::in_july_2026(db).await;
    let mut browser = site.logged_in(1).await;
    let category = site.category("Groceries").await;
    sqlx::query("UPDATE categories SET is_active = FALSE WHERE name = 'Fuel'")
        .execute(&site.db)
        .await
        .unwrap();
    let archived = site.category("Fuel").await;
    let member = site.number("SELECT min(id) FROM members").await.to_string();
    let long = "x".repeat(201);
    for (field, value, error) in [
        ("amount", "", "This field is required."),
        ("amount", "0", "The amount cannot be zero."),
        ("amount", "12.345", "Use at most 2 decimals."),
        ("amount", "ten", "Invalid amount"),
        ("category", "", "This field is required."),
        ("category", archived.as_str(), "Choose an active category."),
        ("category", "999999", "Choose an active category."),
        ("member", "999999", "Select a valid choice."),
        ("month", "2026-13", "Invalid month"),
        (
            "note",
            long.as_str(),
            "Use at most 200 characters (now 201).",
        ),
    ] {
        let mut fields = vec![
            ("amount", "12.50"),
            ("category", category.as_str()),
            ("member", member.as_str()),
            ("month", "2026-07"),
            ("note", "Kept"),
        ];
        fields
            .iter_mut()
            .find(|(name, _)| *name == field)
            .unwrap()
            .1 = value;
        let answer = browser.post("/budget", &fields).await;
        assert_eq!(answer.status, StatusCode::OK);
        assert!(plain(&answer.body).contains(error), "{field} = {value}");
        // What was typed stays.
        if field != "amount" {
            assert!(answer.body.contains("value=\"12.50\""));
        }
    }
    assert_eq!(site.number("SELECT count(*) FROM budget_entries").await, 0);
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_list_follows_the_month_of_the_form(db: PgPool) {
    let site = Site::in_july_2026(db).await;
    site.entry("Groceries", "2026-06", "45").await;
    site.recurring("Rent", "2026-01", "monthly", "900").await;
    let mut browser = site.logged_in(1).await;
    let answer = ask(&mut browser, "/budget/entries?month=2026-06").await;
    let text = plain(&answer.body);
    assert!(text.contains("Entries of June 2026"));
    assert!(text.contains("\u{2212}\u{20ac}45.00"));
    // Only a part of the page, with the arrows of the new month.
    assert!(!answer.body.contains("<html"));
    assert!(answer.body.contains("href=\"/budget?month=2026-05\""));
    // A past month is closed: its recurring entry is not proposed any more.
    assert!(!text.contains("To confirm"));
    let text = plain(
        &ask(&mut browser, "/budget/entries?month=2027-01")
            .await
            .body,
    );
    assert!(text.contains("To confirm \u{2014} January 2027"));
    for month in ["2026-1", "", "x", "2026-13", "2026-1\u{b2}"] {
        let path = format!("/budget/entries?{}", common::encode(&[("month", month)]));
        assert_eq!(
            ask(&mut browser, &path).await.status,
            StatusCode::NO_CONTENT
        );
    }
    // Looking never writes.
    assert_eq!(site.number("SELECT count(*) FROM budget_entries").await, 1);
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn an_expected_entry_is_confirmed_adjusted_or_skipped(db: PgPool) {
    let site = Site::in_july_2026(db).await;
    let rent = site.recurring("Rent", "2026-01", "monthly", "900").await;
    let energy = site
        .recurring("Electricity & gas", "2026-07", "quarterly", "80")
        .await;
    let phone = site
        .recurring("Phone & internet", "2026-07", "yearly", "30")
        .await;
    let mut browser = site.logged_in(2).await;
    let page = browser.get("/budget").await.body;
    assert!(plain(&page).contains("To confirm \u{2014} July 2026"));
    assert!(page.contains(&format!("/budget/entries/r{rent}-2026-07/confirm")));

    let path = format!("/budget/entries/r{rent}-2026-07/confirm");
    let answer = browser.htmx("/budget", &path, &[]).await;
    assert_eq!(answer.status, StatusCode::OK);
    assert!(
        answer
            .body
            .trim_start()
            .starts_with("<section id=\"month-entries\"")
    );
    assert!(!answer.body.contains("hx-swap-oob"));
    // Twice: the entry is no longer expected.
    assert_eq!(
        browser.htmx("/budget", &path, &[]).await.status,
        StatusCode::NOT_FOUND
    );

    let path = format!("/budget/entries/r{energy}-2026-07/adjust");
    let answer = browser.htmx("/budget", &path, &[("amount", "0")]).await;
    assert!(plain(&answer.body).contains("The amount cannot be zero."));
    assert!(answer.body.contains("value=\"0\""));
    let answer = browser
        .post_from("/budget", &path, &[("amount", "abc")])
        .await;
    assert_eq!(answer.location(), "/budget");
    let text = plain(&browser.get("/budget").await.body);
    assert!(text.contains("Electricity & gas: Invalid amount"));
    let answer = browser
        .htmx("/budget", &path, &[("amount", "-95.20")])
        .await;
    assert!(plain(&answer.body).contains("+\u{20ac}95.20"));

    let path = format!("/budget/entries/r{phone}-2026-07/skip");
    let answer = browser.post_from("/budget", &path, &[]).await;
    assert_eq!(answer.location(), "/budget");
    let page = plain(&browser.get("/budget").await.body);
    assert!(!page.contains("To confirm") && !page.contains("\u{20ac}30.00"));

    let saved = site
        .text(
            "SELECT string_agg(concat_ws(' ', recurring_entry_id, status, amount, source, \
                                         username), ', ' ORDER BY recurring_entry_id) \
             FROM budget_entries LEFT JOIN users u ON u.id = created_by",
        )
        .await;
    assert_eq!(
        saved,
        format!(
            "{rent} actual 900.00 recurring partner2, {energy} actual -95.20 recurring partner2, \
             {phone} skipped 30.00 recurring"
        )
    );
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn an_entry_is_changed_and_moved(db: PgPool) {
    let site = Site::in_july_2026(db).await;
    let id = site.entry("Groceries", "2026-07", "-257").await;
    site.entry("Fuel", "2026-07", "60").await;
    let mut browser = site.logged_in(2).await;
    let path = format!("/budget/entries/{id}/edit");
    let page = browser.get(&path).await.body;
    assert!(page.contains("value=\"-257.00\""));
    assert!(page.contains(&format!("name=\"editing\" value=\"{id}\"")));
    assert_eq!(page.matches("row-being-edited").count(), 1);
    // The arrows would move the entry.
    assert!(page.contains("aria-label=\"Change month\" hidden"));
    let fields = [
        ("amount", "-250"),
        ("category", &site.category("Investments").await),
        (
            "member",
            &site.number("SELECT max(id) FROM members").await.to_string(),
        ),
        ("month", "2026-08"),
        ("note", "Taken back"),
    ];
    let mut wrong = fields;
    wrong[0].1 = "";
    let answer = browser.post(&path, &wrong).await;
    assert!(plain(&answer.body).contains("Edit the entry"));
    assert!(plain(&answer.body).contains("Entries of August 2026"));
    let answer = browser.post(&path, &fields).await;
    assert_eq!(answer.location(), "/budget?month=2026-08");
    let page = browser.get(answer.location()).await.body;
    let text = plain(&page);
    assert!(
        text.contains(
            "Entry changed and moved to August 2026: Investments, \u{2212}\u{20ac}250.00."
        )
    );
    // Money taken back from savings comes in.
    assert!(page.contains("text-success\">+\u{20ac}250.00"));
    assert_eq!(site.number("SELECT count(*) FROM budget_entries").await, 2);
    // Nobody becomes the author of an entry that was already there.
    assert_eq!(
        site.number("SELECT count(created_by) FROM budget_entries")
            .await,
        0
    );
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn an_archived_category_stays_for_its_own_entry(db: PgPool) {
    let site = Site::in_july_2026(db).await;
    let id = site.entry("Fuel", "2026-07", "60").await;
    sqlx::query("UPDATE categories SET is_active = FALSE WHERE name = 'Fuel'")
        .execute(&site.db)
        .await
        .unwrap();
    let mut browser = site.logged_in(1).await;
    assert!(
        !browser
            .get("/budget")
            .await
            .body
            .contains("Fuel (archived)")
    );
    let page = browser
        .get(&format!("/budget/entries/{id}/edit"))
        .await
        .body;
    assert!(page.contains("selected>Fuel (archived)"));
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_month_of_a_recurring_entry_is_locked(db: PgPool) {
    let site = Site::in_july_2026(db).await;
    let rent = site.recurring("Rent", "2026-01", "monthly", "900").await;
    let mut browser = site.logged_in(1).await;
    let path = format!("/budget/entries/r{rent}-2026-07/edit");
    let page = browser.get(&path).await.body;
    assert!(page.contains("disabled aria-describedby=\"month-locked\""));
    assert!(plain(&page).contains("Save and confirm"));
    let (category, member) = (
        site.category("Rent").await,
        site.number("SELECT min(id) FROM members").await.to_string(),
    );
    let fields = [
        ("amount", "910"),
        ("category", category.as_str()),
        ("member", member.as_str()),
        ("note", ""),
    ];
    let mut moved = fields.to_vec();
    moved.push(("month", "2026-08"));
    let answer = browser.post(&path, &moved).await;
    assert!(plain(&answer.body).contains("The month of this entry cannot change"));
    assert_eq!(site.number("SELECT count(*) FROM budget_entries").await, 0);
    let answer = browser.post(&path, &fields).await;
    assert_eq!(answer.location(), "/budget");
    let text = plain(&browser.get("/budget").await.body);
    assert!(text.contains("Entry confirmed: Rent, \u{20ac}910.00 (July 2026)."));
    // The old address still finds it. Without the recurring entry, the month is free again.
    assert!(browser.get(&path).await.body.contains("month-locked"));
    sqlx::query("DELETE FROM recurring_entries")
        .execute(&site.db)
        .await
        .unwrap();
    let id = site.number("SELECT id FROM budget_entries").await;
    let page = browser
        .get(&format!("/budget/entries/{id}/edit"))
        .await
        .body;
    assert!(!page.contains("month-locked"));
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn an_entry_is_deleted(db: PgPool) {
    let site = Site::in_july_2026(db).await;
    let first = site.entry("Groceries", "2026-06", "10").await;
    let second = site.entry("Fuel", "2026-06", "20").await;
    let mut browser = site.logged_in(1).await;
    // Without JavaScript: a confirmation page, then back to the month of the entry.
    let path = format!("/budget/entries/{first}/delete");
    assert!(plain(&browser.get(&path).await.body).contains("Delete this entry?"));
    let answer = browser.post(&path, &[]).await;
    assert_eq!(answer.location(), "/budget?month=2026-06");
    assert!(plain(&browser.get(answer.location()).await.body).contains("Entry deleted."));

    // Deleted while it is being changed: the form becomes the one of a new entry.
    let editing = second.to_string();
    let path = format!("/budget/entries/{second}/delete");
    let fields = [("editing", editing.as_str()), ("shown_month", "2026-06")];
    let answer = browser.htmx("/budget", &path, &fields).await;
    let text = plain(&answer.body);
    assert!(text.contains("Entry deleted.") && text.contains("New entry"));
    assert_eq!(answer.headers["hx-replace-url"], "/budget?month=2026-06");
    assert!(!answer.body.contains("autofocus"));

    // Already deleted.
    let answer = browser
        .htmx("/budget", &path, &[("shown_month", "2026-06")])
        .await;
    let text = plain(&answer.body);
    assert!(text.contains("This entry no longer exists") && text.contains("Entries of June"));
    for action in ["edit", "delete"] {
        let path = format!("/budget/entries/{second}/{action}");
        assert_eq!(browser.get(&path).await.location(), "/budget");
        assert!(plain(&browser.get("/budget").await.body).contains("no longer exists"));
        let path = format!("{path}?return_month=2026-06");
        assert_eq!(browser.get(&path).await.location(), "/budget/month/2026-06");
    }
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_deleted_recurring_entry_does_not_come_back(db: PgPool) {
    let site = Site::in_july_2026(db).await;
    let rent = site.recurring("Rent", "2026-01", "monthly", "900").await;
    let mut browser = site.logged_in(1).await;
    let path = format!("/budget/entries/r{rent}-2026-07/delete");
    let answer = browser
        .htmx("/budget", &path, &[("return_month", "2026-07")])
        .await;
    let text = plain(&answer.body);
    assert!(text.contains("Expected entry skipped this month."));
    assert!(text.contains("No entry this month."));
    let page = plain(&browser.get("/budget/month/2026-07").await.body);
    assert!(!page.contains("900.00"));
    // The next month is not concerned.
    assert!(plain(&browser.get("/budget/month/2026-08").await.body).contains("900.00"));
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_month_page_shows_actual_and_planned(db: PgPool) {
    let site = Site::in_july_2026(db).await;
    example_month(&site).await;
    site.recurring("Phone & internet", "2026-07", "monthly", "40")
        .await;
    let mut browser = site.logged_in(1).await;
    let page = browser.get("/budget/month/2026-07").await;
    let text = plain(&page.body);
    for expected in [
        // 3100 of income - 900 - 200 - 600 of savings.
        "Left to live on \u{20ac}1,400.00 out of \u{20ac}3,100.00 of income",
        "Total credits \u{20ac}3,000.00 \u{20ac}3,000.00",
        "Total debits \u{20ac}2,050.50 \u{20ac}2,090.50",
        "Account balance \u{20ac}949.50 \u{20ac}909.50",
        "Savings \u{20ac}600.00 \u{20ac}600.00",
        "Savings rate 19.4% 19.4%",
        "adds 1 expected entry not confirmed yet (to confirm from Entry ).",
        "Phone & internet expected",
        "Employer top-up off account",
    ] {
        assert!(text.contains(expected), "{expected}\n{text}");
    }
    assert_eq!(page.body.matches("<rect").count(), 4);
    assert!(page.body.contains("href=\"/budget/year/2026\""));
    assert!(page.body.contains("href=\"/budget/month/2026-06\""));
    // No planned column without expected entry.
    let text = plain(&browser.get("/budget/month/2026-06").await.body);
    assert!(!text.contains("Planned") && text.contains("No entry this month."));
    let page = browser.get("/budget/month/2026-12").await.body;
    assert!(page.contains("/budget/month/2027-01"));
    for month in ["2026-13", "2026-00", "2026", "abc"] {
        let answer = browser.get(&format!("/budget/month/{month}")).await;
        assert_eq!(answer.status, StatusCode::NOT_FOUND, "{month}");
    }
    assert_eq!(
        browser.get("/budget/month").await.location(),
        "/budget/month/2026-07"
    );
    assert_eq!(
        browser.get("/budget/year").await.location(),
        "/budget/year/2026"
    );
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn hidden_entries_do_not_count(db: PgPool) {
    let site = Site::in_july_2026(db).await;
    example_month(&site).await;
    let other = site.entry("Salary", "2026-06", "9999").await;
    let phone = site
        .recurring("Phone & internet", "2026-07", "monthly", "40")
        .await;
    let id = |name: &str| {
        format!(
            "SELECT e.id FROM budget_entries e JOIN categories c ON c.id = category_id WHERE name = '{name}' AND month = '2026-07-01'"
        )
    };
    let investments = site.number(&id("Investments")).await;
    let salary = site.number(&id("Salary")).await;
    let mut browser = site.logged_in(1).await;
    let panel = "/budget/month/2026-07/panel";
    let whole = plain(&ask(&mut browser, panel).await.body);
    assert!(!whole.contains("hidden entr"));

    let answer = ask(&mut browser, &format!("{panel}?hidden={investments}")).await;
    let text = plain(&answer.body);
    assert!(text.contains("1 hidden entry: temporary totals"));
    assert!(text.contains("Left to live on \u{20ac}1,900.00"));
    assert!(
        answer
            .body
            .contains("<span class=\"changed-figure\">\u{20ac}1,900.00")
    );
    assert!(answer.body.contains(&format!(
        "value=\"{investments}\" autocomplete=\"off\" data-counts=\"no\">"
    )));

    // An expected entry can be hidden too: its column stays.
    let path = format!("{panel}?hidden={investments}&hidden=r{phone}-2026-07");
    let text = plain(&ask(&mut browser, &path).await.body);
    assert!(text.contains("2 hidden entries") && text.contains("Planned"));
    assert!(!text.contains("adds 1 expected"));

    // Without the salary: a deficit, no misleading bar.
    let answer = ask(&mut browser, &format!("{panel}?hidden={salary}")).await;
    assert!(!answer.body.contains("<rect"));
    assert!(plain(&answer.body).contains("Spending is higher than income"));

    // What means nothing changes nothing.
    for hidden in [
        &other.to_string(),
        "x",
        "",
        "0",
        "r1",
        "99999999999999999999",
    ] {
        let text = plain(
            &ask(&mut browser, &format!("{panel}?hidden={hidden}"))
                .await
                .body,
        );
        assert_eq!(text, whole, "{hidden}");
    }
    let page = plain(
        &browser
            .get(&format!("/budget/month/2026-07?hidden={salary}"))
            .await
            .body,
    );
    assert!(page.contains("\u{20ac}1,400.00") && !page.contains("hidden entr"));

    // Deleting an entry keeps the others hidden.
    let path = format!("/budget/entries/{investments}/delete");
    let fields = [("return_month", "2026-07"), ("hidden", &salary.to_string())];
    let text = plain(&browser.htmx("/budget", &path, &fields).await.body);
    assert!(text.contains("Entry deleted.") && text.contains("1 hidden entry"));
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_year_page_is_a_grid(db: PgPool) {
    let site = Site::in_july_2026(db).await;
    example_month(&site).await;
    site.entry("Groceries", "2026-01", "99.99").await;
    site.entry("Loan payment", "2026-07", "300").await;
    site.entry("Loan received", "2026-07", "1000.50").await;
    site.recurring("Phone & internet", "2026-07", "monthly", "40")
        .await;
    let mut browser = site.logged_in(1).await;
    let page = browser.get("/budget/year/2026").await.body;
    let text = plain(&page);
    for expected in [
        "Groceries \u{20ac}99.99",
        "Average = total \u{f7} 7 months elapsed.",
        "\u{b1} Loans: group with credits and debits",
    ] {
        let expected = expected.replace("\u{20ac}", "");
        assert!(text.contains(&expected), "{expected}\n{text}");
    }
    // Rounded from 100 on, except in the total; the exact amount shows under the mouse.
    assert!(page.contains("<td title=\"\u{20ac}450.50\">451</td>"));
    assert!(page.contains("<td class=\"total-column\">550.49</td>"));
    assert!(page.contains("<td title=\"\u{20ac}700.50\">\u{b1}701</td>"));
    assert_eq!(page.matches("class=\"current-column\"").count(), 2);
    // Five sections, each with the colour of its part.
    for (section, tone) in [
        ("Income", 2),
        ("Real estate", 5),
        ("Taxes", 4),
        ("Savings", 3),
        ("Everyday", 1),
    ] {
        let row = page
            .find(&format!(
                "scope=\"rowgroup\" class=\"sticky-column\">{section}"
            ))
            .unwrap();
        let start = page[..row].rfind("<tbody").unwrap();
        assert!(
            page[start..row].contains(&format!("tone-part-{tone}")),
            "{section}"
        );
    }
    // Expected entries are not in the year.
    assert!(!page.contains(">40.00<"));
    let next = plain(&browser.get("/budget/year/2027").await.body);
    assert!(next.contains("months elapsed (none so far)"));
    for year in ["0", "10000", "abc", "-1"] {
        let answer = browser.get(&format!("/budget/year/{year}")).await;
        assert_eq!(answer.status, StatusCode::NOT_FOUND, "{year}");
    }
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_return_month_is_never_an_address(db: PgPool) {
    let site = Site::in_july_2026(db).await;
    let id = site.entry("Groceries", "2026-06", "10").await;
    let mut browser = site.logged_in(1).await;
    let cancel = |body: &str| {
        let before = body
            .split("class=\"button\">Cancel")
            .next()
            .unwrap()
            .to_owned();
        let start = before.rfind("href=\"").unwrap() + 6;
        before[start..].split('"').next().unwrap().to_owned()
    };
    let path = format!("/budget/entries/{id}/edit");
    let page = browser
        .get(&format!("{path}?return_month=2026-06"))
        .await
        .body;
    assert_eq!(cancel(&page), "/budget/month/2026-06");
    for bad in ["https%3A%2F%2Fexample.com", "%2F%2Fexample.com", "2026-13"] {
        let page = browser
            .get(&format!("{path}?return_month={bad}"))
            .await
            .body;
        assert_eq!(cancel(&page), "/budget?month=2026-06");
        assert!(!page.contains("example.com"));
    }
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn no_action_works_without_login_nor_token(db: PgPool) {
    let site = Site::in_july_2026(db).await;
    let id = site.entry("Groceries", "2026-07", "10").await;
    let rent = site.recurring("Rent", "2026-01", "monthly", "900").await;
    let (mut stranger, mut user) = (site.browser(), site.logged_in(1).await);
    for path in [
        "/budget".to_owned(),
        format!("/budget/entries/{id}/edit"),
        format!("/budget/entries/{id}/delete"),
        format!("/budget/entries/r{rent}-2026-07/confirm"),
        format!("/budget/entries/r{rent}-2026-07/adjust"),
        format!("/budget/entries/r{rent}-2026-07/skip"),
    ] {
        assert_eq!(stranger.post_raw(&path, &[]).await.location(), "/login");
        assert_eq!(
            user.post_raw(&path, &[]).await.status,
            StatusCode::FORBIDDEN
        );
    }
    for action in ["confirm", "adjust", "skip"] {
        let answer = user.get(&format!("/budget/entries/{id}/{action}")).await;
        assert_eq!(answer.status, StatusCode::METHOD_NOT_ALLOWED);
    }
    assert_eq!(site.number("SELECT count(*) FROM budget_entries").await, 1);
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn stored_expected_entries_follow_their_recurring_entry(db: PgPool) {
    use jiff::civil::date;
    use pecule::db::budget::entries::{SyncReport, sync_month};
    let site = Site::in_july_2026(db).await;
    let rent = site.recurring("Rent", "2026-01", "monthly", "900").await;
    site.recurring("Phone & internet", "2026-02", "quarterly", "30")
        .await;
    let mut db = site.db.acquire().await.unwrap();
    let mut sync = async |month: i8| sync_month(&mut db, date(2026, month, 1)).await.unwrap();
    let report = |created, updated, deleted| SyncReport {
        created,
        updated,
        deleted,
    };
    assert_eq!(sync(7).await, report(1, 0, 0));
    assert_eq!(sync(7).await, report(0, 0, 0));
    assert_eq!(sync(8).await, report(2, 0, 0));
    sqlx::query("UPDATE recurring_entries SET amount = 950 WHERE id = $1")
        .bind(rent)
        .execute(&site.db)
        .await
        .unwrap();
    // The page is right even before the next storage.
    let mut browser = site.logged_in(1).await;
    assert!(plain(&browser.get("/budget").await.body).contains("\u{20ac}950.00"));
    assert_eq!(sync(7).await, report(0, 1, 0));
    // Confirmed: it does not change any more.
    sqlx::query("UPDATE budget_entries SET status = 'actual' WHERE month = '2026-07-01'")
        .execute(&site.db)
        .await
        .unwrap();
    sqlx::query("UPDATE recurring_entries SET is_active = FALSE")
        .execute(&site.db)
        .await
        .unwrap();
    assert!(!plain(&browser.get("/budget?month=2026-08").await.body).contains("To confirm"));
    assert_eq!(sync(7).await, report(0, 0, 0));
    assert_eq!(sync(8).await, report(0, 0, 2));
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn an_unconfirmed_entry_of_a_past_month_stays_as_it_was(db: PgPool) {
    use jiff::civil::date;
    let site = Site::in_july_2026(db).await;
    site.recurring("Rent", "2026-01", "monthly", "900").await;
    let mut db = site.db.acquire().await.unwrap();
    pecule::db::budget::entries::sync_month(&mut db, date(2026, 6, 1))
        .await
        .unwrap();
    sqlx::query("UPDATE recurring_entries SET amount = 950")
        .execute(&site.db)
        .await
        .unwrap();
    let mut browser = site.logged_in(1).await;
    let text = plain(&browser.get("/budget?month=2026-06").await.body);
    assert!(text.contains("To confirm \u{2014} June 2026") && text.contains("\u{20ac}900.00"));
    let id = site.number("SELECT id FROM budget_entries").await;
    let path = format!("/budget/entries/{id}/confirm");
    assert_eq!(
        browser.post_from("/budget", &path, &[]).await.location(),
        "/budget?month=2026-06"
    );
    assert_eq!(
        site.text("SELECT amount::text FROM budget_entries").await,
        "900.00"
    );
}
