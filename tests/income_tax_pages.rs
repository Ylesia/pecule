#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Pages of the income tax simulator. The calculations have their own tests, in `income_tax.rs`.

mod common;

use axum::http::StatusCode;
use common::{ALL_ON, Browser, Site, plain};
use pecule::{db, i18n::Lang, modules::ModuleSwitches, simulators::income_tax::FIELDS};
use sqlx::PgPool;

const EXAMPLE: [(&str, &str); 6] = [
    ("year", "2026"),
    ("filing", "couple"),
    ("partner1_taxable_salary", "32000"),
    ("partner1_work_expenses_mode", "flat"),
    ("partner2_taxable_salary", "24000"),
    ("partner2_work_expenses_mode", "flat"),
];
const SINGLE: (&str, &str) = ("filing", "single");

fn form<'a>(changes: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
    let mut fields = EXAMPLE.to_vec();
    for (name, value) in changes {
        fields.retain(|(known, _)| known != name);
        fields.push((name, value));
    }
    fields
}

async fn part(browser: &mut Browser, path: &str, changes: &[(&str, &str)]) -> String {
    let answer = browser.htmx("/income-tax", path, &form(changes)).await;
    assert_eq!(answer.status, StatusCode::OK);
    answer.body
}

async fn results(browser: &mut Browser, changes: &[(&str, &str)]) -> String {
    plain(&part(browser, "/income-tax/results", changes).await)
}

async fn rates(browser: &mut Browser, changes: &[(&str, &str)]) -> String {
    plain(&part(browser, "/income-tax/withholding/results", changes).await)
}

/// Value of the hidden field that keeps the last amounts of the rental scenario.
fn copy(page: &str) -> String {
    let (_, rest) = page.split_once("name=\"rental_copy\" value=\"").unwrap();
    rest.split('"').next().unwrap().replace("&#34;", "\"")
}

/// Saves a letting, and returns the address of its page.
async fn save_rental(browser: &mut Browser, page: &str, path: &str, rent: &str) -> String {
    let mut fields: Vec<(&str, &str)> = pecule::simulators::rental::FIELDS
        .iter()
        .map(|field| (field.name.as_str(), field.example))
        .collect();
    fields.retain(|(name, _)| *name != "furnished_rent");
    fields.extend([
        ("year", "2026"),
        ("name", "Studio"),
        ("furnished_rent", rent),
    ]);
    let answer = browser.post_from(page, path, &fields).await;
    assert_eq!(answer.status, StatusCode::SEE_OTHER, "{}", answer.body);
    answer.location().to_owned()
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_page_opens_with_an_example_and_calculates_what_is_typed(db: PgPool) {
    let site = Site::ready(db).await;
    let mut browser = site.logged_in(2).await;
    let page = plain(&browser.get("/income-tax").await.body);
    assert!(page.contains("€2,751"), "{page}");
    assert!(results(&mut browser, &[]).await.contains("€2,751"));

    // Without JavaScript, the whole page.
    let changes = form(&[("partner1_taxable_salary", "54321")]);
    let whole = browser
        .post_from("/income-tax", "/income-tax/results", &changes)
        .await;
    assert!(whole.body.contains("<html") && whole.body.contains("value=\"54321\""));
}

/// 32,000 - 10% = 28,800: (28,800 - 11,855) x 11% = 1,863.95, less a relief of 71.56. Then
/// 1,792.39 / 32,000 = 5.6%, and 5.6% x 32,000 / 12 = 149.33.
#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn one_person_has_one_share_and_one_rate(db: PgPool) {
    let site = Site::ready(db).await;
    let mut browser = site.logged_in(2).await;
    let changes = [
        SINGLE,
        // Hidden: neither counted nor blocking.
        ("partner2_taxable_salary", "wrong"),
        ("partner2_dividends", "5000"),
    ];
    let page = results(&mut browser, &changes).await;
    assert!(page.contains("€1,792"), "{page}");
    assert!(!page.contains("Partner2"), "{page}");

    let page = rates(&mut browser, &changes).await;
    assert!(page.contains("Your rate 5.6%"), "{page}");
    assert!(page.contains("€149.33"), "{page}");
    for absent in ["Partner2", "Common rate", "Different rates", "couple"] {
        assert!(!page.contains(absent), "{absent}: {page}");
    }
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn what_is_wrong_is_told(db: PgPool) {
    let site = Site::ready(db).await;
    let mut browser = site.logged_in(2).await;
    let cases: [(&[(&str, &str)], &str); 5] = [
        (&[("children", "16")], "15"),
        (
            &[("children", "1"), ("children_under_6", "2")],
            "Children under 6",
        ),
        (
            &[("partner1_work_expenses_mode", "actual")],
            "amount of the actual expenses: give",
        ),
        (&[("year", "2090")], "2090 are not complete"),
        (&[("filing", "crowd")], "Tax return: Select"),
    ];
    for (changes, message) in cases {
        let page = results(&mut browser, changes).await;
        assert!(page.contains(message), "{changes:?}: {page}");
        assert!(!page.contains("Marginal"), "{changes:?}: {page}");
    }
    // Without the income of the scenario, the rates would be wrong.
    let page = rates(&mut browser, &[("scenario", "99")]).await;
    assert!(page.contains("no longer exists"), "{page}");
    assert!(!page.contains("Total withheld"), "{page}");
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_largest_numbers_do_not_break_the_calculation(db: PgPool) {
    let site = Site::ready(db).await;
    let mut browser = site.logged_in(2).await;
    let amounts = FIELDS.iter().filter(|field| field.unit.is_some());
    let largest: Vec<(&str, &str)> = amounts
        .map(|field| (field.name.as_str(), "99999999"))
        .collect();
    assert!(largest.len() > 30);
    for filing in ["couple", "single"] {
        for regime in ["micro_foncier", "foncier_deficit", "lmnp_reel"] {
            let mut changes = largest.clone();
            changes.extend([
                ("filing", filing),
                ("children", "15"),
                ("children_under_6", "3"),
                ("rental_mode", "typed"),
                ("rental_regime", regime),
            ]);
            let page = results(&mut browser, &changes).await;
            assert!(page.contains("Indicative simulation"), "{page}");
            assert!(page.contains("Marginal"), "{page}");
            let page = rates(&mut browser, &changes).await;
            assert!(page.contains("Good to know"), "{page}");
        }
    }
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn the_amounts_of_a_rental_scenario_are_read_again_each_time(db: PgPool) {
    let site = Site::ready(db).await;
    let mut browser = site.logged_in(2).await;
    let rental = save_rental(&mut browser, "/rental", "/rental/scenarios/new", "750").await;
    let mut changes = vec![
        ("rental_mode", "scenario"),
        ("rental_scenario", "1"),
        ("rental_scenario_regime", "micro_bic"),
    ];
    let first = part(&mut browser, "/income-tax/results", &changes).await;
    assert!(first.contains("Studio") && first.contains("id=\"rental-effect\""));
    assert!(!first.contains("rental-changed"));

    let kept = copy(&first);
    changes.push(("rental_copy", &kept));
    save_rental(&mut browser, &rental, &format!("{rental}/save"), "900").await;
    let second = part(&mut browser, "/income-tax/results", &changes).await;
    assert!(second.contains("rental-changed"), "{second}");
    assert_ne!(copy(&second), kept);

    // Saved with its last values, which are used once the letting is deleted.
    let mut named = form(&changes);
    named.push(("name", "Our tax"));
    let saved = browser
        .post_from("/income-tax", "/income-tax/scenarios/new", &named)
        .await;
    let address = saved.location().to_owned();
    let delete = format!("{rental}/delete");
    browser.post_from(&delete, &delete, &[]).await;
    let page = browser.get(&address).await.body;
    assert!(page.contains("was deleted. The calculation uses"), "{page}");
    assert!(page.contains("id=\"rental-effect\""));
}

/// The amounts typed by hand still work, and nothing of the letting saved is lost.
#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn nothing_is_read_from_a_rental_module_switched_off(db: PgPool) {
    let site = Site::ready(db).await;
    let mut browser = site.logged_in(2).await;
    save_rental(&mut browser, "/rental", "/rental/scenarios/new", "750").await;
    let import = [
        ("rental_mode", "scenario"),
        ("rental_scenario", "1"),
        ("rental_scenario_regime", "micro_bic"),
    ];
    let kept = copy(&part(&mut browser, "/income-tax/results", &import).await);
    let mut named = form(&import);
    named.extend([("rental_copy", kept.as_str()), ("name", "Our tax")]);
    let saved = browser
        .post_from("/income-tax", "/income-tax/scenarios/new", &named)
        .await;
    let address = saved.location().to_owned();

    let switches = ModuleSwitches {
        rental: false,
        ..ALL_ON
    };
    db::settings::save(&site.db, Lang::En, switches)
        .await
        .unwrap();
    let page = browser.get("/income-tax").await.body;
    assert!(!page.contains("/rental\"") && !page.contains("Studio"));
    assert!(!page.contains("value=\"scenario\""));
    let typed = [
        ("rental_mode", "typed"),
        ("rental_regime", "micro_bic"),
        ("rental_revenue", "9000"),
    ];
    let answer = part(&mut browser, "/income-tax/results", &typed).await;
    assert!(answer.contains("id=\"rental-effect\""));

    let page = browser.get(&address).await.body;
    assert!(page.contains("the rental module is off"), "{page}");
    assert!(!page.contains("id=\"rental-effect\"") && !page.contains("/rental\""));
    assert_eq!(copy(&page), kept);
    for path in [
        "/income-tax/scenarios",
        "/income-tax/withholding?scenario=1",
        "/income-tax/withholding?scenario=2",
    ] {
        let page = browser.get(path).await;
        assert_eq!(page.status, StatusCode::OK);
        assert!(!page.body.contains("/rental\""), "{path}");
    }
    // Saved again while the module is off, then on again: the import works as before.
    named.retain(|(name, _)| *name != "name");
    named.push(("name", "Our tax, later"));
    let save = format!("{address}/save");
    let saved = browser.post_from(&address, &save, &named).await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    db::settings::save(&site.db, Lang::En, ALL_ON)
        .await
        .unwrap();
    let page = browser.get(&address).await.body;
    assert!(page.contains("id=\"rental-effect\"") && page.contains("Studio"));
}

#[sqlx::test(migrator = "pecule::db::MIGRATIONS")]
async fn scenarios_are_listed_compared_and_used_for_the_rates(db: PgPool) {
    let site = Site::ready(db).await;
    let mut browser = site.logged_in(2).await;
    let cases: [&[(&str, &str)]; 2] = [
        &[("name", "Example")],
        &[("name", "Alone"), SINGLE, ("donations", "300")],
    ];
    for changes in cases {
        let answer = browser
            .post_from("/income-tax", "/income-tax/scenarios/new", &form(changes))
            .await;
        assert_eq!(answer.status, StatusCode::SEE_OTHER, "{}", answer.body);
    }
    let list = plain(&browser.get("/income-tax/scenarios").await.body);
    assert!(list.contains("€2,751") && list.contains("Alone"), "{list}");
    let compared = plain(&browser.get("/income-tax/compare?ids=1,2").await.body);
    assert!(compared.contains("€2,751"), "{compared}");
    let page = browser.get("/income-tax/withholding?scenario=2").await;
    let page = plain(&page.body);
    assert!(
        page.contains("Your rate") && page.contains("donations"),
        "{page}"
    );
    // Only the number of a scenario is accepted in the address.
    let page = browser
        .get("/income-tax/withholding?scenario=x&partner1_taxable_salary=77777")
        .await;
    assert!(!page.body.contains("77777"));
}
