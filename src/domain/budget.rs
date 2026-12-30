//! Totals of a month, and the grid of a year.

use std::collections::{BTreeMap, BTreeSet};

use jiff::civil::Date;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::{
    coded::coded,
    money::{round, to_cents},
};

const HUNDRED: Decimal = Decimal::ONE_HUNDRED;

coded!(Kind {
    Income = "income",
    Expense = "expense",
    Tax = "tax",
    Savings = "savings",
    Financing = "financing",
});

coded!(Status {
    Actual = "actual",
    Expected = "expected",
    /// "Not this month": never counted.
    Skipped = "skipped",
});

/// A budget entry, reduced to what the calculations need.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// As typed: negative when it cancels another entry.
    pub amount: Decimal,
    /// Money coming in. Given by the category.
    pub is_credit: bool,
    pub kind: Kind,
    pub is_fixed_cost: bool,
    /// The money did not go through the current account.
    pub is_off_account: bool,
    pub status: Status,
    pub category_id: Option<i64>,
    pub month: Option<Date>,
}

/// Effect of an entry on the budget: positive when money comes in. A withdrawal typed as a
/// negative amount of savings counts as money coming in.
pub fn effect(amount: Decimal, is_credit: bool) -> Decimal {
    if is_credit { amount } else { -amount }
}

/// Figures of a month or of a year.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Totals {
    pub credits: Decimal,
    pub debits: Decimal,
    pub balance: Decimal,
    pub income: Decimal,
    pub savings: Decimal,
    pub fixed_costs: Decimal,
    pub taxes: Decimal,
    /// In percent. None without income.
    pub savings_rate: Option<Decimal>,
    pub left_to_live_on: Decimal,
}

/// Entries that count: the actual ones, and the expected ones when asked.
pub fn counted_entries(entries: &[Entry], with_expected: bool) -> impl Iterator<Item = &Entry> {
    entries.iter().filter(move |entry| match entry.status {
        Status::Actual => true,
        Status::Expected => with_expected,
        Status::Skipped => false,
    })
}

/// Savings divided by income, in percent with one decimal. None when there is no income.
pub fn savings_rate(savings: Decimal, income: Decimal) -> Option<Decimal> {
    (income > Decimal::ZERO).then(|| round(savings * HUNDRED / income, 1))
}

/// Hue of the savings rate, in degrees: 0 % is red (0), 35 % and more is green (120).
pub fn savings_rate_tone(rate: Option<Decimal>) -> Option<Decimal> {
    let green_from = Decimal::from(35);
    let green = Decimal::from(120);
    let share = (rate?.max(Decimal::ZERO) / green_from).min(Decimal::ONE);
    Some(round(share * green, 0))
}

pub fn left_to_live_on(
    income: Decimal,
    fixed_costs: Decimal,
    taxes: Decimal,
    savings: Decimal,
) -> Decimal {
    income - fixed_costs - taxes - savings
}

/// Totals of a set of entries.
///
/// - Credits and debits leave out what did not go through the account.
/// - Income counts it, and such an income is saved at once (employer top-up of a savings plan).
/// - A loan received is financing, not income.
/// - Fixed costs are the debits marked so.
pub fn month_totals(entries: &[Entry], with_expected: bool) -> Totals {
    let mut totals = Totals::default();
    for entry in counted_entries(entries, with_expected) {
        let amount = entry.amount;
        if !entry.is_off_account {
            if entry.is_credit {
                totals.credits += amount;
            } else {
                totals.debits += amount;
            }
        }
        match entry.kind {
            Kind::Income => {
                totals.income += amount;
                if entry.is_off_account {
                    totals.savings += amount;
                }
            }
            Kind::Savings => totals.savings += amount,
            Kind::Tax => totals.taxes += amount,
            Kind::Expense | Kind::Financing => {}
        }
        if entry.is_fixed_cost && !entry.is_credit {
            totals.fixed_costs += amount;
        }
    }
    totals.balance = totals.credits - totals.debits;
    totals.savings_rate = savings_rate(totals.savings, totals.income);
    totals.left_to_live_on = left_to_live_on(
        totals.income,
        totals.fixed_costs,
        totals.taxes,
        totals.savings,
    );
    totals
}

/// A figure of `Totals`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Indicator {
    Credits,
    Debits,
    Balance,
    Income,
    Savings,
    FixedCosts,
    Taxes,
    SavingsRate,
    LeftToLiveOn,
}

impl Totals {
    /// None for a savings rate without income.
    pub fn value(&self, indicator: Indicator) -> Option<Decimal> {
        match indicator {
            Indicator::Credits => Some(self.credits),
            Indicator::Debits => Some(self.debits),
            Indicator::Balance => Some(self.balance),
            Indicator::Income => Some(self.income),
            Indicator::Savings => Some(self.savings),
            Indicator::FixedCosts => Some(self.fixed_costs),
            Indicator::Taxes => Some(self.taxes),
            Indicator::SavingsRate => self.savings_rate,
            Indicator::LeftToLiveOn => Some(self.left_to_live_on),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IncomeShare {
    pub indicator: Indicator,
    pub amount: Decimal,
    /// None when no bar is drawn.
    pub percentage: Option<Decimal>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IncomeSplit {
    pub shares: [IncomeShare; 4],
    pub has_bar: bool,
    pub is_deficit: bool,
}

/// Where the income goes. The four shares always add up to the income.
///
/// A bar makes sense only with an income and without negative share. There is a deficit when
/// nothing is left to live on, or when money is spent without any income.
pub fn income_split(totals: &Totals) -> IncomeSplit {
    let amounts = [
        (Indicator::FixedCosts, totals.fixed_costs),
        (Indicator::Taxes, totals.taxes),
        (Indicator::Savings, totals.savings),
        (Indicator::LeftToLiveOn, totals.left_to_live_on),
    ];
    let has_bar =
        totals.income > Decimal::ZERO && amounts.iter().all(|(_, amount)| *amount >= Decimal::ZERO);
    IncomeSplit {
        shares: amounts.map(|(indicator, amount)| IncomeShare {
            indicator,
            amount,
            percentage: has_bar.then(|| to_cents(amount * HUNDRED / totals.income)),
        }),
        has_bar,
        is_deficit: totals.left_to_live_on < Decimal::ZERO
            || (totals.income <= Decimal::ZERO && totals.debits > Decimal::ZERO),
    }
}

/// Figures that differ between two totals.
pub fn changed_fields(before: &Totals, after: &Totals) -> BTreeSet<Indicator> {
    [
        (Indicator::Credits, before.credits != after.credits),
        (Indicator::Debits, before.debits != after.debits),
        (Indicator::Balance, before.balance != after.balance),
        (Indicator::Income, before.income != after.income),
        (Indicator::Savings, before.savings != after.savings),
        (
            Indicator::FixedCosts,
            before.fixed_costs != after.fixed_costs,
        ),
        (Indicator::Taxes, before.taxes != after.taxes),
        (
            Indicator::SavingsRate,
            before.savings_rate != after.savings_rate,
        ),
        (
            Indicator::LeftToLiveOn,
            before.left_to_live_on != after.left_to_live_on,
        ),
    ]
    .into_iter()
    .filter_map(|(indicator, differs)| differs.then_some(indicator))
    .collect()
}

/// Months of `year` already started: 12 for a past year, 0 for a future one.
pub fn elapsed_month_count(year: i16, today: Date) -> u32 {
    match year.cmp(&today.year()) {
        std::cmp::Ordering::Less => 12,
        std::cmp::Ordering::Equal => today.month().unsigned_abs().into(),
        std::cmp::Ordering::Greater => 0,
    }
}

/// None when there is nothing to divide: no entry, or a year not started.
pub fn average(total: Option<Decimal>, month_count: u32) -> Option<Decimal> {
    (month_count > 0).then(|| total.map(|total| to_cents(total / Decimal::from(month_count))))?
}

/// Totals of the actual entries. None without any: an empty cell, not 0.00.
pub fn totals_or_none(entries: &[Entry]) -> Option<Totals> {
    counted_entries(entries, false).next()?;
    Some(month_totals(entries, false))
}

/// The twelve totals of a year. An entry without a month belongs to none.
pub fn totals_by_month(entries: &[Entry]) -> [Option<Totals>; 12] {
    std::array::from_fn(|index| {
        let of_month: Vec<Entry> = entries
            .iter()
            .filter(|entry| entry.month.is_some_and(|month| month_index(month) == index))
            .cloned()
            .collect();
        totals_or_none(&of_month)
    })
}

fn month_index(month: Date) -> usize {
    usize::from(month.month().unsigned_abs()) - 1
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridCategory {
    pub id: i64,
    pub name: String,
    pub is_credit: bool,
    pub group_id: i64,
    pub is_active: bool,
}

coded!(
    /// A main part of the budget, in the order of the year page.
    Section {
        Income = "income",
        RealEstate = "real_estate",
        Taxes = "taxes",
        Savings = "savings",
        Everyday = "everyday",
    }
);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridGroup {
    pub id: i64,
    pub name: String,
    pub color: String,
    pub section: Section,
}

type Cells = [Option<Decimal>; 12];

/// One row of the grid. An empty cell means no entry that month.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GridRow {
    pub label: String,
    pub cells: Cells,
    pub total: Option<Decimal>,
    pub average: Option<Decimal>,
}

impl GridRow {
    fn new(label: &str, cells: Cells, month_count: u32) -> Self {
        let total = cells.iter().flatten().copied().reduce(|a, b| a + b);
        Self {
            label: label.to_owned(),
            cells,
            total,
            average: average(total, month_count),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GroupBlock {
    pub group: GridGroup,
    /// The group has credits and debits: its total is then credits minus debits.
    pub is_mixed: bool,
    pub total: GridRow,
    pub categories: Vec<GridRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SectionBlock {
    pub section: Section,
    pub groups: Vec<GroupBlock>,
}

/// Categories by month, from the actual entries only. Groups and categories come in display
/// order. An archived category shows only if it has entries; an empty group does not show.
pub fn year_grid(
    entries: &[Entry],
    groups: &[GridGroup],
    categories: &[GridCategory],
    month_count: u32,
) -> Vec<GroupBlock> {
    let mut cells: BTreeMap<i64, Cells> = BTreeMap::new();
    for entry in counted_entries(entries, false) {
        let (Some(category), Some(month)) = (entry.category_id, entry.month) else {
            continue;
        };
        let cell = &mut cells.entry(category).or_default()[month_index(month)];
        *cell = Some(cell.unwrap_or_default() + entry.amount);
    }
    groups
        .iter()
        .filter_map(|group| {
            let of_group: Vec<_> = categories
                .iter()
                .filter(|category| category.group_id == group.id)
                .collect();
            let is_mixed = of_group.iter().any(|category| category.is_credit)
                && of_group.iter().any(|category| !category.is_credit);
            let mut totals = Cells::default();
            let mut rows = Vec::new();
            for category in of_group {
                let of_category = cells.get(&category.id).copied();
                if !category.is_active && of_category.is_none() {
                    continue;
                }
                let of_category = of_category.unwrap_or_default();
                for (total, value) in totals.iter_mut().zip(of_category) {
                    let Some(value) = value else { continue };
                    let effect = if is_mixed && !category.is_credit {
                        -value
                    } else {
                        value
                    };
                    *total = Some(total.unwrap_or_default() + effect);
                }
                rows.push(GridRow::new(&category.name, of_category, month_count));
            }
            (!rows.is_empty()).then(|| GroupBlock {
                group: group.clone(),
                is_mixed,
                total: GridRow::new(&group.name, totals, month_count),
                categories: rows,
            })
        })
        .collect()
}

/// The grid cut into sections, in the order of `sections`. An empty section does not show.
pub fn grid_by_section(
    entries: &[Entry],
    sections: &[Section],
    groups: &[GridGroup],
    categories: &[GridCategory],
    month_count: u32,
) -> Vec<SectionBlock> {
    let blocks = year_grid(entries, groups, categories, month_count);
    sections
        .iter()
        .map(|section| SectionBlock {
            section: *section,
            groups: blocks
                .iter()
                .filter(|block| block.group.section == *section)
                .cloned()
                .collect(),
        })
        .filter(|section| !section.groups.is_empty())
        .collect()
}

/// Colour of a group, 1 to 5 (`--cat-1` to `--cat-5`). An income that does not go through the
/// account is saved at once: it takes the colour of savings.
pub fn group_color(section: Section, is_off_account: bool) -> u8 {
    match section {
        Section::Everyday => 1,
        Section::Income if is_off_account => 3,
        Section::Income => 2,
        Section::Savings => 3,
        Section::Taxes => 4,
        Section::RealEstate => 5,
    }
}
