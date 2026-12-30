//! Month page: figures, where the income goes, entries by group. Nothing is written here.

use std::collections::HashSet;

use askama::Template;
use axum::{
    extract::{Path, Query, State},
    response::Response,
};
use jiff::civil::Date;
use rust_decimal::Decimal;

use super::{Tab, delete_question, go_to, month_address};
use crate::{
    db::budget::{
        categories::{self, GroupColors},
        entries::{self, BudgetEntry},
    },
    domain::{
        budget::{
            Entry, IncomeSplit, Indicator, Totals, changed_fields, income_split, month_totals,
        },
        dates::{next_month, previous_month},
    },
    format::read_month,
    state::AppState,
    web::{
        error::AppError,
        form::Fields,
        page::{Page, render},
    },
};

/// Rows of the detail. The totals are in bold.
const DETAIL: [(Indicator, bool); 9] = [
    (Indicator::Credits, false),
    (Indicator::Debits, false),
    (Indicator::Balance, true),
    (Indicator::Income, false),
    (Indicator::FixedCosts, false),
    (Indicator::Taxes, false),
    (Indicator::Savings, false),
    (Indicator::LeftToLiveOn, true),
    (Indicator::SavingsRate, false),
];

/// Figures under the main one.
const FIGURES: [Indicator; 4] = [
    Indicator::Credits,
    Indicator::Debits,
    Indicator::Balance,
    Indicator::SavingsRate,
];

/// Gap between two parts of the income bar, in percent of its width.
const BAR_GAP: Decimal = Decimal::from_parts(4, 0, 0, false, 1);

const fn name_key(indicator: Indicator) -> &'static str {
    match indicator {
        Indicator::Credits => "budget.month.credits",
        Indicator::Debits => "budget.month.debits",
        Indicator::Balance => "budget.month.balance",
        Indicator::Income => "budget.month.income",
        Indicator::Savings => "budget.month.savings",
        Indicator::FixedCosts => "budget.month.fixed_costs",
        Indicator::Taxes => "budget.month.taxes",
        Indicator::SavingsRate => "budget.month.savings_rate",
        Indicator::LeftToLiveOn => "budget.month.left_to_live_on",
    }
}

const fn color(indicator: Indicator) -> u8 {
    match indicator {
        Indicator::FixedCosts => 2,
        Indicator::Savings => 3,
        Indicator::Taxes => 4,
        _ => 1,
    }
}

struct Figure {
    name_key: &'static str,
    text: String,
    is_negative: bool,
    /// Different from the figure with every entry shown.
    is_changed: bool,
}

struct DetailRow {
    name_key: &'static str,
    is_total: bool,
    is_rate: bool,
    /// Actual, then planned when there are expected entries.
    cells: Vec<DetailCell>,
}

struct DetailCell {
    value: Option<Decimal>,
    figure: Figure,
}

struct Share {
    color: u8,
    figure: Figure,
    /// Place in the bar, in percent. None when this part does not show.
    bar: Option<(Decimal, Decimal)>,
}

struct Group {
    id: i64,
    name: String,
    entries: Vec<ShownEntry>,
}

struct ShownEntry {
    entry: BudgetEntry,
    is_hidden: bool,
}

struct Panel {
    month: Date,
    is_current_month: bool,
    left_to_live_on: Figure,
    income: String,
    figures: Vec<Figure>,
    detail: Vec<DetailRow>,
    has_expected: bool,
    expected_count: usize,
    hidden_count: usize,
    split: IncomeSplit,
    shares: Vec<Share>,
    groups: Vec<Group>,
    colors: GroupColors,
}

#[derive(Template)]
#[template(path = "budget/month.html")]
struct MonthPage {
    page: Page,
    panel: Panel,
    previous: Date,
    next: Date,
}

#[derive(Template)]
#[template(path = "budget/_month_panel.html")]
struct PanelPart {
    page: Page,
    panel: Panel,
}

impl Panel {
    /// Where the page asks for this part again.
    fn address(&self) -> String {
        format!("{}/panel", month_address(self.month))
    }
}

/// Totals of the entries that show, and what the hidden ones change.
struct Column {
    totals: Totals,
    full: Totals,
}

impl Column {
    fn new(all: &[Entry], shown: &[Entry], with_expected: bool) -> Self {
        Self {
            totals: month_totals(shown, with_expected),
            full: month_totals(all, with_expected),
        }
    }

    fn figure(&self, page: &Page, indicator: Indicator) -> Figure {
        let value = self.totals.value(indicator);
        Figure {
            name_key: name_key(indicator),
            text: match value {
                Some(value) if indicator != Indicator::SavingsRate => page.lang.money(value),
                rate => page.lang.percentage(rate),
            },
            is_negative: value.is_some_and(|value| value < Decimal::ZERO),
            is_changed: changed_fields(&self.full, &self.totals).contains(&indicator),
        }
    }
}

/// `hidden` comes from the page: a number that is not one of this month is ignored. A hidden
/// entry stays in the list but does not count.
async fn load_panel(
    state: &AppState,
    page: &Page,
    month: Date,
    hidden: &HiddenEntries,
) -> Result<Panel, AppError> {
    let today = state.today();
    let mut db = state.db.acquire().await?;
    let entries = entries::of_month(&mut db, month, today).await?;
    drop(db);
    let shown: Vec<_> = entries
        .into_iter()
        .map(|entry| ShownEntry {
            is_hidden: hidden.contains(&entry),
            entry,
        })
        .collect();
    let all: Vec<_> = shown.iter().map(|shown| shown.entry.for_totals()).collect();
    let counted: Vec<_> = shown
        .iter()
        .filter(|shown| !shown.is_hidden)
        .map(|shown| shown.entry.for_totals())
        .collect();
    let is_expected = |shown: &&ShownEntry| shown.entry.is_expected();
    let has_expected = shown.iter().any(|shown| shown.entry.is_expected());

    let actual = Column::new(&all, &counted, false);
    let planned = has_expected.then(|| Column::new(&all, &counted, true));
    let columns: Vec<_> = std::iter::once(&actual).chain(&planned).collect();
    let split = income_split(&actual.totals);
    Ok(Panel {
        month,
        is_current_month: month == today.first_of_month(),
        left_to_live_on: actual.figure(page, Indicator::LeftToLiveOn),
        income: page.lang.money(actual.totals.income),
        figures: FIGURES.map(|i| actual.figure(page, i)).into(),
        detail: DETAIL
            .into_iter()
            .map(|(indicator, is_total)| DetailRow {
                name_key: name_key(indicator),
                is_total,
                is_rate: indicator == Indicator::SavingsRate,
                cells: columns
                    .iter()
                    .map(|column| DetailCell {
                        value: column.totals.value(indicator),
                        figure: column.figure(page, indicator),
                    })
                    .collect(),
            })
            .collect(),
        has_expected,
        expected_count: shown
            .iter()
            .filter(is_expected)
            .filter(|s| !s.is_hidden)
            .count(),
        hidden_count: all.len() - counted.len(),
        shares: shares(page, &actual, &split),
        split,
        groups: group_entries(shown),
        colors: categories::group_colors(&state.db).await?,
    })
}

fn shares(page: &Page, column: &Column, split: &IncomeSplit) -> Vec<Share> {
    let mut start = Decimal::ZERO;
    split
        .shares
        .iter()
        .map(|share| {
            let bar = share
                .percentage
                .filter(|percentage| !percentage.is_zero())
                .map(|percentage| {
                    let place = (start, (percentage - BAR_GAP).max(BAR_GAP));
                    start += percentage;
                    place
                });
            Share {
                color: color(share.indicator),
                figure: column.figure(page, share.indicator),
                bar,
            }
        })
        .collect()
}

/// The entries already come in the order of the groups.
fn group_entries(entries: Vec<ShownEntry>) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for shown in entries {
        match groups.last_mut() {
            Some(group) if group.id == shown.entry.group_id => group.entries.push(shown),
            _ => groups.push(Group {
                id: shown.entry.group_id,
                name: shown.entry.group_name.clone(),
                entries: vec![shown],
            }),
        }
    }
    groups
}

/// Entries that the page asks not to count. Hiding is temporary: nothing is saved, and opening
/// the page again shows everything.
struct HiddenEntries(HashSet<String>);

impl HiddenEntries {
    fn read(fields: &Fields) -> Self {
        Self(fields.all("hidden").map(str::to_owned).collect())
    }

    fn contains(&self, entry: &BudgetEntry) -> bool {
        // Hidden before it was stored, an entry has its first address.
        self.0
            .iter()
            .filter_map(|text| text.parse().ok())
            .any(|reference| entry.is(&reference))
    }
}

fn read_address(text: &str) -> Result<Date, AppError> {
    read_month(text).ok_or(AppError::NotFound)
}

pub async fn current(State(state): State<AppState>) -> Response {
    go_to(&month_address(state.today().first_of_month()))
}

pub async fn show(
    State(state): State<AppState>,
    page: Page,
    Path(month): Path<String>,
) -> Result<Response, AppError> {
    let month = read_address(&month)?;
    let nothing_hidden = HiddenEntries(HashSet::new());
    render(&MonthPage {
        panel: load_panel(&state, &page, month, &nothing_hidden).await?,
        previous: previous_month(month),
        next: next_month(month),
        page,
    })
}

/// Figures and entries calculated without the hidden entries, asked by HTMX.
pub async fn panel(
    State(state): State<AppState>,
    page: Page,
    Path(month): Path<String>,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    render_panel(&state, page, read_address(&month)?, &query).await
}

pub(super) async fn render_panel(
    state: &AppState,
    page: Page,
    month: Date,
    fields: &Fields,
) -> Result<Response, AppError> {
    let panel = load_panel(state, &page, month, &HiddenEntries::read(fields)).await?;
    render(&PanelPart { page, panel })
}
