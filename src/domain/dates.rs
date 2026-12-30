//! Months are written as their first day.

use jiff::{ToSpan, civil::Date};

/// Months from `start` to `month`, whatever the days. Negative when `month` comes first.
pub fn elapsed_months(start: Date, month: Date) -> i32 {
    (i32::from(month.year()) - i32::from(start.year())) * 12 + i32::from(month.month())
        - i32::from(start.month())
}

/// First day of the month that comes `count` months after the one of `month`.
/// November 2026 and 3 give February 2027.
pub fn add_months(month: Date, count: i32) -> Date {
    let rank = i32::from(month.year()) * 12 + i32::from(month.month()) - 1 + count;
    let year = i16::try_from(rank.div_euclid(12));
    let number = i8::try_from(rank.rem_euclid(12) + 1);
    match (year, number) {
        (Ok(year), Ok(number)) => Date::new(year, number, 1).ok(),
        _ => None,
    }
    // Beyond the calendar: its end, so that searches stop.
    .unwrap_or(if count < 0 { Date::MIN } else { Date::MAX })
}

pub fn previous_month(month: Date) -> Date {
    add_months(month, -1)
}

pub fn next_month(month: Date) -> Date {
    add_months(month, 1)
}

pub fn add_days(date: Date, days: i32) -> Date {
    date.saturating_add(i64::from(days).days())
}

/// Negative when `end` comes first.
pub fn days_between(start: Date, end: Date) -> i32 {
    // Two dates of the calendar are never more than a few million days apart.
    i32::try_from(start.duration_until(end).as_hours() / 24).unwrap_or(i32::MAX)
}

/// Same day `count` months later; the last day of the month when it does not have that day.
///
/// Always count from the first date: a 31st stays a 31st in the months that have one.
pub fn same_day_after_months(date: Date, count: i32) -> Date {
    let month = add_months(date, count);
    let day = date.day().min(month.days_in_month());
    Date::new(month.year(), month.month(), day).unwrap_or(month)
}
