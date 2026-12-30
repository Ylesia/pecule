//! How the answers are written. Amounts are exact texts: a JSON number would lose cents. What is
//! unknown is null, never zero.

use jiff::{Timestamp, Unit, civil::Date, tz::TimeZone};
use rust_decimal::Decimal;
use serde_json::{Value, json};

use crate::{
    domain::{money::round, wealth::history::Point},
    format::MINUS,
};

const MAX_POINTS: usize = 400;

/// "1234.50", as stored.
pub fn exact(value: impl Into<Option<Decimal>>) -> Value {
    value
        .into()
        .map_or(Value::Null, |value| value.to_string().into())
}

/// Rounded as on screen: the simulators calculate with all the decimals.
pub fn rounded(value: impl Into<Option<Decimal>>) -> Value {
    with_decimals(value.into(), 2)
}

pub fn whole(value: impl Into<Option<Decimal>>) -> Value {
    with_decimals(value.into(), 0)
}

fn with_decimals(value: Option<Decimal>, decimals: u32) -> Value {
    exact(value.map(|value| {
        let mut value = round(value, decimals);
        value.rescale(decimals);
        // Never "-0.00".
        if value.is_zero() { value.abs() } else { value }
    }))
}

/// 0.4525 gives "45.25".
pub fn percent(fraction: impl Into<Option<Decimal>>) -> Value {
    rounded(
        fraction
            .into()
            .map(|fraction| fraction * Decimal::ONE_HUNDRED),
    )
}

/// A sentence of a page, without its typographic spaces and minus signs.
pub fn sentence(text: &str) -> String {
    let plain = |c| match c {
        '\u{a0}' | '\u{202f}' => ' ',
        MINUS => '-',
        other => other,
    };
    text.chars().map(plain).collect()
}

pub fn sentences<S: AsRef<str>>(texts: impl IntoIterator<Item = S>) -> Vec<String> {
    texts
        .into_iter()
        .map(|text| sentence(text.as_ref()))
        .collect()
}

/// None for an empty text.
pub fn filled(text: &str) -> Option<&str> {
    Some(text).filter(|text| !text.is_empty())
}

/// "2026-12-29T14:05+01:00".
pub fn minute(time: Timestamp, time_zone: &TimeZone) -> String {
    let time = time.to_zoned_datetime(time_zone.clone());
    let time = time.round(Unit::Minute).unwrap_or(time);
    time.strftime("%Y-%m-%dT%H:%M%:z").to_string()
}

/// The points of a curve, and what each stands for.
pub fn points(points: &[Point]) -> (Value, &'static str) {
    let (kept, step) = reduce(points, MAX_POINTS);
    let point = |point: &&Point| {
        json!({
            "date": point.date,
            "value": exact(point.value),
            "is_complete": point.is_complete,
        })
    };
    (kept.iter().map(point).collect(), step)
}

/// At most `max` points: one a day, or else a week, a month or a year. Keeps the last point of
/// each period, and always the very first, to which the change is compared. For example 700 days
/// give 1 point and 100 or 101 weeks.
fn reduce(points: &[Point], max: usize) -> (Vec<&Point>, &'static str) {
    type Period = fn(Date) -> (i16, i16);
    const STEPS: [(&str, Period); 4] = [
        ("day", |date| (date.year(), date.day_of_year())),
        ("week", |date| {
            let week = date.iso_week_date();
            (week.year(), week.week().into())
        }),
        ("month", |date| (date.year(), date.month().into())),
        ("year", |date| (date.year(), 0)),
    ];
    let mut kept: Vec<&Point> = Vec::new();
    let mut name = "";
    for (step, period) in STEPS {
        kept.clear();
        name = step;
        for point in points {
            match kept.last_mut() {
                Some(last) if period(last.date) == period(point.date) => *last = point,
                _ => kept.push(point),
            }
        }
        if let Some(first) = points.first()
            && kept.first().is_some_and(|kept| kept.date != first.date)
        {
            kept.insert(0, first);
        }
        if kept.len() <= max {
            break;
        }
    }
    (kept, name)
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;
    use rust_decimal::dec;

    use super::*;
    use crate::domain::dates::add_days;

    fn days(count: i32) -> Vec<Point> {
        let first = date(2025, 1, 1);
        let point = |day| Point {
            date: add_days(first, day),
            value: day.into(),
            is_complete: true,
        };
        (0..count).map(point).collect()
    }

    #[test]
    fn amounts_are_exact_texts() {
        assert_eq!(exact(dec!(1234.50)), "1234.50");
        assert_eq!(exact(None), Value::Null);
        assert_eq!(rounded(dec!(-2.345)), "-2.35");
        assert_eq!(rounded(dec!(-0.001)), "0.00");
        assert_eq!(rounded(dec!(7)), "7.00");
        assert_eq!(whole(dec!(12.5)), "13");
        assert_eq!(percent(dec!(0.4525)), "45.25");
    }

    #[test]
    fn a_sentence_has_only_plain_signs() {
        assert_eq!(
            sentence("\u{2212}1\u{202f}234,50\u{a0}\u{20ac}"),
            "-1 234,50 \u{20ac}"
        );
    }

    #[test]
    fn a_time_has_its_offset() {
        let time: Timestamp = "2026-12-29T13:05:10Z".parse().unwrap();
        let zone = TimeZone::get("Europe/Paris").unwrap();
        assert_eq!(minute(time, &zone), "2026-12-29T14:05+01:00");
    }

    #[test]
    fn a_long_curve_is_shortened_from_its_ends() {
        let all = days(400);
        assert_eq!(reduce(&all, 400).0.len(), 400);
        assert_eq!(reduce(&all, 400).1, "day");

        // 1 January 2025 is a Wednesday: 700 days touch 101 ISO weeks, and end a Tuesday.
        let all = days(700);
        let (kept, step) = reduce(&all, 400);
        assert_eq!((kept.len(), step), (102, "week"));
        assert_eq!(kept[0], &all[0]);
        assert_eq!(kept[1].date, date(2025, 1, 5));
        assert_eq!(kept.last(), Some(&&all[699]));

        assert_eq!(reduce(&all, 50).1, "month");
        assert_eq!(reduce(&all, 3).1, "year");
        assert!(reduce(&[], 3).0.is_empty());
    }
}
