//! Updates of the prices and of the exchange rates: by the worker, a command, or the button of
//! the wealth page.
//!
//! - Only the assets held in an active account are asked for, never the ones typed by hand.
//! - A failure is written in the log of the updates and the last price stays: nothing stops.
//! - A price replaces the one shown only when it is newer.

use std::collections::{BTreeSet, HashMap};

use jiff::{SignedDuration, Timestamp, civil::Date};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::{Pace, Problem, Quote, ecb, off_the_async_threads};
use crate::{
    db::wealth::{
        assets::{self, Asset},
        updates::{self, Counts},
    },
    domain::wealth::kinds::{AssetKind, PriceSource, StartedBy, UpdateCategory},
    state::AppState,
};

/// Between two uses of the button.
const BUTTON_WAIT: SignedDuration = SignedDuration::from_secs(60);
const LOG_AGE: SignedDuration = SignedDuration::from_hours(30 * 24);

/// What the button updates. The exchange rates change once a day: the worker is enough.
pub const BUTTON_CATEGORIES: [UpdateCategory; 3] = [
    UpdateCategory::Crypto,
    UpdateCategory::Stocks,
    UpdateCategory::Funds,
];

/// What a source gave.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum News {
    Price {
        price: Decimal,
        currency: String,
        priced_at: Timestamp,
    },
    Rate {
        rate: Decimal,
        date: Date,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", content = "detail", rename_all = "snake_case")]
pub enum Outcome {
    Updated(News),
    /// The one shown is as recent.
    AlreadyKnown(News),
    /// Not asked for.
    Skipped(Problem),
    Failed(Problem),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    /// Of the asset or of the currency. Empty when the whole update failed.
    pub name: String,
    #[serde(flatten)]
    pub outcome: Outcome,
}

impl Line {
    fn new(name: impl Into<String>, outcome: Outcome) -> Self {
        Self {
            name: name.into(),
            outcome,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub category: UpdateCategory,
    pub lines: Vec<Line>,
}

impl Report {
    pub fn counts(&self) -> Counts {
        let mut counts = Counts::default();
        for line in &self.lines {
            match line.outcome {
                Outcome::Updated(_) => counts.updated += 1,
                Outcome::AlreadyKnown(_) | Outcome::Skipped(_) => counts.skipped += 1,
                Outcome::Failed(_) => counts.errors += 1,
            }
        }
        counts
    }
}

/// Asks the source of a category and keeps what it gives. A dry run writes nothing.
pub async fn update(
    state: &AppState,
    category: UpdateCategory,
    started_by: StartedBy,
    is_dry_run: bool,
) -> Report {
    let run = if is_dry_run {
        None
    } else {
        updates::start(&state.db, category, started_by, state.now().timestamp())
            .await
            .inspect_err(|error| tracing::error!(%error, "price update not logged"))
            .ok()
    };
    let lines = match category {
        UpdateCategory::Crypto => {
            let is_crypto = |asset: &Asset| asset.price_source == PriceSource::CoinMarketCap;
            update_assets(
                state,
                PriceSource::CoinMarketCap,
                is_crypto,
                Pace::Session,
                is_dry_run,
            )
            .await
        }
        UpdateCategory::Stocks => {
            let is_stock = |asset: &Asset| {
                asset.price_source == PriceSource::Yahoo && asset.kind != AssetKind::Fund
            };
            update_assets(
                state,
                PriceSource::Yahoo,
                is_stock,
                Pace::Session,
                is_dry_run,
            )
            .await
        }
        UpdateCategory::Funds => {
            let is_fund = |asset: &Asset| {
                asset.price_source == PriceSource::Yahoo && asset.kind == AssetKind::Fund
            };
            update_assets(state, PriceSource::Yahoo, is_fund, Pace::Daily, is_dry_run).await
        }
        UpdateCategory::ExchangeRates => update_rates(state, is_dry_run).await,
    };
    let report = Report {
        category,
        lines: lines.unwrap_or_else(|problem| vec![Line::new("", Outcome::Failed(problem))]),
    };
    let counts = report.counts();
    tracing::info!(
        category = category.code(),
        updated = counts.updated,
        skipped = counts.skipped,
        errors = counts.errors,
        "price update"
    );
    if let Some(run) = run
        && let Err(error) = finish(state, run, &report).await
    {
        tracing::error!(
            error = format!("{error:#}"),
            "end of the price update not logged"
        );
    }
    report
}

async fn finish(state: &AppState, run: i64, report: &Report) -> anyhow::Result<()> {
    let lines = serde_json::to_string(&report.lines)?;
    let now = state.now().timestamp();
    updates::finish(&state.db, run, now, report.counts(), &lines).await?;
    Ok(())
}

fn not_saved(error: &sqlx::Error) -> Problem {
    tracing::error!(%error, "price update");
    Problem::NotSaved
}

async fn update_assets(
    state: &AppState,
    source: PriceSource,
    is_concerned: impl Fn(&Asset) -> bool,
    pace: Pace,
    is_dry_run: bool,
) -> Result<Vec<Line>, Problem> {
    let mut assets = assets::held(&state.db).await.map_err(|e| not_saved(&e))?;
    assets.retain(is_concerned);
    let provider = match state.prices.provider(source) {
        None => return Ok(Vec::new()),
        Some(Err(off)) => {
            return Ok(assets
                .into_iter()
                .map(|asset| Line::new(asset.name, Outcome::Skipped(off.clone())))
                .collect());
        }
        Some(Ok(provider)) => provider,
    };
    let (asked, mut lines) = split(assets, |symbol| provider.check(symbol));
    if asked.is_empty() {
        return Ok(lines);
    }
    let symbols = symbols(&asked);
    let answers = off_the_async_threads(move || provider.latest(&symbols, pace))
        .await
        .unwrap_or(Err(Problem::Unreadable));
    for asset in asked {
        let answer = match &answers {
            Ok(answers) => answers
                .get(&asset.symbol)
                .cloned()
                .unwrap_or(Err(Problem::Unreadable)),
            Err(problem) => Err(problem.clone()),
        };
        let outcome = match answer {
            Ok(quote) => keep(state, &asset, quote, is_dry_run).await,
            Err(problem) => Err(problem),
        };
        if let Err(problem) = &outcome {
            tracing::warn!(asset = asset.id, ?problem, "price not updated");
        }
        lines.push(Line::new(
            asset.name,
            outcome.unwrap_or_else(Outcome::Failed),
        ));
    }
    Ok(lines)
}

/// The assets to ask for, and a line for each of the others.
pub(super) fn split(
    assets: Vec<Asset>,
    check: impl Fn(&str) -> Result<(), Problem>,
) -> (Vec<Asset>, Vec<Line>) {
    let mut asked = Vec::new();
    let mut lines = Vec::new();
    for asset in assets {
        let checked = if asset.symbol.is_empty() {
            Err(Problem::NoSymbol)
        } else {
            check(&asset.symbol)
        };
        match checked {
            Ok(()) => asked.push(asset),
            Err(problem) => lines.push(Line::new(asset.name, Outcome::Skipped(problem))),
        }
    }
    (asked, lines)
}

/// Each symbol once, even when several assets share it.
pub(super) fn symbols(assets: &[Asset]) -> Vec<String> {
    let all: BTreeSet<_> = assets.iter().map(|asset| asset.symbol.clone()).collect();
    all.into_iter().collect()
}

pub(super) fn check_currency(asset: &Asset, given: &str) -> Result<(), Problem> {
    if asset.currency == given {
        Ok(())
    } else {
        Err(Problem::OtherCurrency {
            given: given.to_owned(),
            expected: asset.currency.clone(),
        })
    }
}

async fn keep(
    state: &AppState,
    asset: &Asset,
    quote: Quote,
    is_dry_run: bool,
) -> Result<Outcome, Problem> {
    check_currency(asset, &quote.currency)?;
    let is_newer = if is_dry_run {
        asset
            .last_price_at
            .is_none_or(|last| last < quote.priced_at)
    } else {
        assets::receive_price(
            &state.db,
            asset.id,
            quote.price,
            quote.priced_at,
            asset.price_source,
        )
        .await
        .map_err(|e| not_saved(&e))?
    };
    let news = News::Price {
        price: quote.price,
        currency: quote.currency,
        priced_at: quote.priced_at,
    };
    Ok(if is_newer {
        Outcome::Updated(news)
    } else {
        Outcome::AlreadyKnown(news)
    })
}

async fn update_rates(state: &AppState, is_dry_run: bool) -> Result<Vec<Line>, Problem> {
    let http = state.prices.http.clone();
    let rates = off_the_async_threads(move || ecb::latest(http.as_ref()))
        .await
        .unwrap_or(Err(Problem::Unreadable))?;
    let known: HashMap<_, _> = {
        let latest = assets::latest_rates(&state.db)
            .await
            .map_err(|e| not_saved(&e))?;
        latest
            .dates
            .into_iter()
            .filter_map(|(currency, date)| {
                let rate = *latest.rates.get(&currency)?;
                Some((currency, (date, rate)))
            })
            .collect()
    };
    let mut lines = Vec::new();
    for ecb::Rate {
        currency,
        date,
        rate,
    } in rates
    {
        let changed = if is_dry_run {
            Ok(known.get(&currency) != Some(&(date, rate)))
        } else {
            assets::receive_rate(&state.db, &currency, date, rate).await
        };
        let news = News::Rate { rate, date };
        let outcome = match changed {
            Ok(true) => Outcome::Updated(news),
            Ok(false) => Outcome::AlreadyKnown(news),
            Err(error) => Outcome::Failed(not_saved(&error)),
        };
        lines.push(Line::new(currency, outcome));
    }
    Ok(lines)
}

/// Seconds before the button can be used again. Zero when it can.
pub async fn button_wait(state: &AppState) -> sqlx::Result<i64> {
    let Some(last) = updates::last_button_use(&state.db).await? else {
        return Ok(0);
    };
    let left = BUTTON_WAIT - state.now().timestamp().duration_since(last);
    // Rounded up: "again in 0 s" would be a refusal without a reason.
    Ok((left.as_millis() + 999).div_euclid(1000).max(0) as i64)
}

/// Deletes the updates of more than 30 days ago from the log.
pub async fn purge_log(state: &AppState) -> sqlx::Result<u64> {
    updates::delete_before(&state.db, state.now().timestamp() - LOG_AGE).await
}
