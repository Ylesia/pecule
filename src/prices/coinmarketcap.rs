//! Crypto prices from CoinMarketCap, in euros. Free offer; the installer brings a key.
//!
//! A crypto asset is known by its number there (1 is Bitcoin). One request gives the latest price
//! of all of them; the past takes one request each.

use std::{collections::BTreeMap, sync::Arc};

use jiff::{SignedDuration, Timestamp, ZonedDateTime, civil::Date, tz::TimeZone};
use rust_decimal::Decimal;
use serde::{Deserialize, Deserializer, de::DeserializeOwned};
use serde_json::value::RawValue;

use super::{
    Answers, DayPrice, History, Http, Pace, PriceProvider, Problem, Quote, Range, Reply, decimal,
};
use crate::{
    config::ApiKey,
    domain::{
        dates::{add_days, days_between},
        wealth::valuation::EURO,
    },
};

const LATEST: &str = "https://pro-api.coinmarketcap.com/v2/cryptocurrency/quotes/latest";
const HISTORICAL: &str = "https://pro-api.coinmarketcap.com/v3/cryptocurrency/quotes/historical";
/// As many as the database keeps.
const DECIMALS: u32 = 6;

/// Asked for when the offer refuses a longer past.
const SHORT_DAYS: i32 = 360;
/// The offer does not include the request.
const NOT_IN_OFFER: i64 = 1006;
/// Key, offer or quota: the next assets would be refused too.
const BLOCKING: std::ops::RangeInclusive<i64> = 1001..=1011;
/// Words of a refusal about the length of the past.
const ABOUT_LENGTH: [&str; 8] = [
    "limited to",
    "maximum allowed",
    "historical access",
    "historical data",
    "time_start",
    "date range",
    "too far",
    "maximum days",
];

pub struct CoinMarketCap {
    http: Arc<dyn Http>,
    key: ApiKey,
}

#[derive(Deserialize, Default)]
struct Status {
    /// A number, or the same number between quotes.
    #[serde(default, deserialize_with = "code")]
    error_code: i64,
    #[serde(default)]
    error_message: Option<String>,
}

fn code<'de, D: Deserializer<'de>>(deserializer: D) -> Result<i64, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(value
        .as_i64()
        .or_else(|| value.as_str()?.parse().ok())
        .unwrap_or_default())
}

#[derive(Deserialize)]
struct Envelope {
    #[serde(default)]
    status: Option<Status>,
    #[serde(default)]
    data: Option<Box<RawValue>>,
}

#[derive(Deserialize)]
struct Latest {
    #[serde(default)]
    quote: BTreeMap<String, Price>,
}

#[derive(Deserialize)]
struct Price {
    price: Option<Box<RawValue>>,
    last_updated: Option<Timestamp>,
    timestamp: Option<Timestamp>,
}

#[derive(Deserialize)]
struct Past {
    #[serde(default)]
    quotes: Vec<PastQuote>,
}

#[derive(Deserialize)]
struct PastQuote {
    timestamp: Option<Timestamp>,
    #[serde(default)]
    quote: BTreeMap<String, Price>,
}

/// The source gives the asset itself, or a list that holds it.
fn one<T: DeserializeOwned>(data: &RawValue) -> Option<T> {
    match serde_json::from_str::<Vec<T>>(data.get()) {
        Ok(all) => all.into_iter().next(),
        Err(_) => serde_json::from_str(data.get()).ok(),
    }
}

fn by_id(data: &RawValue) -> Option<BTreeMap<String, Box<RawValue>>> {
    serde_json::from_str(data.get()).ok()
}

/// Day whose evening price is nearest to a point of the past.
///
/// The daily points are the first price of each UTC day, at one or two in the morning in Paris:
/// they belong to the evening before.
pub fn day_of_point(time: Timestamp, zone: &TimeZone) -> Date {
    let midday_before = time
        .to_zoned_datetime(zone.clone())
        .datetime()
        .saturating_sub(SignedDuration::from_hours(12));
    midday_before.date()
}

/// A refusal of the past, and what to do about it.
struct Refusal {
    problem: Problem,
    /// Too long for the offer: a shorter one can work.
    is_about_length: bool,
    /// The other assets would be refused too.
    is_blocking: bool,
}

impl From<Problem> for Refusal {
    fn from(problem: Problem) -> Self {
        Self {
            is_blocking: problem == Problem::Unreachable,
            is_about_length: false,
            problem,
        }
    }
}

impl Refusal {
    fn new(http_status: u16, status: Status) -> Self {
        let code = status.error_code;
        let message = status.error_message.unwrap_or_default();
        let lower = message.to_ascii_lowercase();
        let no_access = code == NOT_IN_OFFER && lower.contains("support this endpoint");
        // A code of key or quota is never about the length. The one of the offer is, when the
        // message speaks of a limit and not of a forbidden address.
        let is_about_length = matches!(http_status, 200 | 400 | 403)
            && (!BLOCKING.contains(&code) || (code == NOT_IN_OFFER && !no_access))
            && ABOUT_LENGTH.iter().any(|words| lower.contains(words));
        Self {
            is_blocking: !is_about_length
                && (BLOCKING.contains(&code) || matches!(http_status, 401 | 402 | 429)),
            is_about_length,
            problem: Problem::Refused {
                status: http_status,
                message,
            },
        }
    }
}

impl CoinMarketCap {
    pub fn new(http: Arc<dyn Http>, key: ApiKey) -> Self {
        Self { http, key }
    }

    /// What is in `data`, or the refusal.
    fn ask(&self, url: &str) -> Result<Box<RawValue>, Refusal> {
        let headers = [
            ("X-CMC_PRO_API_KEY", self.key.expose()),
            ("accept", "application/json"),
        ];
        let Reply { status, body } = self.http.get(url, &headers).map_err(Problem::from)?;
        let answer = serde_json::from_slice::<Envelope>(&body);
        if status != 200 {
            let explained = answer.ok().and_then(|answer| answer.status);
            return Err(Refusal::new(status, explained.unwrap_or_default()));
        }
        let answer = answer.map_err(|_| Problem::Unreadable)?;
        if let Some(explained) = answer.status.filter(|status| status.error_code != 0) {
            return Err(Refusal::new(status, explained));
        }
        answer.data.ok_or_else(|| Problem::Unreadable.into())
    }

    fn points(
        &self,
        id: &str,
        range: Range,
        now: &ZonedDateTime,
    ) -> Result<Vec<DayPrice>, Refusal> {
        // The price of a day is the point of the next one, at 00:00 UTC.
        let end = format!("{}T00:30:00Z", add_days(range.last, 1));
        let end = end
            .parse()
            .map_or(now.timestamp(), |end: Timestamp| end.min(now.timestamp()));
        let url = format!(
            "{HISTORICAL}?id={id}&time_start={}T12:00:00Z&time_end={}&interval=daily&count={}&convert={EURO}",
            range.first,
            end.strftime("%Y-%m-%dT%H:%M:%SZ"),
            days_between(range.first, range.last) + 2,
        );
        let data = self.ask(&url)?;
        // Under the number of the asset, or directly.
        let past: Past = by_id(&data)
            .and_then(|mut all| all.remove(id))
            .map_or_else(|| one(&data), |entry| one(&entry))
            .ok_or(Problem::Unreadable)?;
        let mut days = BTreeMap::new();
        for mut quote in past.quotes {
            let Some(euros) = quote.quote.remove(EURO) else {
                continue;
            };
            let Some(priced_at) = quote.timestamp.or(euros.timestamp) else {
                continue;
            };
            let price = euros.price.and_then(|price| decimal(&price, DECIMALS));
            let Some(price) = price.filter(|price| *price > Decimal::ZERO) else {
                continue;
            };
            let date = day_of_point(priced_at, now.time_zone());
            if date >= range.first && date <= range.last {
                days.insert(
                    date,
                    DayPrice {
                        date,
                        price,
                        priced_at: Some(priced_at),
                    },
                );
            }
        }
        Ok(days.into_values().collect())
    }
}

impl PriceProvider for CoinMarketCap {
    fn check(&self, symbol: &str) -> Result<(), Problem> {
        if symbol.bytes().all(|byte| byte.is_ascii_digit()) {
            Ok(())
        } else {
            Err(Problem::NotANumber {
                symbol: symbol.to_owned(),
            })
        }
    }

    fn latest(&self, symbols: &[String], _pace: Pace) -> Result<Answers<Quote>, Problem> {
        let url = format!(
            "{LATEST}?id={}&convert={EURO}&skip_invalid=true",
            symbols.join(",")
        );
        let data = self.ask(&url).map_err(|refusal| refusal.problem)?;
        let mut all = by_id(&data).unwrap_or_default();
        Ok(symbols
            .iter()
            .map(|symbol| {
                let quote = all
                    .remove(symbol)
                    .and_then(|entry| one::<Latest>(&entry))
                    .ok_or_else(|| Problem::UnknownSymbol {
                        symbol: symbol.clone(),
                    })
                    .and_then(|mut entry| {
                        entry
                            .quote
                            .remove(EURO)
                            .and_then(|euros| {
                                Some(Quote {
                                    price: decimal(&euros.price?, DECIMALS)?,
                                    currency: EURO.to_owned(),
                                    priced_at: euros.last_updated?,
                                })
                            })
                            .ok_or_else(|| Problem::NoPrice {
                                symbol: symbol.clone(),
                            })
                    });
                (symbol.clone(), quote)
            })
            .collect())
    }

    fn history(&self, symbols: &[String], range: Range, now: &ZonedDateTime) -> Answers<History> {
        let short = Range {
            first: add_days(range.last, 1 - SHORT_DAYS),
            ..range
        };
        let mut is_shortened = false;
        let mut blocked = None;
        let mut answers = Answers::new();
        for symbol in symbols {
            if let Some(problem) = &blocked {
                answers.insert(symbol.clone(), Err(Problem::clone(problem)));
                continue;
            }
            let asked = if is_shortened { short } else { range };
            let mut points = self.points(symbol, asked, now);
            // Once only: the next assets start with the short length.
            if !is_shortened
                && range.first < short.first
                && matches!(&points, Err(refusal) if refusal.is_about_length)
            {
                is_shortened = true;
                points = self.points(symbol, short, now);
            }
            let answer = match points {
                Ok(days) if days.is_empty() => Err(Problem::NoPrice {
                    symbol: symbol.clone(),
                }),
                Ok(days) => Ok(History {
                    days,
                    currency: EURO.to_owned(),
                    shortened_to: is_shortened.then_some(SHORT_DAYS),
                }),
                Err(refusal) => {
                    if refusal.is_blocking {
                        blocked = Some(refusal.problem.clone());
                    }
                    Err(refusal.problem)
                }
            };
            answers.insert(symbol.clone(), answer);
        }
        answers
    }
}
