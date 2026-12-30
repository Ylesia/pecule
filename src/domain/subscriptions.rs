//! Recurring entries and subscriptions: dates, state, costs, reminders.

use std::num::NonZeroU32;

use jiff::civil::Date;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::{
    dates::{add_days, add_months, elapsed_months},
    money::to_cents,
};

/// "To pay within 30 days", and "to decide before", limit included.
const NEAR_DAYS: i32 = 30;

/// How often a recurring entry comes back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum Frequency {
    Monthly,
    Quarterly,
    HalfYearly,
    Yearly,
}

impl Frequency {
    pub const ALL: [Self; 4] = [
        Self::Monthly,
        Self::Quarterly,
        Self::HalfYearly,
        Self::Yearly,
    ];

    pub const fn code(self) -> &'static str {
        match self {
            Self::Monthly => "monthly",
            Self::Quarterly => "quarterly",
            Self::HalfYearly => "half_yearly",
            Self::Yearly => "yearly",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|frequency| frequency.code() == code)
    }

    pub const fn step_months(self) -> NonZeroU32 {
        let step = match self {
            Self::Monthly => 1,
            Self::Quarterly => 3,
            Self::HalfYearly => 6,
            Self::Yearly => 12,
        };
        match NonZeroU32::new(step) {
            Some(step) => step,
            None => NonZeroU32::MIN,
        }
    }

    /// Days of warning proposed for a new subscription: useful for a large payment, easily
    /// forgotten.
    pub const fn suggested_reminder_days(self) -> i16 {
        match self {
            Self::Monthly | Self::Quarterly => 0,
            Self::HalfYearly | Self::Yearly => 15,
        }
    }
}

/// What the calculations need of a subscription.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Schedule {
    pub amount: Decimal,
    pub step_months: NonZeroU32,
    pub start_month: Date,
    /// 1 to 31: the last day when the month is shorter.
    pub day_of_month: i8,
    /// Included.
    pub end_month: Option<Date>,
    pub is_active: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Upcoming,
    Active,
    /// An end is set and at least one payment remains.
    Ending,
    Cancelled,
    Paused,
}

fn step(step_months: NonZeroU32) -> i32 {
    i32::try_from(step_months.get()).unwrap_or(i32::MAX)
}

/// Whether something due every `step_months` months falls in `month`. The end is included.
pub fn is_due(step_months: NonZeroU32, start: Date, end: Option<Date>, month: Date) -> bool {
    let elapsed = elapsed_months(start, month);
    elapsed >= 0
        && end.is_none_or(|end| elapsed_months(end, month) <= 0)
        && elapsed % step(step_months) == 0
}

/// Day of the payment in this month. The 31st gives 28 February.
pub fn payment_date(month: Date, day_of_month: i8) -> Date {
    let day = day_of_month.clamp(1, month.days_in_month());
    Date::new(month.year(), month.month(), day).unwrap_or(month)
}

impl Schedule {
    fn payment_in(&self, month: Date) -> Date {
        payment_date(month, self.day_of_month)
    }

    /// Month of the latest due date whose month has started, `elapsed` months after the start.
    fn latest_month(&self, elapsed: i32) -> Date {
        let step = step(self.step_months);
        add_months(self.start_month, elapsed / step * step)
    }

    pub fn first_payment(&self) -> Date {
        self.payment_in(self.start_month)
    }

    /// First payment from today on, today included. None after the end.
    pub fn next_payment(&self, today: Date) -> Option<Date> {
        let mut month = self.latest_month(elapsed_months(self.start_month, today).max(0));
        if self.payment_in(month) < today {
            month = add_months(month, step(self.step_months));
        }
        is_due(self.step_months, self.start_month, self.end_month, month)
            .then(|| self.payment_in(month))
    }

    /// Latest payment up to today, today included. None when nothing was paid yet.
    pub fn last_payment(&self, today: Date) -> Option<Date> {
        let this_month = today.first_of_month();
        let last_month = self.end_month.map_or(this_month, |end| end.min(this_month));
        let elapsed = elapsed_months(self.start_month, last_month);
        if elapsed < 0 {
            return None;
        }
        let mut month = self.latest_month(elapsed);
        if self.payment_in(month) > today {
            month = add_months(month, -step(self.step_months));
        }
        (month >= self.start_month).then(|| self.payment_in(month))
    }

    /// Every payment between two dates, both included.
    pub fn payments_between(&self, start: Date, end: Date) -> Vec<Date> {
        let mut dates = Vec::new();
        let mut next = self.next_payment(start);
        while let Some(date) = next.filter(|date| *date <= end) {
            dates.push(date);
            next = date
                .tomorrow()
                .ok()
                .and_then(|after| self.next_payment(after));
        }
        dates
    }

    pub fn state(&self, today: Date) -> State {
        if !self.is_active {
            State::Paused
        } else if self.next_payment(today).is_none() {
            State::Cancelled
        } else if self.first_payment() > today {
            State::Upcoming
        } else if self.end_month.is_some() {
            State::Ending
        } else {
            State::Active
        }
    }
}

/// Exact, without rounding: 1, 3, 6 and 12 divide 12.
pub fn yearly_cost(amount: Decimal, step_months: NonZeroU32) -> Decimal {
    amount * Decimal::from(12) / Decimal::from(step_months.get())
}

/// For the display of one row. Rounded: never add these up.
pub fn monthly_cost(amount: Decimal, step_months: NonZeroU32) -> Decimal {
    to_cents(amount / Decimal::from(step_months.get()))
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct SubscriptionTotals {
    pub per_month: Decimal,
    pub per_year: Decimal,
    pub within_30_days: Decimal,
    pub active_count: u32,
}

/// The exact yearly costs are added, then rounded once. "Within 30 days" also counts the
/// upcoming subscriptions: that money will leave the account.
pub fn subscription_totals(schedules: &[Schedule], today: Date) -> SubscriptionTotals {
    let limit = add_days(today, NEAR_DAYS);
    let mut per_year = Decimal::ZERO;
    let mut within_30_days = Decimal::ZERO;
    let mut active_count = 0;
    for schedule in schedules {
        let state = schedule.state(today);
        if matches!(state, State::Active | State::Ending | State::Upcoming) {
            let count = schedule.payments_between(today, limit).len();
            within_30_days += schedule.amount * Decimal::from(count);
        }
        if matches!(state, State::Active | State::Ending) {
            per_year += yearly_cost(schedule.amount, schedule.step_months);
            active_count += 1;
        }
    }
    SubscriptionTotals {
        per_month: to_cents(per_year / Decimal::from(12)),
        per_year: to_cents(per_year),
        within_30_days: to_cents(within_30_days),
        active_count,
    }
}

/// Whether the decision must be made within 30 days.
pub fn is_deadline_near(deadline: Option<Date>, today: Date) -> bool {
    deadline.is_some_and(|deadline| deadline >= today && deadline <= add_days(today, NEAR_DAYS))
}

/// Date to remind: the deadline unless it is past, else the next payment. None for a
/// subscription cancelled or paused.
pub fn reminder_due_date(schedule: &Schedule, deadline: Option<Date>, today: Date) -> Option<Date> {
    if matches!(schedule.state(today), State::Cancelled | State::Paused) {
        return None;
    }
    deadline
        .filter(|deadline| *deadline >= today)
        .or_else(|| schedule.next_payment(today))
}

/// Whether the mail about `due` must leave: from `days` days before until that day, so a missed
/// day is caught up. Never twice for the same date, never when `days` is 0.
pub fn should_send_reminder(
    due: Option<Date>,
    days: i32,
    last_reminder: Option<Date>,
    today: Date,
) -> bool {
    due.is_some_and(|due| {
        days > 0 && last_reminder != Some(due) && add_days(due, -days) <= today && today <= due
    })
}

/// Latest amount paid, when it differs from the expected one. A refund does not count.
pub fn new_amount_paid(expected: Decimal, last_paid: Option<Decimal>) -> Option<Decimal> {
    last_paid.filter(|paid| *paid > Decimal::ZERO && *paid != expected)
}
