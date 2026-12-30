//! The wealth: the same functions as the wealth and asset pages.

use jiff::Timestamp;
use serde_json::{Map, Value, json};

use super::{
    Call, ToolError,
    json::{exact, filled, points, sentence},
    params::member_code,
    refuse,
};
use crate::{
    db::wealth::{assets, history::Scope},
    domain::wealth::{
        history::{Change, Curve, Period, is_price_stale},
        valuation::{EURO, Gain, Valuation},
    },
    wealth::{
        AssetHoldings, Content, ValuedAccount, ValuedHolding, Wealth, total_changes, wealth_curve,
    },
    web::wealth::dashboard::{Axis, allocation},
};

const ASSET_SOURCE: &str = "wealth (asset_id of the holdings)";

fn gain(gain: Option<&Gain>) -> Value {
    gain.map_or(
        Value::Null,
        |gain| json!({"amount": exact(gain.amount), "percentage": exact(gain.percentage)}),
    )
}

fn change(change: Option<&Change>) -> Value {
    change.map_or(Value::Null, |change| {
        json!({
            "amount": exact(change.amount),
            "percentage": exact(change.percentage),
            "since": change.reference_date,
            "is_complete": change.is_complete,
        })
    })
}

fn valuation(valuation: &Valuation) -> Map<String, Value> {
    let unconverted = valuation.unconverted.iter();
    let unconverted = unconverted.map(|(currency, amount)| (currency.clone(), exact(*amount)));
    Map::from_iter([
        ("total_eur".to_owned(), exact(valuation.total_eur)),
        ("is_complete".to_owned(), valuation.is_complete().into()),
        // What the total leaves out.
        (
            "unconverted".to_owned(),
            Value::Object(unconverted.collect()),
        ),
        (
            "holdings_without_price".to_owned(),
            valuation.missing_price_count.into(),
        ),
        ("gain_eur".to_owned(), gain(valuation.gain().as_ref())),
    ])
}

fn holding(call: &Call<'_>, valued: &ValuedHolding, now: Timestamp) -> Value {
    let (asset, holding) = (&valued.asset, &valued.holding);
    let is_in_euros = asset.currency == EURO;
    json!({
        "number": holding.id,
        "asset_id": asset.id,
        "asset": asset.name,
        "quantity": exact(holding.quantity),
        "average_cost": exact(holding.average_cost),
        "currency": asset.currency,
        "price": exact(asset.last_price),
        "priced_at": asset.last_price_at.map(|time| call.time(time)),
        "is_price_stale": is_price_stale(asset.is_crypto(), asset.last_price_at, now),
        "value": exact(valued.value),
        "value_eur": exact(if is_in_euros { valued.value } else { valued.value_eur }),
        "gain": gain(valued.gain.as_ref()),
        "price_change_1_month": change(valued.change.as_ref()),
        "change_eur_1_month": exact(valued.change_eur),
    })
}

fn account(call: &Call<'_>, valued: &ValuedAccount, now: Timestamp) -> Value {
    let account = &valued.account;
    let mut row = valuation(&valued.valuation);
    let mut add = |name: &str, value: Value| row.insert(name.to_owned(), value);
    add("number", account.id.into());
    add("name", account.name.clone().into());
    add("kind", account.kind.code().into());
    add("institution", filled(&account.institution).into());
    add("owner", member_code(account.owner_name.as_deref()).into());
    add("change_1_month", change(valued.change.as_ref()));
    match &valued.content {
        Content::Holdings(holdings) => {
            let holdings = holdings.iter().map(|valued| holding(call, valued, now));
            add("holdings", holdings.collect());
        }
        Content::Manual(manual) => {
            let (date, value) = manual.latest.unzip();
            let mut balances = manual.balances.iter();
            let latest = balances.find(|balance| Some(balance.date) == date);
            add("balance_number", latest.map(|balance| balance.id).into());
            add("balance", exact(value));
            add("balance_currency", account.currency.clone().into());
            add("balance_date", json!(date));
            add("is_balance_outdated", manual.is_outdated.into());
        }
    }
    Value::Object(row)
}

pub async fn overview(call: &Call<'_>) -> Result<Value, ToolError> {
    let (page, db) = (call.page, call.db);
    let today = page.now.date();
    let member = call.arguments.member(db).await?;
    let mut wealth = Wealth::load(db, today).await?;
    let rates_date = wealth.rates_date;
    let mut scope = Scope::Household;
    if let Some(id) = member.id() {
        wealth = wealth.of_member(id);
        scope = Scope::Member(id);
    }
    let start = Period::Month.start(today);
    wealth.add_changes(db, start, today).await?;
    let changes = total_changes(db, &wealth.total, scope, today).await?;
    let accounts: Vec<_> = wealth.accounts().collect();
    let newest_price = accounts
        .iter()
        .flat_map(|valued| valued.holdings())
        .filter_map(|held| held.asset.last_price_at)
        .max();
    let shares = Axis::ALL.map(|axis| {
        let shares = allocation(page, &accounts, axis, &wealth.rates).shares;
        let share = |share: &crate::domain::wealth::allocation::Share<String>| {
            json!({
                "name": sentence(&share.key),
                "amount": exact(share.amount),
                "percentage": exact(share.percentage),
            })
        };
        let shares: Vec<_> = shares.iter().map(share).collect();
        (axis.code().to_owned(), shares.into())
    });
    let now = page.now.timestamp();
    let mut answer = valuation(&wealth.total);
    let rest = json!({
        "date": today,
        "member": member.code(),
        "currency": "EUR",
        "changes": {
            "since_yesterday": change(changes.day.as_ref()),
            "since_the_end_of_last_month": change(changes.month.as_ref()),
            "since_31_december": change(changes.year.as_ref()),
        },
        "newest_price_at": newest_price.map(|time| call.time(time)),
        "exchange_rates_date": rates_date,
        "accounts": accounts.iter().map(|valued| account(call, valued, now)).collect::<Vec<_>>(),
        "allocation": Map::from_iter(shares),
    });
    if let Value::Object(rest) = rest {
        answer.extend(rest);
    }
    Ok(Value::Object(answer))
}

fn curve(curve: &Curve) -> Value {
    let (points, step) = points(&curve.points);
    json!({
        "change": change(curve.change.as_ref()),
        "one_point_per": step,
        "points": points,
    })
}

pub async fn history(call: &Call<'_>) -> Result<Value, ToolError> {
    let today = call.page.now.date();
    let period = call.arguments.period()?;
    let member = call.arguments.member(call.db).await?;
    let mut wealth = Wealth::load(call.db, today).await?;
    let mut scope = Scope::Household;
    if let Some(id) = member.id() {
        wealth = wealth.of_member(id);
        scope = Scope::Member(id);
    }
    let points = wealth_curve(call.db, &wealth.total, scope, period.start(today), today).await?;
    let mut answer = curve(&points);
    answer["period"] = period.code().into();
    answer["member"] = member.code().into();
    answer["currency"] = "EUR".into();
    Ok(answer)
}

pub async fn asset(call: &Call<'_>) -> Result<Value, ToolError> {
    let today = call.page.now.date();
    let id = call.arguments.number("id", ASSET_SOURCE)?;
    let period = call.arguments.period()?;
    let Some(asset) = assets::find(call.db, id).await? else {
        return refuse(format!(
            "There is no asset no. {id}. The numbers are in the tool {ASSET_SOURCE}."
        ));
    };
    let held = AssetHoldings::load(call.db, asset).await?;
    let price_curve = held
        .price_curve(call.db, period.start(today), today)
        .await?;
    let asset = &held.asset;
    let accounts = held.holdings.iter().map(|holding| {
        json!({
            "name": holding.account_name,
            "owner": member_code(holding.owner_name.as_deref()),
            "quantity": exact(holding.quantity),
        })
    });
    Ok(json!({
        "asset_id": asset.id,
        "name": asset.name,
        "isin": filled(&asset.isin),
        "symbol": filled(&asset.symbol),
        "kind": asset.kind,
        "asset_class": asset.asset_class,
        "region": asset.region,
        "currency": asset.currency,
        "price": exact(asset.last_price),
        "priced_at": asset.last_price_at.map(|time| call.time(time)),
        "price_source": asset.last_price_source,
        "is_price_stale": is_price_stale(
            asset.is_crypto(),
            asset.last_price_at,
            call.page.now.timestamp(),
        ),
        "quantity": exact(held.quantity),
        "average_cost": exact(held.average_cost),
        "value": exact(held.value),
        "value_eur": exact(held.value_eur),
        "gain": gain(held.gain.as_ref()),
        "accounts": accounts.collect::<Vec<_>>(),
        "period": period.code(),
        "price_curve": curve(&price_curve),
    }))
}
