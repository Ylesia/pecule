#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Wealth calculations against the recorded values of `tests/golden`.

mod golden_support;

use std::collections::BTreeMap;

use golden_support::{assert_all_checked, check, with};
use jiff::{Timestamp, ZonedDateTime, civil::Date, tz::TimeZone};
use pecule::domain::{
    money::to_cents,
    wealth::{
        allocation::{self, AllocationItem, Share},
        history::{self, Change, Period, Point},
        performance::{self, Contribution, SinceStart},
        silence::{is_silent, working_time},
        valuation::{self, Amount, Rates, Valuation},
    },
};
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::json;

#[test]
fn every_recorded_function_is_checked() {
    assert_all_checked("wealth", include_str!("wealth.rs"));
}

#[test]
fn price_sources() {
    let zone = TimeZone::get("Europe/Paris").unwrap();
    let paris = |time: Timestamp| -> ZonedDateTime { time.to_zoned_datetime(zone.clone()) };
    check("wealth/working_time", |i| {
        Ok(working_time(i.get("start"), &paris(i.get("end"))).as_secs())
    });
    check("wealth/is_silent", |i| {
        Ok(is_silent(
            i.get("category"),
            i.get("reference"),
            &paris(i.get("now")),
        ))
    });
    check("wealth/day_of_point", |i| {
        Ok(pecule::prices::coinmarketcap::day_of_point(
            i.get("time"),
            &zone,
        ))
    });
}

#[test]
fn valuation() {
    check("wealth/to_cents", |i| Ok(to_cents(i.get("amount"))));
    check("wealth/convert_to_eur", |i| {
        let currency: String = i.get("currency");
        Ok(valuation::convert_to_eur(
            i.get("amount"),
            &currency,
            &i.get("rates"),
        ))
    });
    check("wealth/holding_value", |i| {
        Ok(valuation::holding_value(i.get("quantity"), i.get("price")))
    });
    check("wealth/cost_basis", |i| {
        Ok(valuation::cost_basis(
            i.get("quantity"),
            i.get("average_cost"),
        ))
    });
    check("wealth/gain", |i| {
        Ok(valuation::gain(i.get("value"), i.get("cost")))
    });
    check("wealth/unrealised_gain", |i| {
        Ok(valuation::unrealised_gain(
            i.get("quantity"),
            i.get("average_cost"),
            i.get("price"),
        ))
    });
    check("wealth/account_value", |i| {
        Ok(valuation::account_value(
            &i.get::<Vec<Amount>>("amounts"),
            &i.get("rates"),
        ))
    });
    check("wealth/add_up", |i| {
        Ok(valuation::add_up(&i.get::<Vec<Valuation>>("valuations")))
    });
    check("wealth/valuation_is_complete", |i| {
        Ok(i.get::<Valuation>("valuation").is_complete())
    });
    check("wealth/valuation_gain", |i| {
        Ok(i.get::<Valuation>("valuation").gain())
    });
    check("wealth/holding_change", |i| {
        let currency: String = i.get("currency");
        Ok(valuation::holding_change(
            i.get("quantity"),
            i.get("price_change"),
            &currency,
            &i.get("rates"),
        ))
    });
    check("wealth/mean_average_cost", |i| {
        Ok(valuation::mean_average_cost(
            &i.get::<Vec<(Decimal, Decimal)>>("holdings"),
        ))
    });
}

#[test]
fn performance() {
    check("wealth/latest_balance", |i| {
        Ok(performance::latest_balance(
            &i.get::<Vec<(Date, Decimal)>>("balances"),
        ))
    });
    check("wealth/is_balance_outdated", |i| {
        Ok(performance::is_balance_outdated(
            i.get("balance_date"),
            i.get("today"),
        ))
    });
    check("wealth/performance", |i| {
        Ok(performance::performance(
            &i.get::<Vec<Contribution>>("contributions"),
            i.get("value_date"),
            i.get("value"),
            i.get("limit"),
        ))
    });
    check("wealth/total_contributed", |i| {
        Ok(performance::total_contributed(
            &i.get::<Vec<Decimal>>("amounts"),
        ))
    });
    check("wealth/annualised_return", |i| {
        Ok(performance::annualised_return(
            &i.get::<Vec<Contribution>>("contributions"),
            i.get("value_date"),
            i.get("value"),
        ))
    });
    check("wealth/since_start", |i| {
        Ok(performance::since_start(
            &i.get::<Vec<Contribution>>("contributions"),
            i.get("value"),
            i.get("is_complete"),
            i.get("today"),
        ))
    });
    check("wealth/invested", |i| {
        Ok(i.get::<SinceStart>("since_start").invested())
    });
    check("wealth/invested_capital", |i| {
        Ok(performance::invested_capital(
            &i.get::<Vec<Contribution>>("contributions"),
            &i.get::<Vec<Date>>("dates"),
        ))
    });
}

#[test]
fn history() {
    check("wealth/price_age", |i| {
        Ok(history::price_age(i.get("priced_at"), i.get("now")))
    });
    check("wealth/is_price_stale", |i| {
        Ok(history::is_price_stale(
            i.get("is_crypto"),
            i.get("priced_at"),
            i.get("now"),
        ))
    });
    check("wealth/reference_dates", |i| {
        Ok(history::reference_dates(i.get("today")))
    });
    check("wealth/pick_reference", |i| {
        let snapshots = i.get("snapshots");
        let found = history::pick_reference(&snapshots, i.get("target"));
        Ok(found.map(|(date, snapshot)| (date, snapshot.clone())))
    });
    check("wealth/changes", |i| {
        let snapshots = i.get("snapshots");
        Ok(history::changes(
            i.get("current"),
            i.get("is_complete"),
            &snapshots,
            i.get("today"),
        ))
    });
    check("wealth/valid_period", |i| {
        Ok(Period::from_code(
            i.get::<Option<String>>("code").as_deref(),
        ))
    });
    check("wealth/subtract_months", |i| {
        Ok(history::subtract_months(i.get("day"), i.get("months")))
    });
    check("wealth/period_start", |i| {
        Ok(i.get::<Period>("period").start(i.get("today")))
    });
    check("wealth/period_change", |i| {
        Ok(Change::new(
            &i.get("current"),
            &i.get("reference"),
            i.get("start"),
            1,
        ))
    });
    check("wealth/build_curve", |i| {
        let current: Option<Point> = i.get("current");
        let curve = history::build_curve(
            &i.get::<Vec<Point>>("points"),
            current.as_ref(),
            i.get("start"),
        );
        let more = json!({"incomplete_count": curve.incomplete_count()});
        Ok(with(&curve, more))
    });
    for period in Period::ALL {
        assert_eq!(json!(period), json!(period.code()));
    }
}

#[test]
fn allocation() {
    check("wealth/classify_manual_account", |i| {
        Ok(allocation::classify_manual_account(i.get("kind")))
    });
    check("wealth/rounded_percentages", |i| {
        Ok(allocation::rounded_percentages(
            &i.get::<Vec<Decimal>>("amounts"),
        ))
    });
    /// A recorded item carries the labels of all the axes.
    #[derive(Deserialize)]
    struct Item {
        value: Option<Decimal>,
        currency: String,
        #[serde(flatten)]
        labels: BTreeMap<String, String>,
    }
    check("wealth/allocate", |i| {
        let axis: String = i.get("axis");
        let items: Vec<_> = i
            .get::<Vec<Item>>("items")
            .into_iter()
            .map(|item| AllocationItem {
                key: item.labels.get(&axis).unwrap_or(&item.currency).clone(),
                value: item.value,
                currency: item.currency,
            })
            .collect();
        let found = allocation::allocate(&items, &i.get::<Rates>("rates"));
        let more = json!({"has_exclusions": found.has_exclusions()});
        Ok(with(&found, more))
    });
    check("wealth/group_shares", |i| {
        let shares: Vec<Share<String>> = i.get("shares");
        let grouped = allocation::group_shares(&shares);
        Ok(json!({
            "main": grouped.main,
            "others": grouped.others,
            "others_total": grouped.others_total(),
        }))
    });
    check("wealth/share_colors", |i| {
        Ok(allocation::share_colors(
            &i.get::<Vec<String>>("shown"),
            &i.get::<Vec<String>>("household"),
        ))
    });
}

/// Whatever the amounts, the percentages shown add up to exactly 100.
#[test]
fn percentages_add_up_to_100() {
    let mut seed: u32 = 7;
    for count in 1..200 {
        let amounts: Vec<Decimal> = (0..count % 23 + 1)
            .map(|_| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                Decimal::new(i64::from(seed % 9_999_999) + 1, 2)
            })
            .collect();
        let sum: Decimal = allocation::rounded_percentages(&amounts).iter().sum();
        assert_eq!(sum, Decimal::ONE_HUNDRED);
    }
}
