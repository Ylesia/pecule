//! Age of the prices, comparison with the past, curves.

use std::collections::BTreeMap;

use jiff::{SignedDuration, Timestamp, ToSpan, civil::Date};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::{
    dates::{add_days, add_months},
    money::round,
};

/// Age of a price, rounded down. The page writes it in words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "unit", content = "count", rename_all = "snake_case")]
pub enum PriceAge {
    /// Less than a minute, or a clock slightly ahead.
    JustNow,
    Minutes(i64),
    Hours(i64),
    Days(i64),
}

pub fn price_age(priced_at: Timestamp, now: Timestamp) -> PriceAge {
    match now.duration_since(priced_at).as_secs() {
        ..60 => PriceAge::JustNow,
        seconds @ 60..3600 => PriceAge::Minutes(seconds / 60),
        seconds @ 3600..86400 => PriceAge::Hours(seconds / 3600),
        seconds => PriceAge::Days(seconds / 86400),
    }
}

/// Crypto trades day and night: old after one hour. The rest, after three days, so that a
/// weekend with a bank holiday raises no alert.
pub fn is_price_stale(is_crypto: bool, priced_at: Option<Timestamp>, now: Timestamp) -> bool {
    let limit = SignedDuration::from_hours(if is_crypto { 1 } else { 72 });
    priced_at.is_some_and(|priced_at| now.duration_since(priced_at) > limit)
}

/// Dates with which the wealth of today is compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReferenceDates {
    pub previous_day: Date,
    pub previous_month_end: Date,
    pub previous_year_end: Date,
}

pub fn reference_dates(today: Date) -> ReferenceDates {
    let new_year = add_months(today, 1 - i32::from(today.month()));
    ReferenceDates {
        previous_day: add_days(today, -1),
        previous_month_end: add_days(today.first_of_month(), -1),
        previous_year_end: add_days(new_year, -1),
    }
}

/// Total of the household recorded one evening.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub value: Decimal,
    pub is_complete: bool,
}

/// The snapshot of `target`, or else the latest of the 7 days before. Never a later one.
pub fn pick_reference(
    snapshots: &BTreeMap<Date, Snapshot>,
    target: Date,
) -> Option<(Date, &Snapshot)> {
    snapshots
        .range(add_days(target, -7)..=target)
        .next_back()
        .map(|(date, snapshot)| (*date, snapshot))
}

/// Difference between a value and a past one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub amount: Decimal,
    /// Of the past value. None when that one is zero or negative.
    pub percentage: Option<Decimal>,
    pub reference_date: Date,
    /// The past value is not at the date asked for: the page tells its real date.
    pub is_fallback: bool,
    /// False when one of the two values leaves something aside.
    pub is_complete: bool,
}

impl Change {
    pub fn new(
        current: &Point,
        reference: &Point,
        target: Option<Date>,
        percentage_decimals: u32,
    ) -> Self {
        let amount = current.value - reference.value;
        Self {
            amount,
            percentage: (reference.value > Decimal::ZERO).then(|| {
                round(
                    amount * Decimal::ONE_HUNDRED / reference.value,
                    percentage_decimals,
                )
            }),
            reference_date: reference.date,
            is_fallback: target != Some(reference.date),
            is_complete: current.is_complete && reference.is_complete,
        }
    }
}

/// Changes since yesterday, the end of last month and the end of last year.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Changes {
    pub day: Option<Change>,
    pub month: Option<Change>,
    pub year: Option<Change>,
}

pub fn changes(
    current: Decimal,
    is_complete: bool,
    snapshots: &BTreeMap<Date, Snapshot>,
    today: Date,
) -> Changes {
    let current = Point {
        date: today,
        value: current,
        is_complete,
    };
    let since = |target| {
        pick_reference(snapshots, target).map(|(date, snapshot)| {
            let reference = Point {
                date,
                value: snapshot.value,
                is_complete: snapshot.is_complete,
            };
            Change::new(&current, &reference, Some(target), 2)
        })
    };
    let targets = reference_dates(today);
    Changes {
        day: since(targets.previous_day),
        month: since(targets.previous_month_end),
        year: since(targets.previous_year_end),
    }
}

/// Buttons above a curve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Period {
    #[serde(rename = "7d")]
    Week,
    #[default]
    #[serde(rename = "1m")]
    Month,
    #[serde(rename = "3m")]
    Quarter,
    #[serde(rename = "1y")]
    Year,
    #[serde(rename = "ytd")]
    SinceJanuary,
    #[serde(rename = "all")]
    All,
}

impl Period {
    pub const ALL: [Self; 6] = [
        Self::Week,
        Self::Month,
        Self::Quarter,
        Self::Year,
        Self::SinceJanuary,
        Self::All,
    ];

    /// Code used in the addresses.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Week => "7d",
            Self::Month => "1m",
            Self::Quarter => "3m",
            Self::Year => "1y",
            Self::SinceJanuary => "ytd",
            Self::All => "all",
        }
    }

    /// An address changed by hand gives the default period.
    pub fn from_code(code: Option<&str>) -> Self {
        Self::ALL
            .into_iter()
            .find(|period| Some(period.code()) == code)
            .unwrap_or_default()
    }

    /// First day; None for the whole history.
    pub fn start(self, today: Date) -> Option<Date> {
        match self {
            Self::Week => Some(add_days(today, -7)),
            Self::Month => Some(subtract_months(today, 1)),
            Self::Quarter => Some(subtract_months(today, 3)),
            Self::Year => Some(subtract_months(today, 12)),
            Self::SinceJanuary => Some(reference_dates(today).previous_year_end),
            Self::All => None,
        }
    }
}

/// Same day some months before, or the end of that month: 31 March gives 28 February.
pub fn subtract_months(day: Date, months: i32) -> Date {
    day.saturating_sub(months.months())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Point {
    pub date: Date,
    pub value: Decimal,
    /// False when something was left aside.
    pub is_complete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Curve {
    pub points: Vec<Point>,
    pub change: Option<Change>,
}

impl Curve {
    pub fn incomplete_count(&self) -> usize {
        self.points
            .iter()
            .filter(|point| !point.is_complete)
            .count()
    }
}

/// Curve of a period, ended by the value of today, which replaces a point of the same day.
///
/// It starts at the last point on or before `start`, or else at the first one. Without a value
/// of today (asset sold), it stops at the last point. Fewer than two points: no curve.
pub fn build_curve(points: &[Point], current: Option<&Point>, start: Option<Date>) -> Curve {
    let mut series: Vec<Point> = points
        .iter()
        .filter(|point| current.is_none_or(|current| point.date < current.date))
        .chain(current)
        .cloned()
        .collect();
    series.sort_by_key(|point| point.date);
    if let Some(first) =
        start.and_then(|start| series.iter().rposition(|point| point.date <= start))
    {
        series.drain(..first);
    }
    let change = match series.as_slice() {
        [first, .., last] => Change::new(last, first, start, 1),
        _ => return Curve::default(),
    };
    Curve {
        points: series,
        change: Some(change),
    }
}
