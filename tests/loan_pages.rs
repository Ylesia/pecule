#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Pages of the loan simulator. The calculations have their own tests, in `loan.rs`.

mod common;

use axum::http::StatusCode;
use common::{Browser, Site, plain};
use sqlx::PgPool;

/// The example of the page, with some fields changed.
fn form<'a>(changes: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
    let mut fields = vec![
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
    for (name, value) in changes {
        fields.retain(|(known, _)| known != name);
        fields.push((name, value));
    }
    fields
}

async fn results(browser: &mut Browser, changes: &[(&str, &str)]) -> String {
    let answer = browser.htmx("/loan", "/loan/results", &form(changes)).await;
    assert_eq!(answer.status, StatusCode::OK);
    answer.body
}

/// Saves a scenario and gives its address.
async fn save(browser: &mut Browser, changes: &[(&str, &str)]) -> String {
    let answer = browser
        .post_from("/loan", "/loan/scenarios/new", &form(changes))
        .await;
    assert_eq!(answer.status, StatusCode::SEE_OTHER, "{}", answer.body);
    answer.location().to_owned()
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_page_opens_with_an_example_and_calculates_what_is_typed(db: PgPool) {
    let site = Site::ready(db).await;
    let mut browser = site.logged_in(2).await;
    let page = plain(&browser.get("/loan").await.body);
    // 200,000 over 20 years at 3.6 %, and 50 a month of insurance.
    assert!(page.contains("\u{20ac}1,220.22"));
    assert!(page.contains("invented example"));

    let part = results(&mut browser, &[("rate", "0"), ("insurance_rate", "")]).await;
    // Only the results: no menu, no form.
    assert!(!part.contains("<html") && !part.contains("<form"));
    assert!(plain(&part).contains("\u{20ac}833.33"));

    // Without JavaScript, the whole page comes back with what was typed.
    let whole = browser
        .post_from("/loan", "/loan/results", &form(&[("principal", "54321")]))
        .await;
    assert!(whole.body.contains("<html") && whole.body.contains("value=\"54321\""));
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_wrong_field_is_named_and_a_hidden_one_never_blocks(db: PgPool) {
    let site = Site::ready(db).await;
    let mut browser = site.logged_in(2).await;
    let part = results(&mut browser, &[("principal", "abc")]).await;
    assert!(plain(&part).contains("Amount borrowed: Invalid number"));
    assert!(part.contains("\"principal\":\"Invalid number"));
    // The amount is what is searched: what stays typed in its field is ignored.
    let changes = [
        ("principal", "abc"),
        ("solve_for", "principal"),
        ("total_monthly_payment", "1200"),
    ];
    assert!(plain(&results(&mut browser, &changes).await).contains("Amount you can borrow"));
    // An incomplete optional section does not block the rest.
    let part = plain(&results(&mut browser, &[("prepayment_amount", "5000")]).await);
    assert!(part.contains("Enter the payment after which you repay."));
    assert!(part.contains("\u{20ac}1,220.22"));
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_scenario_is_saved_opened_changed_copied_and_deleted(db: PgPool) {
    let site = Site::ready(db).await;
    let mut browser = site.logged_in(2).await;
    let first = save(
        &mut browser,
        &[("name", "House <b>"), ("remaining_capital", "77")],
    )
    .await;
    let page = browser.get(&first).await.body;
    assert!(page.contains("House &#60;b&#62;") && !page.contains("House <b>"));
    assert!(plain(&page).contains("Created by Partner2"));
    // The capital of a current loan was hidden: the number of the example is not kept.
    assert_eq!(
        site.text("SELECT inputs ->> 'remaining_capital' FROM scenarios")
            .await,
        ""
    );

    let answer = browser
        .post_from(
            &first,
            &format!("{first}/save"),
            &form(&[("name", "Flat"), ("rate", "4")]),
        )
        .await;
    assert_eq!(answer.location(), first);
    assert_eq!(site.text("SELECT name FROM scenarios").await, "Flat");

    let copy = browser
        .post_from(&first, &format!("{first}/duplicate"), &[])
        .await;
    let copy = copy.location().to_owned();
    assert!(plain(&browser.get(&copy).await.body).contains("Flat (copy)"));

    // Reading the question deletes nothing.
    let delete = format!("{copy}/delete");
    assert!(browser.get(&delete).await.body.contains("Flat (copy)"));
    assert_eq!(site.number("SELECT count(*) FROM scenarios").await, 2);
    assert_eq!(
        browser.post(&delete, &[]).await.location(),
        "/loan/scenarios"
    );
    assert_eq!(browser.get(&copy).await.status, StatusCode::NOT_FOUND);
    assert_eq!(site.number("SELECT count(*) FROM scenarios").await, 1);
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_loan_that_cannot_be_calculated_is_not_saved(db: PgPool) {
    let site = Site::ready(db).await;
    let mut browser = site.logged_in(2).await;
    for changes in [
        vec![("name", "")],
        vec![("name", "Ok"), ("rate", "")],
        vec![("name", "Ok"), ("arrangement_fee", "300000")],
    ] {
        let answer = browser
            .post_from("/loan", "/loan/scenarios/new", &form(&changes))
            .await;
        assert!(
            plain(&answer.body).contains("Scenario not saved"),
            "{changes:?}"
        );
    }
    assert_eq!(site.number("SELECT count(*) FROM scenarios").await, 0);
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn two_or_three_scenarios_are_compared(db: PgPool) {
    let site = Site::ready(db).await;
    let mut browser = site.logged_in(2).await;
    for (name, rate, principal) in [
        ("Low", "3", "200000"),
        ("High", "4", "200000"),
        ("Small", "4", "100000"),
    ] {
        save(
            &mut browser,
            &[("name", name), ("rate", rate), ("principal", principal)],
        )
        .await;
    }
    let list = plain(&browser.get("/loan/scenarios").await.body);
    assert!(list.contains("Low") && list.contains("Mortgage \u{b7} new loan"));
    let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM scenarios ORDER BY id")
        .fetch_all(&site.db)
        .await
        .unwrap();
    let address = |ids: &[i64]| {
        let ids: Vec<_> = ids.iter().map(|id| format!("ids={id}")).collect();
        format!("/loan/compare?{}", ids.join("&"))
    };
    let page = browser.get(&address(&ids[..2])).await.body;
    assert!(page.contains("best-value") && page.contains("lowest cost"));
    // The cheapest of two different amounts says nothing.
    let page = browser.get(&address(&ids)).await.body;
    assert!(!page.contains("best-value") && page.contains("The amounts borrowed are different"));
    let page = plain(&browser.get(&address(&ids[..1])).await.body);
    assert!(page.contains("Choose 2 or 3 different scenarios"));
    let page = plain(&browser.get(&address(&[ids[0], 999])).await.body);
    assert!(page.contains("999") && page.contains("not found"));
}
