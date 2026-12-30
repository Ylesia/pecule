//! Stock, ETF and fund prices from Yahoo Finance.
//!
//! This address is not an official service: it can change or stop. The last price then stays, with
//! its age. That is why the source is off unless the installer switches it on.

use std::{sync::Arc, thread};

use jiff::{Timestamp, ZonedDateTime, civil::Date, tz::TimeZone};
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::value::RawValue;

use super::{
    Answers, DayPrice, History, Http, Pace, PriceProvider, Problem, Quote, Range, Reply, decimal,
    http::escape,
};

const URL: &str = "https://query1.finance.yahoo.com/v8/finance/chart/";
/// Yahoo sends binary numbers: 693.26 arrives as 693.260010. Four decimals are enough.
const DECIMALS: u32 = 4;
/// Requests at the same time: one per symbol.
const AT_ONCE: usize = 4;

pub struct Yahoo {
    http: Arc<dyn Http>,
}

#[derive(Deserialize)]
struct Answer {
    chart: Chart,
}

#[derive(Deserialize)]
struct Chart {
    result: Option<Vec<Series>>,
    error: Option<Refusal>,
}

#[derive(Deserialize)]
struct Refusal {
    #[serde(default)]
    description: String,
}

#[derive(Deserialize)]
struct Series {
    meta: Meta,
    /// Absent without any price.
    #[serde(default)]
    timestamp: Vec<i64>,
    indicators: Indicators,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Meta {
    currency: Option<String>,
    exchange_timezone_name: Option<String>,
}

#[derive(Deserialize)]
struct Indicators {
    #[serde(default)]
    quote: Vec<Closes>,
}

#[derive(Deserialize)]
struct Closes {
    /// Of each period, not adjusted for the dividends. Empty when nothing was traded.
    #[serde(default)]
    close: Vec<Option<Box<RawValue>>>,
}

impl Series {
    /// The prices that exist, oldest first.
    fn prices(&self) -> impl DoubleEndedIterator<Item = (Timestamp, Decimal)> {
        let closes = self.indicators.quote.first().map(|quote| &quote.close[..]);
        self.timestamp
            .iter()
            .zip(closes.unwrap_or_default())
            .filter_map(|(second, close)| {
                let price = decimal(close.as_deref()?, DECIMALS)?;
                let time = Timestamp::from_second(*second).ok()?;
                (price > Decimal::ZERO).then_some((time, price))
            })
    }

    fn currency(&self) -> String {
        self.meta.currency.clone().unwrap_or_default()
    }
}

impl Yahoo {
    pub fn new(http: Arc<dyn Http>) -> Self {
        Self { http }
    }

    fn series(&self, symbol: &str, query: &str) -> Result<Series, Problem> {
        let url = format!("{URL}{}?{query}", escape(symbol));
        let Reply { status, body } = self.http.get(&url, &[("accept", "application/json")])?;
        if status == 404 {
            return Err(unknown(symbol));
        }
        let answer = serde_json::from_slice::<Answer>(&body);
        if status != 200 {
            let refusal = answer.ok().and_then(|answer| answer.chart.error);
            return Err(Problem::Refused {
                status,
                message: refusal.map(|error| error.description).unwrap_or_default(),
            });
        }
        let chart = answer.map_err(|_| Problem::Unreadable)?.chart;
        chart
            .result
            .and_then(|mut all| all.pop())
            .ok_or_else(|| unknown(symbol))
    }

    /// Asks for each symbol, a few at a time. Once the source does not answer, the next ones are
    /// not asked for: each would wait as long.
    fn each<T: Send>(
        &self,
        symbols: &[String],
        ask: impl Fn(&str) -> Result<T, Problem> + Sync,
    ) -> Answers<T> {
        let mut answers = Answers::new();
        let mut is_down = false;
        for group in symbols.chunks(AT_ONCE) {
            let results: Vec<_> = thread::scope(|scope| {
                let ask = &ask;
                let calls: Vec<_> = group
                    .iter()
                    .map(|symbol| (!is_down).then(|| scope.spawn(move || ask(symbol))))
                    .collect();
                calls
                    .into_iter()
                    .map(|call| match call {
                        Some(call) => call.join().unwrap_or(Err(Problem::Unreadable)),
                        None => Err(Problem::Unreachable),
                    })
                    .collect()
            });
            is_down |= results
                .iter()
                .any(|result| matches!(result, Err(Problem::Unreachable)));
            answers.extend(group.iter().cloned().zip(results));
        }
        answers
    }
}

fn unknown(symbol: &str) -> Problem {
    Problem::UnknownSymbol {
        symbol: symbol.to_owned(),
    }
}

impl PriceProvider for Yahoo {
    fn check(&self, _symbol: &str) -> Result<(), Problem> {
        Ok(())
    }

    fn latest(&self, symbols: &[String], pace: Pace) -> Result<Answers<Quote>, Problem> {
        let query = match pace {
            Pace::Session => "range=5d&interval=15m",
            Pace::Daily => "range=1mo&interval=1d",
        };
        Ok(self.each(symbols, |symbol| {
            let series = self.series(symbol, query)?;
            let (priced_at, price) =
                series
                    .prices()
                    .next_back()
                    .ok_or_else(|| Problem::NoPrice {
                        symbol: symbol.to_owned(),
                    })?;
            Ok(Quote {
                price,
                currency: series.currency(),
                priced_at,
            })
        }))
    }

    fn history(&self, symbols: &[String], range: Range, _now: &ZonedDateTime) -> Answers<History> {
        self.each(symbols, |symbol| {
            // One day more on each side: the days are cut in the time zone of the exchange.
            let second = |date: Date, days: i64| {
                date.to_zoned_datetime(TimeZone::UTC)
                    .map(|midnight| midnight.timestamp().as_second() + days * 86_400)
                    .map_err(|_| Problem::Unreadable)
            };
            let (from, to) = (second(range.first, -1)?, second(range.last, 2)?);
            let query = format!("period1={from}&period2={to}&interval=1d");
            let series = self.series(symbol, &query)?;
            let zone = series
                .meta
                .exchange_timezone_name
                .as_deref()
                .and_then(|name| TimeZone::get(name).ok())
                .unwrap_or(TimeZone::UTC);
            let mut days: Vec<DayPrice> = Vec::new();
            for (opening, price) in series.prices() {
                let date = opening.to_zoned_datetime(zone.clone()).date();
                if date < range.first || date > range.last {
                    continue;
                }
                // The same day twice: the later price is the closing one.
                days.retain(|day| day.date != date);
                days.push(DayPrice {
                    date,
                    price,
                    // The closing time is not given.
                    priced_at: None,
                });
            }
            if days.is_empty() {
                return Err(Problem::NoPrice {
                    symbol: symbol.to_owned(),
                });
            }
            Ok(History {
                days,
                currency: series.currency(),
                shortened_to: None,
            })
        })
    }
}
