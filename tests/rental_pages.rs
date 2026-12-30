#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Pages of the rental simulator. The calculations have their own tests, in `rental.rs`.

mod common;

use axum::http::StatusCode;
use common::{Browser, Site, plain};
use pecule::simulators::rental::FIELDS;
use sqlx::PgPool;

/// The example of the page, with some fields changed.
fn form<'a>(changes: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
    let mut fields: Vec<(&str, &str)> = FIELDS
        .iter()
        .map(|field| (field.name.as_str(), field.example))
        .collect();
    fields.push(("year", "2026"));
    for (name, value) in changes {
        fields.retain(|(known, _)| known != name);
        fields.push((name, value));
    }
    fields
}

async fn results(browser: &mut Browser, changes: &[(&str, &str)]) -> String {
    let answer = browser
        .htmx("/rental", "/rental/results", &form(changes))
        .await;
    assert_eq!(answer.status, StatusCode::OK);
    plain(&answer.body)
}

const OWNED: [(&str, &str); 7] = [
    ("property_mode", "owned"),
    ("purchase_date", "2018-06-15"),
    ("purchase_price", "120000"),
    ("market_value", "180000"),
    ("letting_works", "4000"),
    ("letting_furniture", "6000"),
    ("price", "wrong, but not used"),
];

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_page_opens_with_an_example_and_calculates_what_is_typed(db: PgPool) {
    let site = Site::ready(db).await;
    let mut browser = site.logged_in(2).await;
    let page = plain(&browser.get("/rental").await.body);
    assert!(page.contains("Monthly cash flow after tax"));
    assert!(page.contains("With the best regime in"));

    // Fields of the other situation never block.
    let part = results(&mut browser, &OWNED).await;
    assert!(part.contains("No current loan: the property is entirely paid."));
    assert!(part.contains("Cost (market value + works + furniture)"));

    let whole = browser
        .post_from("/rental", "/rental/results", &form(&[("price", "54321")]))
        .await;
    assert!(whole.body.contains("<html") && whole.body.contains("value=\"54321\""));
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn what_is_wrong_is_told(db: PgPool) {
    let site = Site::ready(db).await;
    let mut browser = site.logged_in(2).await;
    let cases: [(&[(&str, &str)], &str); 7] = [
        (&[("price", "0")], "The price must be above 0."),
        (
            &[("facade_share", "20.5")],
            "must add up to 100% (now 105.5%)",
        ),
        (&[("floor_area", "40")], "To type with the floor area."),
        (&[("sale_year", "2090")], "between 2026 and 2045"),
        (&[("year", "1999")], "Tax year: "),
        (
            &[("year", "2090")],
            "The tax parameters of 2090 are not complete",
        ),
        (
            &[("property_mode", "owned")],
            "Purchase price: Needed for a property already owned.",
        ),
    ];
    for (changes, message) in cases {
        let part = results(&mut browser, changes).await;
        assert!(part.contains(message), "{changes:?}: {part}");
    }
    // The growing insurance of a loan of another age would overflow.
    let mut far = OWNED.to_vec();
    far.extend([
        ("loan1_capital", "10000"),
        ("loan1_rate", "3"),
        ("loan1_duration_months", "480"),
        ("loan1_first_payment_on", "9999-12-31"),
        ("loan1_insurance_growth", "20"),
        ("loan1_insurance", "99999999"),
    ]);
    let part = results(&mut browser, &far).await;
    assert!(part.contains("Loan 1: date of the 1st payment: "), "{part}");
    far.retain(|(name, _)| *name != "loan1_first_payment_on");
    far.push(("loan1_first_payment_on", "2100-12-31"));
    let part = results(&mut browser, &far).await;
    assert!(part.contains("Monthly cash flow after tax"), "{part}");
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_largest_numbers_do_not_break_the_calculation(db: PgPool) {
    let site = Site::ready(db).await;
    let mut browser = site.logged_in(2).await;
    let mut largest: Vec<(&str, &str)> = Vec::new();
    for field in FIELDS.iter() {
        let value = match field.unit {
            Some("unit.euro" | "unit.euro_year" | "unit.euro_month") => "99999999",
            _ => match field.name.as_str() {
                "nominal_rate" | "loan1_rate" => "30",
                "rent_growth" | "cost_growth" | "property_growth" => "20",
                "duration_months" | "loan1_duration_months" => "480",
                "loan1_first_payment_on" => "2100-12-31",
                "purchase_date" => "2000-01-01",
                _ => continue,
            },
        };
        largest.push((&field.name, value));
    }
    for mode in ["purchase", "owned"] {
        let mut changes = largest.clone();
        changes.push(("property_mode", mode));
        let part = results(&mut browser, &changes).await;
        assert!(part.contains("Indicative simulation"), "{part}");
        assert!(!part.contains("cannot be calculated"), "{part}");
    }
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn a_scenario_keeps_only_the_fields_of_its_situation(db: PgPool) {
    let site = Site::ready(db).await;
    let mut browser = site.logged_in(2).await;
    let mut address = String::new();
    for name in ["Flat A", "Flat B"] {
        let mut changes = OWNED.to_vec();
        changes.extend([("name", name), ("notes", "Near the park")]);
        let answer = browser
            .post_from("/rental", "/rental/scenarios/new", &form(&changes))
            .await;
        assert_eq!(answer.status, StatusCode::SEE_OTHER, "{}", answer.body);
        address = answer.location().to_owned();
    }
    let kept: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM scenarios WHERE inputs ? 'price' OR NOT inputs ? 'market_value'",
    )
    .fetch_one(&site.db)
    .await
    .unwrap();
    assert_eq!(kept, 0);

    let page = browser.get(&address).await.body;
    // The other situation shows its example again.
    assert!(page.contains("value=\"180000\"") && page.contains("value=\"150000\""));
    assert!(page.contains("Near the park"));
    let list = plain(&browser.get("/rental/scenarios").await.body);
    assert!(list.contains("Year 2026") && list.contains("/ month"));
    let compared = plain(&browser.get("/rental/compare?ids=1,2").await.body);
    assert!(compared.contains("Micro-foncier (year 1)"));
    assert!(!compared.contains("With the other TMI"));
}
