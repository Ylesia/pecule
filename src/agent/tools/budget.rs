//! The budget: the same functions as the month, year and subscriptions pages.

use serde_json::{Map, Value, json};

use super::{
    Call, ToolError,
    json::{exact, filled},
    params::member_code,
};
use crate::{
    db::budget::entries::{self, BudgetEntry},
    domain::{
        budget::{Entry, GridRow, month_totals},
        subscriptions::{State, subscription_totals, yearly_cost},
    },
    web::{
        budget::{
            subscriptions::{Card, load_cards},
            year::YearBudget,
        },
        page::month_code,
    },
};

pub async fn month(call: &Call<'_>) -> Result<Value, ToolError> {
    let today = call.page.now.date();
    let month = call.arguments.month(today)?;
    let member = call.arguments.member(call.db).await?;
    let mut entries = entries::of_month(&mut *call.db.acquire().await?, month, today).await?;
    if let Some(id) = member.id() {
        entries.retain(|entry| entry.member_id == id);
    }
    let counted: Vec<Entry> = entries.iter().map(BudgetEntry::for_totals).collect();
    let entry = |entry: &BudgetEntry| {
        json!({
            "number": entry.id,
            "status": match (entry.is_expected(), entry.id) {
                (false, _) => "actual",
                (true, Some(_)) => "expected",
                (true, None) => "expected_not_created_yet",
            },
            "group": entry.group_name,
            "category": entry.category_name,
            "member": member_code(entry.member_name.as_deref()),
            "amount": exact(entry.amount),
            "effect": exact(entry.effect()),
            "is_off_account": entry.is_off_account,
            "note": entry.note,
        })
    };
    Ok(json!({
        "month": month_code(month),
        "member": member.code(),
        "currency": "EUR",
        "actual": month_totals(&counted, false),
        "expected": month_totals(&counted, true),
        "entries": entries.iter().map(entry).collect::<Vec<_>>(),
    }))
}

fn grid_row(row: &GridRow) -> Map<String, Value> {
    let months: Vec<_> = row.cells.iter().map(|cell| exact(*cell)).collect();
    Map::from_iter([
        ("name".to_owned(), row.label.clone().into()),
        ("months".to_owned(), months.into()),
        ("total".to_owned(), exact(row.total)),
        ("average".to_owned(), exact(row.average)),
    ])
}

pub async fn year(call: &Call<'_>) -> Result<Value, ToolError> {
    let today = call.page.now.date();
    let year = call.arguments.year(today)?;
    let member = call.arguments.member(call.db).await?;
    let budget = YearBudget::load(call.db, year, member.id(), today).await?;
    let sections = budget.sections.iter().map(|section| {
        let groups = section.groups.iter().map(|group| {
            let mut row = grid_row(&group.total);
            row.insert("name".to_owned(), group.group.name.clone().into());
            // With credits and debits, the total is credits minus debits.
            row.insert("is_signed_total".to_owned(), group.is_mixed.into());
            let categories = group.categories.iter().map(grid_row);
            row.insert("categories".to_owned(), categories.collect());
            row
        });
        json!({"section": section.section, "groups": groups.collect::<Vec<_>>()})
    });
    let mut summary = Map::new();
    for row in &budget.summary {
        let name = serde_json::to_value(row.indicator).map_err(anyhow::Error::from)?;
        let months: Vec<_> = row.cells.iter().map(|cell| exact(cell.value)).collect();
        summary.insert(
            name.as_str().unwrap_or_default().to_owned(),
            json!({
                "months": months,
                "total": exact(row.total.value),
                "average": exact(row.average),
            }),
        );
    }
    Ok(json!({
        "year": year,
        "member": member.code(),
        "currency": "EUR",
        "month_count": budget.month_count,
        "sections": sections.collect::<Vec<_>>(),
        "summary": summary,
    }))
}

const fn state_code(state: State) -> &'static str {
    match state {
        State::Active => "active",
        State::Ending => "ending",
        State::Upcoming => "upcoming",
        State::Paused => "paused",
        State::Cancelled => "cancelled",
    }
}

fn subscription(card: &Card) -> Value {
    let (subscription, recurring) = (&card.subscription, &card.subscription.recurring);
    let step = recurring.frequency.step_months();
    json!({
        "number": subscription.id,
        "recurring_entry": recurring.id,
        "name": subscription.name,
        "state": state_code(card.state),
        "member": member_code(recurring.member_name.as_deref()),
        "category": recurring.category_name,
        "amount": exact(recurring.amount),
        "frequency": recurring.frequency.code(),
        "cost_per_month": exact(card.monthly_cost),
        "cost_per_year": exact(yearly_cost(recurring.amount, step)),
        "next_payment": card.next,
        "last_month": recurring.end_month.map(month_code),
        "decide_before": subscription.decision_deadline,
        // Only when it is not the expected amount, as on the page.
        "last_amount_paid_if_different": exact(card.amount_paid),
        "note": filled(&subscription.note),
    })
}

pub async fn subscriptions(call: &Call<'_>) -> Result<Value, ToolError> {
    let today = call.page.now.date();
    let member = call.arguments.member(call.db).await?;
    let cards = load_cards(call.db, member.id(), today).await?;
    let schedules: Vec<_> = cards
        .iter()
        .map(|card| card.subscription.schedule())
        .collect();
    let totals = subscription_totals(&schedules, today);
    Ok(json!({
        "date": today,
        "member": member.code(),
        "currency": "EUR",
        "per_month": exact(totals.per_month),
        "per_year": exact(totals.per_year),
        "within_30_days": exact(totals.within_30_days),
        "active_count": totals.active_count,
        "subscriptions": cards.iter().map(subscription).collect::<Vec<_>>(),
    }))
}
