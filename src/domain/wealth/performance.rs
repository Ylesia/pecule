//! What the money put in an account became.

use jiff::civil::Date;
use rust_decimal::{Decimal, dec};
use serde::{Deserialize, Serialize};

use super::valuation::{Gain, gain};
use crate::domain::{
    dates::days_between,
    irr,
    money::{round, to_cents},
};

/// Beyond, a balance typed by hand needs an update.
const BALANCE_REMINDER_DAYS: i32 = 30;
/// Under this, a yearly rate means nothing.
const MIN_HISTORY_DAYS: i32 = 30;

/// Money put in at a date; negative when taken back. A starting point counts as one.
pub type Contribution = (Date, Decimal);

/// The first one typed wins when two have the same date.
pub fn latest_balance(balances: &[(Date, Decimal)]) -> Option<(Date, Decimal)> {
    balances
        .iter()
        .copied()
        .reduce(|latest, next| if next.0 > latest.0 { next } else { latest })
}

pub fn is_balance_outdated(balance_date: Option<Date>, today: Date) -> bool {
    balance_date.is_none_or(|date| days_between(date, today) > BALANCE_REMINDER_DAYS)
}

pub fn total_contributed(amounts: &[Decimal]) -> Decimal {
    amounts.iter().sum()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Performance {
    pub counted: Vec<Contribution>,
    /// Put in minus taken back. None when nothing counts.
    pub total_contributed: Option<Decimal>,
    /// Contributions after the latest value, not counted.
    pub contributed_after: Decimal,
    /// There are such contributions: the value does not hold them yet.
    pub is_value_outdated: bool,
    pub gain: Option<Gain>,
}

/// Contributions and gain of an account whose value is typed by hand.
///
/// Only the contributions up to `value_date` count: a later one is not in the value yet, and
/// would look like a loss. `limit` bounds them further, for the history.
pub fn performance(
    contributions: &[Contribution],
    value_date: Option<Date>,
    value: Option<Decimal>,
    limit: Option<Date>,
) -> Performance {
    let mut all = contributions.to_vec();
    all.sort_by_key(|(date, _)| *date);
    let sum = |list: &[Contribution]| list.iter().map(|(_, amount)| *amount).sum::<Decimal>();
    let is_after = |date: Date| value_date.is_none_or(|value_date| date > value_date);
    let after: Vec<_> = all.iter().copied().filter(|c| is_after(c.0)).collect();
    let counted: Vec<_> = all
        .into_iter()
        .filter(|c| !is_after(c.0) && limit.is_none_or(|limit| c.0 <= limit))
        .collect();
    let total = (!counted.is_empty()).then(|| sum(&counted));
    Performance {
        total_contributed: total,
        contributed_after: sum(&after),
        is_value_outdated: !after.is_empty(),
        gain: total.zip(value).map(|(total, value)| gain(value, total)),
        counted,
    }
}

/// Yearly rate, in percent, at which the same contributions would give exactly `value`.
///
/// None without a positive value or a contribution, with less than 30 days of history, or when
/// no rate between -99 % and +1000 % fits.
pub fn annualised_return(
    contributions: &[Contribution],
    value_date: Option<Date>,
    value: Option<Decimal>,
) -> Option<Decimal> {
    let value_date = value_date?;
    let value = value.filter(|value| *value > Decimal::ZERO)?;
    let counted = || contributions.iter().filter(|(date, _)| *date <= value_date);
    let start = counted().map(|(date, _)| *date).min()?;
    let length = days_between(start, value_date);
    if length < MIN_HISTORY_DAYS {
        return None;
    }
    let flows: Vec<irr::Flow> = counted()
        .map(|(date, amount)| (days_between(start, *date), -amount))
        .chain([(length, value)])
        .collect();
    let rate = irr::yearly_rate(&flows, dec!(-0.99), dec!(10), dec!(0.0000000001))?;
    Some(to_cents(rate * Decimal::ONE_HUNDRED))
}

/// Money put in and taken back, both positive, compared with the value of today.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SinceStart {
    pub contributed: Decimal,
    pub withdrawn: Decimal,
    pub gain: Option<Decimal>,
    /// Of what was put in, with one decimal.
    pub percentage: Option<Decimal>,
    pub annualised_return: Option<Decimal>,
}

impl SinceStart {
    /// Negative when more was taken back than put in.
    pub fn invested(&self) -> Decimal {
        self.contributed - self.withdrawn
    }
}

/// Gain since the start, past sales and withdrawals included. No gain when the value is not
/// complete; None without any contribution up to today.
pub fn since_start(
    contributions: &[Contribution],
    value: Decimal,
    is_complete: bool,
    today: Date,
) -> Option<SinceStart> {
    let counted: Vec<_> = contributions
        .iter()
        .copied()
        .filter(|(date, _)| *date <= today)
        .collect();
    if counted.is_empty() {
        return None;
    }
    let amounts = || counted.iter().map(|(_, amount)| *amount);
    let contributed: Decimal = amounts().filter(|a| *a > Decimal::ZERO).sum();
    let withdrawn = -amounts().filter(|a| *a < Decimal::ZERO).sum::<Decimal>();
    let gain = is_complete.then(|| value + withdrawn - contributed);
    Some(SinceStart {
        contributed,
        withdrawn,
        gain,
        percentage: gain
            .filter(|_| !contributed.is_zero())
            .map(|gain| round(gain * Decimal::ONE_HUNDRED / contributed, 1)),
        annualised_return: gain.and_then(|_| annualised_return(&counted, Some(today), Some(value))),
    })
}

/// Money put in and not taken back at each of `dates`, that day included. None before the
/// first contribution: unknown is not zero.
pub fn invested_capital(contributions: &[Contribution], dates: &[Date]) -> Vec<Option<Decimal>> {
    dates
        .iter()
        .map(|day| {
            contributions
                .iter()
                .filter(|(date, _)| date <= day)
                .map(|(_, amount)| *amount)
                .reduce(|a, b| a + b)
        })
        .collect()
}
