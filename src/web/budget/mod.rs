//! Budget pages: entry, month, year, subscriptions.

pub(crate) mod entries;
mod month;
pub(crate) mod subscriptions;
pub mod year;

use jiff::civil::Date;

use super::{
    page::{Page, go_to, is_htmx, month_code},
    routes::RouteSet,
};
use crate::{
    db::budget::{categories::CategoryChoice, entries::BudgetEntry},
    modules::Module,
};

pub fn routes() -> RouteSet {
    RouteSet::module(Module::Budget)
        .get("/budget", entries::show)
        .post("/budget", entries::add)
        .get("/budget/entries", entries::list)
        .get("/budget/entries/{entry}/edit", entries::edit)
        .post("/budget/entries/{entry}/edit", entries::update)
        .post("/budget/entries/{entry}/confirm", entries::confirm)
        .post("/budget/entries/{entry}/adjust", entries::adjust)
        .post("/budget/entries/{entry}/skip", entries::skip)
        .get("/budget/entries/{entry}/delete", entries::ask_delete)
        .post("/budget/entries/{entry}/delete", entries::delete)
        .get("/budget/month", month::current)
        .get("/budget/month/{month}", month::show)
        .get("/budget/month/{month}/panel", month::panel)
        .get("/budget/year", year::current)
        .get("/budget/year/{year}", year::show)
        .get("/budget/subscriptions", subscriptions::list)
        .get("/budget/subscriptions/panel", subscriptions::panel)
        .get("/budget/subscriptions/new", subscriptions::new)
        .post("/budget/subscriptions/new", subscriptions::create)
        .get("/budget/subscriptions/track/{id}", subscriptions::ask_track)
        .post("/budget/subscriptions/track/{id}", subscriptions::track)
        .get("/budget/subscriptions/{id}", subscriptions::detail)
        .get("/budget/subscriptions/{id}/edit", subscriptions::edit)
        .post("/budget/subscriptions/{id}/edit", subscriptions::update)
        .get(
            "/budget/subscriptions/{id}/delete",
            subscriptions::ask_delete,
        )
        .post("/budget/subscriptions/{id}/delete", subscriptions::delete)
        .get(
            "/budget/subscriptions/{id}/cancel",
            subscriptions::ask_cancel,
        )
        .post("/budget/subscriptions/{id}/cancel", subscriptions::cancel)
        .post("/budget/subscriptions/{id}/resume", subscriptions::resume)
        .post("/budget/subscriptions/{id}/amount", subscriptions::amount)
}

/// Tab of the budget, highlighted at the top of its pages.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Entry,
    Month,
    Year,
    Subscriptions,
}

impl Tab {
    pub const ALL: [Self; 4] = [Self::Entry, Self::Month, Self::Year, Self::Subscriptions];

    pub const fn address(self) -> &'static str {
        match self {
            Self::Entry => "/budget",
            Self::Month => "/budget/month",
            Self::Year => "/budget/year",
            Self::Subscriptions => "/budget/subscriptions",
        }
    }

    pub const fn name_key(self) -> &'static str {
        match self {
            Self::Entry => "budget.tab.entry",
            Self::Month => "budget.tab.month",
            Self::Year => "budget.tab.year",
            Self::Subscriptions => "budget.tab.subscriptions",
        }
    }
}

fn month_address(month: Date) -> String {
    format!("/budget/month/{}", month_code(month))
}

/// Entry page on this month, without parameter for the current one.
fn entry_address(month: Date, today: Date) -> String {
    if month == today.first_of_month() {
        return "/budget".to_owned();
    }
    format!("/budget?month={}", month_code(month))
}

/// Categories of a list, under the name of their group.
fn by_group(choices: Vec<CategoryChoice>) -> Vec<(String, Vec<CategoryChoice>)> {
    let mut groups: Vec<(String, Vec<CategoryChoice>)> = Vec::new();
    for choice in choices {
        match groups.last_mut() {
            Some((name, of_group)) if *name == choice.group_name => of_group.push(choice),
            _ => groups.push((choice.group_name.clone(), vec![choice])),
        }
    }
    groups
}

/// What the buttons of an entry ask before they act.
fn delete_question(page: &Page, entry: &BudgetEntry) -> String {
    let key = if entry.is_expected() {
        "budget.entry.confirm_skip"
    } else {
        "budget.entry.confirm_delete"
    };
    let amount = page.signed_money(entry.effect());
    let values = [
        ("category", entry.category_name.as_str()),
        ("amount", &amount),
    ];
    page.lang.text_with(key, &values)
}
