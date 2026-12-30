//! Year page: categories by month, like a spreadsheet, and the main figures of each month.

use askama::Template;
use axum::{
    extract::{Path, State},
    response::Response,
};
use jiff::civil::Date;
use rust_decimal::Decimal;
use sqlx::PgPool;

use super::{Tab, go_to};
use crate::{
    db::budget::{
        categories::{self, GroupColors},
        entries,
    },
    domain::budget::{
        Indicator, Section, SectionBlock, Totals, average, elapsed_month_count, grid_by_section,
        group_color, totals_by_month, totals_or_none,
    },
    format::read_number,
    state::AppState,
    web::{
        error::AppError,
        page::{Page, render},
    },
};

/// Rows of the summary: figure, name, in bold.
const SUMMARY: [(Indicator, &str, bool); 7] = [
    (Indicator::Credits, "budget.year.credits", false),
    (Indicator::Debits, "budget.year.debits", false),
    (Indicator::Balance, "budget.year.balance", true),
    (Indicator::Income, "budget.month.income", false),
    (Indicator::Savings, "budget.month.savings", false),
    (
        Indicator::LeftToLiveOn,
        "budget.month.left_to_live_on",
        true,
    ),
    (Indicator::SavingsRate, "budget.month.savings_rate", false),
];

pub struct SummaryRow {
    pub indicator: Indicator,
    name_key: &'static str,
    is_bold: bool,
    is_rate: bool,
    pub cells: Vec<SummaryCell>,
    pub total: SummaryCell,
    pub average: Option<Decimal>,
}

/// Empty when the month has no actual entry, which is not the same as a rate without income.
pub struct SummaryCell {
    is_empty: bool,
    pub value: Option<Decimal>,
}

impl SummaryCell {
    fn new(totals: Option<&Totals>, indicator: Indicator) -> Self {
        Self {
            is_empty: totals.is_none(),
            value: totals.and_then(|totals| totals.value(indicator)),
        }
    }
}

/// Actual entries of a year: the page and the agents show the same figures.
pub struct YearBudget {
    /// Months that started.
    pub month_count: u32,
    pub summary: Vec<SummaryRow>,
    pub sections: Vec<SectionBlock>,
}

impl YearBudget {
    /// Of the household, or of one member.
    pub async fn load(
        db: &PgPool,
        year: i16,
        member_id: Option<i64>,
        today: Date,
    ) -> sqlx::Result<Self> {
        let month_count = elapsed_month_count(year, today);
        let entries = entries::actual_of_year(db, year, member_id).await?;
        let (groups, categories) = categories::grid(db).await?;
        let by_month = totals_by_month(&entries);
        let of_year = totals_or_none(&entries);
        let summary = SUMMARY.map(|(indicator, name_key, is_bold)| {
            let total = SummaryCell::new(of_year.as_ref(), indicator);
            let is_rate = indicator == Indicator::SavingsRate;
            SummaryRow {
                indicator,
                name_key,
                is_bold,
                is_rate,
                cells: by_month
                    .iter()
                    .map(|totals| SummaryCell::new(totals.as_ref(), indicator))
                    .collect(),
                // The average of twelve rates would not be the rate of the year.
                average: total
                    .value
                    .filter(|_| !is_rate)
                    .and_then(|total| average(Some(total), month_count)),
                total,
            }
        });
        Ok(Self {
            month_count,
            summary: summary.into(),
            sections: grid_by_section(&entries, Section::ALL, &groups, &categories, month_count),
        })
    }
}

#[derive(Template)]
#[template(path = "budget/year.html")]
struct YearPage {
    page: Page,
    year: i16,
    months: Vec<Date>,
    /// The current month when it is in this year.
    current_month: Option<Date>,
    month_count: usize,
    summary: Vec<SummaryRow>,
    sections: Vec<SectionBlock>,
    colors: GroupColors,
}

impl YearPage {
    fn is_current(&self, month: &Date) -> bool {
        self.current_month == Some(*month)
    }
}

const fn section_key(section: &Section) -> &'static str {
    match section {
        Section::Income => "budget.section.income",
        Section::RealEstate => "budget.section.real_estate",
        Section::Taxes => "budget.section.taxes",
        Section::Savings => "budget.section.savings",
        Section::Everyday => "budget.section.everyday",
    }
}

fn section_color(section: &Section) -> u8 {
    group_color(*section, false)
}

/// The total of a group with credits and debits is a balance.
const fn sign(is_mixed: &bool) -> &'static str {
    if *is_mixed { "\u{b1}" } else { "" }
}

pub async fn current(State(state): State<AppState>) -> Response {
    go_to(&format!("/budget/year/{}", state.today().year()))
}

pub async fn show(
    State(state): State<AppState>,
    page: Page,
    Path(year): Path<String>,
) -> Result<Response, AppError> {
    let year = read_number(&year)
        .filter(|year| (1..=9999).contains(year))
        .and_then(|year| i16::try_from(year).ok())
        .ok_or(AppError::NotFound)?;
    let today = state.today();
    let budget = YearBudget::load(&state.db, year, None, today).await?;
    render(&YearPage {
        year,
        months: (1..=12)
            .filter_map(|month| Date::new(year, month, 1).ok())
            .collect(),
        current_month: (year == today.year()).then(|| today.first_of_month()),
        month_count: usize::try_from(budget.month_count).unwrap_or(0),
        summary: budget.summary,
        sections: budget.sections,
        colors: categories::group_colors(&state.db).await?,
        page,
    })
}
