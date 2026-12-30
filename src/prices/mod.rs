//! Prices and exchange rates from outside. The only part of the program that opens a connection to
//! the internet: pages and commands ask `update` or `backfill`, never a source.
//!
//! A source receives the symbols of the assets and nothing else: no name, no quantity, no amount.
//! To add one: implement `PriceProvider`, add its code to `PriceSource`, then name it in
//! `PriceSources::provider`.

pub mod backfill;
pub mod coinmarketcap;
mod ecb;
mod http;
pub mod incidents;
pub mod texts;
pub mod update;
mod yahoo;

use std::{collections::HashMap, str::FromStr, sync::Arc};

use jiff::{Timestamp, ZonedDateTime, civil::Date};
use rust_decimal::{Decimal, RoundingStrategy};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

pub use self::http::{Http, HttpError, Internet, Reply};
use crate::{
    config::{ApiKey, Config},
    domain::wealth::kinds::PriceSource,
};

/// Why there is no new price. Written in the log of the updates as a code; `texts` says it in
/// words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum Problem {
    /// Nothing to ask: these three are not errors.
    NoSymbol,
    MissingKey,
    YahooOff,
    NotANumber {
        symbol: String,
    },
    /// Network down, name not found, no answer in time.
    Unreachable,
    /// The source refused. `message` is its own explanation, if it gave one.
    Refused {
        status: u16,
        message: String,
    },
    Unreadable,
    UnknownSymbol {
        symbol: String,
    },
    NoPrice {
        symbol: String,
    },
    /// Kept out: a price in dollars counted as euros would give a false total.
    OtherCurrency {
        given: String,
        expected: String,
    },
    /// The database refused the price.
    NotSaved,
}

/// A price as the source gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quote {
    pub price: Decimal,
    pub currency: String,
    pub priced_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayPrice {
    pub date: Date,
    pub price: Decimal,
    /// None when the source only gives the day.
    pub priced_at: Option<Timestamp>,
}

/// Prices of the past, oldest first, one per day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct History {
    pub days: Vec<DayPrice>,
    pub currency: String,
    /// The source refused the whole length: only this number of days was asked.
    pub shortened_to: Option<i32>,
}

/// What each symbol received.
pub type Answers<T> = HashMap<String, Result<T, Problem>>;

/// How old a price can be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pace {
    /// Several prices a day.
    Session,
    /// One price a day, sometimes several days late.
    Daily,
}

/// Dates of a request for past prices, both included.
#[derive(Debug, Clone, Copy)]
pub struct Range {
    pub first: Date,
    pub last: Date,
}

/// A source of prices. The calls wait for the network: run them outside the async threads.
pub trait PriceProvider: Send + Sync {
    /// Why this symbol cannot be asked for, if so.
    fn check(&self, symbol: &str) -> Result<(), Problem>;

    /// Latest price of each symbol. The error is for a failure that touches all of them.
    fn latest(&self, symbols: &[String], pace: Pace) -> Result<Answers<Quote>, Problem>;

    fn history(&self, symbols: &[String], range: Range, now: &ZonedDateTime) -> Answers<History>;
}

/// The sources this installation can ask.
#[derive(Clone)]
pub struct PriceSources {
    http: Arc<dyn Http>,
    coinmarketcap_key: Option<ApiKey>,
    is_yahoo_on: bool,
}

impl PriceSources {
    pub fn new(config: &Config, http: Arc<dyn Http>) -> Self {
        Self {
            http,
            coinmarketcap_key: config.coinmarketcap_key.clone(),
            is_yahoo_on: config.is_yahoo_on,
        }
    }

    pub fn has_crypto(&self) -> bool {
        self.coinmarketcap_key.is_some()
    }

    pub fn has_stocks(&self) -> bool {
        self.is_yahoo_on
    }

    /// None for a price typed by hand. The error says why the source cannot be asked.
    fn provider(&self, source: PriceSource) -> Option<Result<Box<dyn PriceProvider>, Problem>> {
        let http = self.http.clone();
        match source {
            PriceSource::Manual => None,
            PriceSource::CoinMarketCap => Some(match &self.coinmarketcap_key {
                Some(key) => Ok(Box::new(coinmarketcap::CoinMarketCap::new(
                    http,
                    key.clone(),
                ))),
                None => Err(Problem::MissingKey),
            }),
            PriceSource::Yahoo => Some(if self.is_yahoo_on {
                Ok(Box::new(yahoo::Yahoo::new(http)))
            } else {
                Err(Problem::YahooOff)
            }),
        }
    }
}

/// Runs calls that wait for the network without blocking the other requests.
async fn off_the_async_threads<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let result = tokio::task::spawn_blocking(work).await;
    result
        .inspect_err(|error| tracing::error!(%error, "a price source stopped the program"))
        .ok()
}

/// A number of a JSON answer, read from its own digits: a price never goes through a binary
/// number.
fn decimal(number: &RawValue, decimals: u32) -> Option<Decimal> {
    let digits = number.get().trim_matches('"');
    let value = Decimal::from_str(digits)
        .or_else(|_| Decimal::from_scientific(digits))
        .ok()?;
    Some(value.round_dp_with_strategy(decimals, RoundingStrategy::MidpointAwayFromZero))
}
