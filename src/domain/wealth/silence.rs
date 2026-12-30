//! When a price source has been silent for too long.

use jiff::{SignedDuration, Timestamp, ZonedDateTime, civil::Weekday};

use super::kinds::UpdateCategory;
use crate::domain::dates::add_days;

const LIMIT: SignedDuration = SignedDuration::from_hours(24);

/// Time between the two, without Saturdays and Sundays in the time zone of `end`.
///
/// Real time: a day when the clocks change lasts 23 or 25 hours.
pub fn working_time(start: Timestamp, end: &ZonedDateTime) -> SignedDuration {
    let zone = end.time_zone();
    let end = end.timestamp();
    let mut total = SignedDuration::ZERO;
    let mut day = start.to_zoned_datetime(zone.clone()).date();
    while let Ok(midnight) = day.to_zoned_datetime(zone.clone()) {
        let next = add_days(day, 1);
        let from = midnight.timestamp().max(start);
        let to = next
            .to_zoned_datetime(zone.clone())
            .map_or(end, |midnight| midnight.timestamp().min(end));
        if midnight.timestamp() >= end || next == day {
            break;
        }
        if to > from && !matches!(day.weekday(), Weekday::Saturday | Weekday::Sunday) {
            total += to.duration_since(from);
        }
        day = next;
    }
    total
}

/// Nothing worked since `reference`, for more than a day. Exchanges and the central bank publish
/// nothing at the weekend; crypto never stops.
pub fn is_silent(category: UpdateCategory, reference: Timestamp, now: &ZonedDateTime) -> bool {
    let elapsed = match category {
        UpdateCategory::Crypto => now.timestamp().duration_since(reference),
        UpdateCategory::Stocks | UpdateCategory::Funds | UpdateCategory::ExchangeRates => {
            working_time(reference, now)
        }
    };
    elapsed > LIMIT
}
