//! Fills the days without a price with the past prices of the sources. Only by hand, with a
//! command: neither a page nor the worker does it.

use std::collections::HashMap;

use jiff::civil::Date;

use super::{
    History, Problem, Range, off_the_async_threads,
    update::{check_currency, symbols},
};
use crate::{
    db::wealth::{assets::Asset, history},
    domain::{dates::add_days, wealth::kinds::PriceSource},
    state::AppState,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Its price is typed by hand: there is no source to ask.
    Manual,
    /// Not asked for.
    Skipped(Problem),
    Failed(Problem),
    Filled {
        added: usize,
        already_there: usize,
        first: Date,
        last: Date,
        /// The source refused the whole length: only this number of days was asked.
        shortened_to: Option<i32>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backfill {
    pub asset_id: i64,
    pub name: String,
    pub outcome: Outcome,
}

/// From `days` days ago to yesterday: today belongs to the evening record. No day that already
/// has a price is changed. What was held on those days is unknown and stays empty.
pub async fn backfill(
    state: &AppState,
    assets: Vec<Asset>,
    days: i32,
    is_dry_run: bool,
) -> Vec<Backfill> {
    let now = state.now();
    let range = Range {
        first: add_days(now.date(), -days),
        last: add_days(now.date(), -1),
    };
    let mut outcomes = HashMap::new();
    for source in [PriceSource::CoinMarketCap, PriceSource::Yahoo] {
        let mut asked = Vec::new();
        for asset in assets.iter().filter(|asset| asset.price_source == source) {
            let checked = match state.prices.provider(source) {
                _ if asset.symbol.is_empty() => Err(Problem::NoSymbol),
                Some(Ok(provider)) => provider.check(&asset.symbol),
                Some(Err(off)) => Err(off),
                None => continue,
            };
            match checked {
                Ok(()) => asked.push(asset.clone()),
                Err(problem) => {
                    outcomes.insert(asset.id, Outcome::Skipped(problem));
                }
            }
        }
        let Some(Ok(provider)) = state.prices.provider(source).filter(|_| !asked.is_empty()) else {
            continue;
        };
        let (symbols, now) = (symbols(&asked), now.clone());
        let answers = off_the_async_threads(move || provider.history(&symbols, range, &now))
            .await
            .unwrap_or_default();
        for asset in asked {
            let outcome = match answers.get(&asset.symbol) {
                Some(Ok(past)) => fill(state, &asset, past, is_dry_run).await,
                Some(Err(problem)) => Err(problem.clone()),
                None => Err(Problem::Unreadable),
            };
            outcomes.insert(asset.id, outcome.unwrap_or_else(Outcome::Failed));
        }
    }
    assets
        .into_iter()
        .map(|asset| Backfill {
            outcome: outcomes.remove(&asset.id).unwrap_or(Outcome::Manual),
            asset_id: asset.id,
            name: asset.name,
        })
        .collect()
}

async fn fill(
    state: &AppState,
    asset: &Asset,
    past: &History,
    is_dry_run: bool,
) -> Result<Outcome, Problem> {
    check_currency(asset, &past.currency)?;
    let (Some(first), Some(last)) = (past.days.first(), past.days.last()) else {
        return Err(Problem::Unreadable);
    };
    let not_saved = |error: sqlx::Error| {
        tracing::error!(%error, asset = asset.id, "past prices not saved");
        Problem::NotSaved
    };
    let known = history::known_days(&state.db, asset.id, first.date, last.date)
        .await
        .map_err(not_saved)?;
    let missing: Vec<_> = past
        .days
        .iter()
        .filter(|day| !known.contains(&day.date))
        .map(|day| (day.date, day.price, day.priced_at))
        .collect();
    if !is_dry_run {
        history::add_past_prices(&state.db, asset, &missing)
            .await
            .map_err(not_saved)?;
    }
    Ok(Outcome::Filled {
        added: missing.len(),
        already_there: past.days.len() - missing.len(),
        first: first.date,
        last: last.date,
        shortened_to: past.shortened_to,
    })
}
