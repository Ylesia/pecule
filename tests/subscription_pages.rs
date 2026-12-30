#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Subscription pages. Today is 21 July 2026.

mod common;

use axum::http::{Method, StatusCode};
use common::{Browser, Site, plain};
use sqlx::PgPool;

const LIST: &str = "/budget/subscriptions";

/// Three active subscriptions: 12 per month, 60 per half-year, 120 per year. 32 per month in all.
async fn examples(site: &Site) -> [i64; 3] {
    let ids = [
        site.subscription("Music", "2026-01", 25, "monthly", "12")
            .await,
        site.subscription("Paper", "2026-02", 5, "half_yearly", "60")
            .await,
        site.subscription("Club", "2025-11", 30, "yearly", "120")
            .await,
    ];
    sqlx::query(
        "UPDATE recurring_entries SET member_id = (SELECT id FROM members WHERE name = 'Partner2') \
         WHERE amount = 60",
    )
    .execute(&site.db)
    .await
    .unwrap();
    ids
}

async fn run(site: &Site, sql: &str) {
    sqlx::query(sqlx::AssertSqlSafe(sql))
        .execute(&site.db)
        .await
        .unwrap();
}

async fn text_of(browser: &mut Browser, path: &str) -> String {
    plain(&browser.get(path).await.body)
}

/// A right form. The tests change one field.
async fn new_form(site: &Site) -> Vec<(&'static str, String)> {
    let member = site
        .number("SELECT id FROM members WHERE name = 'Partner1'")
        .await;
    vec![
        ("name", "Series".to_owned()),
        ("amount", "15.99".to_owned()),
        ("frequency", "monthly".to_owned()),
        ("category", site.category("Subscriptions").await),
        ("member", member.to_string()),
        ("first_payment_on", "2026-07-28".to_owned()),
        ("decision_deadline", String::new()),
        ("reminder_days", "7".to_owned()),
        ("note", String::new()),
    ]
}

fn with<'a>(
    form: &'a [(&'static str, String)],
    changes: &[(&'static str, &'a str)],
) -> Vec<(&'static str, &'a str)> {
    let mut fields: Vec<_> = form
        .iter()
        .map(|(name, value)| (*name, value.as_str()))
        .collect();
    for (name, value) in changes {
        fields.retain(|(known, _)| known != name);
        fields.push((name, value));
    }
    fields
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_list_shows_costs_by_next_payment(db: PgPool) {
    let site = Site::in_july_2026(db).await;
    let mut browser = site.logged_in(1).await;
    assert!(
        text_of(&mut browser, LIST)
            .await
            .contains("No active subscription.")
    );
    let [music, paper, _] = examples(&site).await;
    site.subscription("Later", "2026-08", 1, "monthly", "7")
        .await;
    let paused = site
        .subscription("Asleep", "2026-01", 1, "monthly", "8")
        .await;
    let ended = site
        .subscription("Over", "2026-01", 1, "monthly", "9")
        .await;
    run(&site, &format!("UPDATE recurring_entries r SET is_active = FALSE FROM subscriptions s WHERE s.recurring_entry_id = r.id AND s.id = {paused}")).await;
    run(&site, &format!("UPDATE recurring_entries r SET end_month = '2026-05-01' FROM subscriptions s WHERE s.recurring_entry_id = r.id AND s.id = {ended}")).await;
    let text = text_of(&mut browser, LIST).await;
    for expected in [
        "Average cost per month \u{20ac}32.00",
        "Per year \u{20ac}384.00",
        // Music, Paper, and the upcoming one.
        "Within 30 days \u{20ac}79.00",
        "Active subscriptions 3",
        "M Music Partner1 \u{b7} Subscriptions \u{b7} 25 Jul 2026",
        "\u{20ac}60.00 per half-year \u{b7} \u{20ac}10.00/month",
        "Upcoming (1)",
        "Paused (1)",
        "Cancelled (1)",
    ] {
        assert!(text.contains(expected), "{expected}\n{text}");
    }
    let place = |name: &str| text.find(name).unwrap();
    assert!(place("M Music") < place("P Paper") && place("P Paper") < place("C Club"));

    let partner2 = site
        .number("SELECT id FROM members WHERE name = 'Partner2'")
        .await;
    let page = browser.get(&format!("{LIST}?filter={partner2}")).await.body;
    let text = plain(&page);
    assert!(text.contains("Average cost per month \u{20ac}10.00") && !text.contains("Music"));
    assert!(page.contains(&format!(
        "href=\"/budget/subscriptions/{paper}?filter={partner2}\""
    )));
    for filter in ["x", "", "99999", "-1"] {
        let text = text_of(&mut browser, &format!("{LIST}?filter={filter}")).await;
        assert!(text.contains("\u{20ac}32.00"));
    }

    // Hidden: only the money changes. One that does not count cannot be hidden.
    let path = format!("{LIST}/panel?hidden={music}&hidden={paused}&hidden=x");
    let answer = browser.get(&path).await.body;
    let text = plain(&answer);
    assert!(!answer.contains("<html"));
    assert!(
        text.contains("1 hidden subscription : \u{20ac}144.00 less per year."),
        "{text}"
    );
    assert!(text.contains("per month \u{20ac}20.00") && text.contains("Active subscriptions 3"));
    assert_eq!(answer.matches("is-changed").count(), 3);
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_subscription_is_added_with_its_recurring_entry(db: PgPool) {
    let site = Site::in_july_2026(db).await;
    let mut browser = site.logged_in(1).await;
    let path = format!("{LIST}/new");
    let page = browser.get(&path).await.body;
    assert!(page.contains("data-suggest-reminder"));
    assert!(page.contains("value=\"yearly\" data-reminder=\"15\""));
    // Spending categories only.
    assert!(page.contains(">Groceries<") && !page.contains(">Salary<"));
    let form = new_form(&site).await;
    let salary = site.category("Salary").await;
    for (field, value, error) in [
        ("name", "", "This field is required."),
        ("amount", "0", "The amount must be more than zero."),
        ("amount", "-5", "The amount must be more than zero."),
        ("frequency", "weekly", "Select a valid choice."),
        (
            "category",
            salary.as_str(),
            "Choose an active expense category.",
        ),
        ("first_payment_on", "", "This field is required."),
        ("first_payment_on", "2026-02-30", "Enter a valid date."),
        ("first_payment_on", "1999-12-31", "between 2000 and 2100"),
        ("decision_deadline", "soon", "Enter a valid date."),
        ("reminder_days", "4", "Select a valid choice."),
    ] {
        let answer = browser.post(&path, &with(&form, &[(field, value)])).await;
        assert!(plain(&answer.body).contains(error), "{field} = {value}");
        assert!(!answer.body.contains("data-suggest-reminder"));
    }
    assert_eq!(
        site.number("SELECT count(*) FROM recurring_entries").await,
        0
    );

    let answer = browser.post(&path, &with(&form, &[])).await;
    assert_eq!(answer.location(), LIST);
    let text = text_of(&mut browser, LIST).await;
    assert!(text.contains("Subscription added: Series, \u{20ac}15.99 per month."));
    let saved = site
        .text(
            "SELECT concat_ws(' ', name, day_of_month, reminder_days, r.amount, frequency, \
                              start_month, r.note, e.status, e.month) \
             FROM subscriptions s JOIN recurring_entries r ON r.id = s.recurring_entry_id \
             JOIN budget_entries e ON e.recurring_entry_id = r.id",
        )
        .await;
    assert_eq!(
        saved,
        "Series 28 7 15.99 monthly 2026-07-01 Series expected 2026-07-01"
    );
    assert!(
        text_of(&mut browser, "/budget")
            .await
            .contains("To confirm")
    );
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn an_entry_already_typed_is_not_counted_twice(db: PgPool) {
    let site = Site::in_july_2026(db).await;
    let same = site.entry("Subscriptions", "2026-07", "15.99").await;
    let other = site.entry("Subscriptions", "2026-07", "3").await;
    let mut browser = site.logged_in(1).await;
    let (path, form) = (format!("{LIST}/new"), new_form(&site).await);
    let answer = browser.post(&path, &with(&form, &[])).await;
    let text = plain(&answer.body);
    assert!(text.contains("Some entries of the budget look like this subscription:"));
    assert!(!text.contains("Choose an answer"));
    // The only one with the same amount is chosen.
    assert!(answer.body.contains(&format!("value=\"{same}\" checked")));
    let proposed = format!("{same},{other}");
    for (chosen, shown) in [
        ("", &proposed),
        ("999", &proposed),
        ("none", &same.to_string()),
    ] {
        let changes = [("same_entry", chosen), ("proposed_entries", shown.as_str())];
        let answer = browser.post(&path, &with(&form, &changes)).await;
        assert!(
            plain(&answer.body).contains("Choose an answer before saving."),
            "{chosen}"
        );
    }
    assert_eq!(site.number("SELECT count(*) FROM subscriptions").await, 0);

    let same = same.to_string();
    let changes = [
        ("same_entry", same.as_str()),
        ("proposed_entries", &proposed),
    ];
    assert_eq!(
        browser.post(&path, &with(&form, &changes)).await.location(),
        LIST
    );
    // The entry takes the place of the expected one.
    assert_eq!(site.number("SELECT count(*) FROM budget_entries").await, 2);
    assert_eq!(
        site.number("SELECT count(recurring_entry_id) FROM budget_entries")
            .await,
        1
    );

    let other = other.to_string();
    let changes = [
        ("name", "Second"),
        ("same_entry", "none"),
        ("proposed_entries", &other),
    ];
    assert_eq!(
        browser.post(&path, &with(&form, &changes)).await.location(),
        LIST
    );
    assert_eq!(site.number("SELECT count(*) FROM budget_entries").await, 3);

    // No question when nothing is due this month, or in another category.
    for (name, value) in [
        ("first_payment_on", "2026-08-01"),
        ("category", &site.category("Leisure").await),
    ] {
        let answer = browser.post(&path, &with(&form, &[(name, value)])).await;
        assert_eq!(answer.location(), LIST, "{name}");
    }
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_recurring_entry_is_followed_without_change(db: PgPool) {
    let site = Site::in_july_2026(db).await;
    let id = site.recurring("Leisure", "2026-01", "yearly", "49").await;
    // Not proposed: a loan, a tax, money coming in, an old one.
    site.recurring("Loan payment", "2026-01", "monthly", "500")
        .await;
    site.recurring("Income tax", "2026-01", "monthly", "50")
        .await;
    site.recurring("Salary", "2026-01", "monthly", "2000").await;
    let old = site.recurring("Fuel", "2026-01", "monthly", "5").await;
    run(
        &site,
        &format!("UPDATE recurring_entries SET end_month = '2026-06-01' WHERE id = {old}"),
    )
    .await;
    let mut browser = site.logged_in(1).await;
    let page = browser.get(LIST).await.body;
    assert_eq!(page.matches("/subscriptions/track/").count(), 1);
    let path = format!("{LIST}/track/{id}");
    let page = browser.get(&path).await.body;
    assert!(page.contains("value=\"Invented\"") && page.contains("value=\"15\" selected"));
    assert!(plain(&page).contains("\u{20ac}49.00 per year, since January 2026"));
    let form = |day| {
        [
            ("name", "Pool"),
            ("day_of_month", day),
            ("reminder_days", "15"),
        ]
    };
    for (day, error) in [
        ("0", "between 1 and 31"),
        ("32", "between 1 and 31"),
        ("x", "Enter a whole number."),
        ("", "This field is required."),
    ] {
        let answer = browser.post(&path, &form(day)).await;
        assert!(plain(&answer.body).contains(error), "{day}");
    }
    assert_eq!(browser.post(&path, &form("31")).await.location(), LIST);
    let text = text_of(&mut browser, LIST).await;
    assert!(text.contains("Subscription followed: Pool."));
    assert!(text.contains("Average cost per month \u{20ac}4.08"));
    assert_eq!(browser.get(&path).await.location(), LIST);
    assert!(
        text_of(&mut browser, LIST)
            .await
            .contains("already followed")
    );
    let saved = "SELECT concat_ws(' ', amount, note, frequency) FROM recurring_entries";
    assert_eq!(
        site.text(&format!("{saved} WHERE id = {id}")).await,
        "49.00 Invented yearly"
    );
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_subscription_is_changed(db: PgPool) {
    let site = Site::in_july_2026(db).await;
    let id = site
        .subscription("Series", "2026-02", 31, "monthly", "10")
        .await;
    run(&site, "UPDATE recurring_entries SET note = 'Series'").await;
    run(&site, "INSERT INTO budget_entries (month, status, source, recurring_entry_id, category_id, amount, member_id) SELECT '2026-06-01', 'actual', 'recurring', id, category_id, amount, member_id FROM recurring_entries").await;
    let mut browser = site.logged_in(1).await;
    let path = format!("{LIST}/{id}/edit");
    // The 31st of February.
    assert!(
        browser
            .get(&path)
            .await
            .body
            .contains("value=\"2026-02-28\"")
    );
    let form = new_form(&site).await;
    let changes = [
        ("name", "Films"),
        ("amount", "11.50"),
        ("first_payment_on", "2026-02-28"),
        ("decision_deadline", "2026-08-10"),
    ];
    assert_eq!(
        browser.post(&path, &with(&form, &changes)).await.location(),
        LIST
    );
    let text = text_of(&mut browser, LIST).await;
    assert!(text.contains("Subscription changed: Films, \u{20ac}11.50 per month."));
    assert!(text.contains("Decide before 10 Aug 2026"));
    assert!(text.contains("Latest amount paid: \u{20ac}10.00. Update?"));
    // Still the 31st, and the note follows the name. The confirmed entry does not change.
    assert_eq!(
        site.number("SELECT day_of_month::bigint FROM subscriptions")
            .await,
        31
    );
    assert_eq!(
        site.text("SELECT note FROM recurring_entries").await,
        "Films"
    );
    let amounts = "SELECT string_agg(amount::text, ' ' ORDER BY month) FROM budget_entries";
    assert_eq!(site.text(amounts).await, "10.00 11.50");

    let answer = browser
        .post_from(LIST, &format!("{LIST}/{id}/amount"), &[])
        .await;
    assert_eq!(answer.location(), LIST);
    let text = text_of(&mut browser, LIST).await;
    assert!(text.contains("Films: \u{20ac}10.00 per month from the next entries on."));
    assert!(!text.contains("Latest amount paid"));
    assert_eq!(site.text(amounts).await, "10.00 10.00");

    run(
        &site,
        "UPDATE recurring_entries SET end_month = '2026-09-01'",
    )
    .await;
    let answer = browser
        .post(&path, &with(&form, &[("first_payment_on", "2026-10-01")]))
        .await;
    assert!(plain(&answer.body).contains("The subscription ends in September 2026"));
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_subscription_is_cancelled_then_resumed(db: PgPool) {
    let site = Site::in_july_2026(db).await;
    let id = site
        .subscription("Music", "2026-01", 25, "monthly", "12")
        .await;
    for (month, amount) in [("2025-12", 9), ("2026-05", 12), ("2026-06", 12)] {
        run(&site, &format!("INSERT INTO budget_entries (month, status, source, recurring_entry_id, category_id, amount, member_id) SELECT '{month}-01', 'actual', 'recurring', id, category_id, {amount}, member_id FROM recurring_entries")).await;
    }
    let mut browser = site.logged_in(1).await;
    let detail = format!("{LIST}/{id}");
    let text = text_of(&mut browser, &detail).await;
    assert!(
        text.contains("Paid in 2026 \u{20ac}24.00 June 2026 \u{20ac}12.00"),
        "{text}"
    );
    assert!(text.contains("Next payment on 25 Jul 2026 Reminder by email: no"));

    let path = format!("{detail}/cancel");
    // The latest payment, past or confirmed.
    assert!(browser.get(&path).await.body.contains("value=\"2026-06\""));
    let answer = browser.post(&path, &[("last_month", "2026-13")]).await;
    assert!(plain(&answer.body).contains("Invalid month"));
    assert_eq!(
        browser
            .post(&path, &[("last_month", "2026-07")])
            .await
            .location(),
        LIST
    );
    let text = text_of(&mut browser, LIST).await;
    assert!(
        text.contains("Music: last payment in July 2026.") && text.contains("Ends in July 2026")
    );
    assert_eq!(
        browser
            .post(&path, &[("last_month", "2026-06")])
            .await
            .location(),
        LIST
    );
    assert!(
        text_of(&mut browser, &detail)
            .await
            .contains("Cancelled, last month: June 2026")
    );
    assert!(
        !text_of(&mut browser, "/budget")
            .await
            .contains("To confirm")
    );

    let answer = browser
        .post_from(&detail, &format!("{detail}/resume"), &[])
        .await;
    assert_eq!(answer.location(), detail);
    let text = text_of(&mut browser, &detail).await;
    assert!(text.contains("Music: subscription resumed") && text.contains("25 Jul 2026"));

    // Before the first payment: switched off, without a last month.
    browser.post(&path, &[("last_month", "2025-12")]).await;
    assert!(
        text_of(&mut browser, LIST)
            .await
            .contains("Music: stopped before the first payment.")
    );
    assert_eq!(
        site.number("SELECT count(end_month) FROM recurring_entries")
            .await,
        0
    );
    assert!(text_of(&mut browser, &detail).await.contains("Paused"));
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_subscription_is_deleted_in_two_ways(db: PgPool) {
    let site = Site::in_july_2026(db).await;
    let [music, paper, _] = examples(&site).await;
    for (status, month) in [
        ("actual", "2026-05"),
        ("expected", "2026-06"),
        ("expected", "2026-07"),
    ] {
        run(&site, &format!("INSERT INTO budget_entries (month, status, source, recurring_entry_id, category_id, amount, member_id) SELECT '{month}-01', '{status}', 'recurring', id, category_id, amount, member_id FROM recurring_entries WHERE amount = 12")).await;
    }
    let mut browser = site.logged_in(2).await;
    let path = format!("{LIST}/{paper}/delete");
    // Neither choice: the question again.
    let answer = browser.post(&path, &[("choice", "x")]).await;
    assert!(plain(&answer.body).contains("Delete Paper?"));
    browser.post(&path, &[("choice", "tracking")]).await;
    let text = text_of(&mut browser, LIST).await;
    assert!(text.contains("Paper: no longer followed") && text.contains("not followed here yet"));
    let path = format!("{LIST}/{music}/delete");
    browser.post(&path, &[("choice", "recurring")]).await;
    assert!(
        text_of(&mut browser, LIST)
            .await
            .contains("recurring entry deleted")
    );
    let left = "SELECT string_agg(status, ' ' ORDER BY month) FROM budget_entries";
    assert_eq!(site.text(left).await, "actual expected");
    assert_eq!(
        site.number("SELECT count(recurring_entry_id) FROM budget_entries")
            .await,
        0
    );

    // Gone: said once, for every page and every action.
    for action in ["", "/edit", "/cancel", "/delete"] {
        assert_eq!(
            browser
                .get(&format!("{LIST}/{music}{action}"))
                .await
                .location(),
            LIST
        );
        assert!(
            text_of(&mut browser, LIST)
                .await
                .contains("no longer exists")
        );
    }
    for (action, field) in [
        ("edit", ("name", "x")),
        ("cancel", ("last_month", "2026-07")),
        ("delete", ("choice", "tracking")),
        ("resume", ("", "")),
        ("amount", ("", "")),
    ] {
        let path = format!("{LIST}/{music}/{action}");
        assert_eq!(
            browser.post_from(LIST, &path, &[field]).await.location(),
            LIST,
            "{action}"
        );
    }
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn no_subscription_action_works_without_login_nor_token(db: PgPool) {
    let site = Site::in_july_2026(db).await;
    let id = site
        .subscription("Music", "2026-01", 25, "monthly", "12")
        .await;
    let (mut stranger, mut user) = (site.browser(), site.logged_in(1).await);
    for action in ["edit", "cancel", "delete", "resume", "amount"] {
        let path = format!("{LIST}/{id}/{action}");
        assert_eq!(stranger.post_raw(&path, &[]).await.location(), "/login");
        assert_eq!(
            user.post_raw(&path, &[]).await.status,
            StatusCode::FORBIDDEN
        );
    }
    for action in ["resume", "amount"] {
        let answer = user.get(&format!("{LIST}/{id}/{action}")).await;
        assert_eq!(answer.status, StatusCode::METHOD_NOT_ALLOWED);
    }
    let answer = user
        .send(Method::POST, &format!("{LIST}/panel"), &[], String::new())
        .await;
    assert!(answer.status.is_client_error());
}
