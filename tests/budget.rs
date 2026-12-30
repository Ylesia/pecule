#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Budget calculations against the recorded values of `tests/golden`.

mod golden_support;

use golden_support::{assert_all_checked, check};
use jiff::civil::Date;
use pecule::domain::{
    budget::{self, Entry, GridCategory, GridGroup, Section, Totals},
    dates,
    subscriptions::{self, Schedule},
};
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::json;

#[test]
fn every_recorded_function_is_checked() {
    assert_all_checked("budget", include_str!("budget.rs"));
}

#[test]
fn months() {
    check("budget/elapsed_months", |i| {
        Ok(dates::elapsed_months(i.get("start"), i.get("month")))
    });
    check("budget/previous_month", |i| {
        Ok(dates::previous_month(i.get("month")))
    });
    check("budget/next_month", |i| {
        Ok(dates::next_month(i.get("month")))
    });
    check("budget/add_months", |i| {
        Ok(dates::add_months(i.get("month"), i.get("count")))
    });
    check("budget/elapsed_month_count", |i| {
        Ok(budget::elapsed_month_count(i.get("year"), i.get("today")))
    });
}

#[test]
fn month_totals() {
    let totals = |i: golden_support::Input| {
        let with_expected = i.0.get("with_expected").is_some_and(|value| value == true);
        Ok(budget::month_totals(
            &i.get::<Vec<Entry>>("entries"),
            with_expected,
        ))
    };
    check("budget/month_totals", totals);
    check("budget/month_totals_random", totals);
    check("budget/counted_entries", |i| {
        let entries: Vec<Entry> = i.get("entries");
        Ok(budget::counted_entries(&entries, i.get("with_expected"))
            .cloned()
            .collect::<Vec<_>>())
    });
    check("budget/totals_or_none", |i| {
        Ok(budget::totals_or_none(&i.get::<Vec<Entry>>("entries")))
    });
    check("budget/totals_by_month", |i| {
        Ok(budget::totals_by_month(&i.get::<Vec<Entry>>("entries")))
    });
}

#[test]
fn indicators() {
    check("budget/savings_rate", |i| {
        Ok(budget::savings_rate(i.get("savings"), i.get("income")))
    });
    check("budget/savings_rate_tone", |i| {
        Ok(budget::savings_rate_tone(i.get("rate")))
    });
    check("budget/left_to_live_on", |i| {
        Ok(budget::left_to_live_on(
            i.get("income"),
            i.get("fixed_costs"),
            i.get("taxes"),
            i.get("savings"),
        ))
    });
    check("budget/income_split", |i| {
        Ok(budget::income_split(&i.get::<Totals>("totals")))
    });
    check("budget/changed_fields", |i| {
        let changed = budget::changed_fields(&i.get("before"), &i.get("after"));
        // The recording sorts them by name.
        let mut names: Vec<String> = changed
            .into_iter()
            .map(|name| serde_json::from_value(json!(name)).unwrap())
            .collect();
        names.sort();
        Ok(names)
    });
    check("budget/average", |i| {
        Ok(budget::average(
            i.get::<Option<Decimal>>("total"),
            i.get("month_count"),
        ))
    });
    check("budget/group_color", |i| {
        Ok(budget::group_color(
            i.get("section"),
            i.get("is_off_account"),
        ))
    });
}

#[test]
fn year_grid() {
    check("budget/year_grid", |i| {
        Ok(budget::year_grid(
            &i.get::<Vec<Entry>>("entries"),
            &i.get::<Vec<GridGroup>>("groups"),
            &i.get::<Vec<GridCategory>>("categories"),
            i.get("month_count"),
        ))
    });
    /// The label of a section comes from the language files, not from the calculation.
    #[derive(Deserialize)]
    struct Labelled {
        code: Section,
    }
    check("budget/grid_by_section", |i| {
        let sections: Vec<Section> = i
            .get::<Vec<Labelled>>("sections")
            .iter()
            .map(|section| section.code)
            .collect();
        let blocks = budget::grid_by_section(
            &i.get::<Vec<Entry>>("entries"),
            &sections,
            &i.get::<Vec<GridGroup>>("groups"),
            &i.get::<Vec<GridCategory>>("categories"),
            i.get("month_count"),
        );
        Ok(blocks
            .iter()
            .map(|block| {
                json!({
                    "section": { "code": block.section, "label": block.section },
                    "groups": block.groups,
                })
            })
            .collect::<Vec<_>>())
    });
}

#[test]
fn payments() {
    check("budget/is_due", |i| {
        let step = i.try_get("step_months")?;
        Ok(subscriptions::is_due(
            step,
            i.get("start"),
            i.get("end"),
            i.get("month"),
        ))
    });
    check("budget/payment_date", |i| {
        Ok(subscriptions::payment_date(
            i.get("month"),
            i.get("day_of_month"),
        ))
    });
    check("budget/first_payment", |i| {
        Ok(i.get::<Schedule>("schedule").first_payment())
    });
    check("budget/next_payment", |i| {
        Ok(i.get::<Schedule>("schedule").next_payment(i.get("today")))
    });
    check("budget/last_payment", |i| {
        Ok(i.get::<Schedule>("schedule").last_payment(i.get("today")))
    });
    check("budget/payments_between", |i| {
        Ok(i.get::<Schedule>("schedule")
            .payments_between(i.get("start"), i.get("end")))
    });
    check("budget/subscription_state", |i| {
        Ok(i.get::<Schedule>("schedule").state(i.get("today")))
    });
}

#[test]
fn subscription_costs_and_reminders() {
    check("budget/yearly_cost", |i| {
        Ok(subscriptions::yearly_cost(
            i.get("amount"),
            i.get("step_months"),
        ))
    });
    check("budget/monthly_cost", |i| {
        Ok(subscriptions::monthly_cost(
            i.get("amount"),
            i.get("step_months"),
        ))
    });
    check("budget/subscription_totals", |i| {
        let schedules: Vec<Schedule> = i.get("schedules");
        Ok(subscriptions::subscription_totals(
            &schedules,
            i.get("today"),
        ))
    });
    check("budget/is_deadline_near", |i| {
        Ok(subscriptions::is_deadline_near(
            i.get("deadline"),
            i.get("today"),
        ))
    });
    check("budget/reminder_due_date", |i| {
        let schedule: Schedule = i.get("schedule");
        Ok(subscriptions::reminder_due_date(
            &schedule,
            i.get("deadline"),
            i.get("today"),
        ))
    });
    check("budget/should_send_reminder", |i| {
        Ok(subscriptions::should_send_reminder(
            i.get("due"),
            i.get("days"),
            i.get::<Option<Date>>("last_reminder"),
            i.get("today"),
        ))
    });
}

/// Whatever the figures, the four shares add up to the income.
#[test]
fn the_income_split_adds_up() {
    let text = std::fs::read_to_string("tests/golden/budget/month_totals_random.json").unwrap();
    let golden: serde_json::Value = serde_json::from_str(&text).unwrap();
    for case in golden["cases"].as_array().unwrap() {
        let entries: Vec<Entry> = serde_json::from_value(case["input"]["entries"].clone()).unwrap();
        let totals = budget::month_totals(&entries, true);
        let split = budget::income_split(&totals);
        let sum: Decimal = split.shares.iter().map(|share| share.amount).sum();
        assert_eq!(sum, totals.income);
        assert_eq!(totals.balance, totals.credits - totals.debits);
    }
}

/// The comparison itself: one cent too many must be seen.
#[test]
#[should_panic(expected = "differences")]
fn a_wrong_cent_is_seen() {
    check("budget/monthly_cost", |i| {
        let cost = subscriptions::monthly_cost(i.get("amount"), i.get("step_months"));
        Ok(cost + Decimal::new(1, 2))
    });
}
