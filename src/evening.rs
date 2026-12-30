//! What is written every evening for the curves: the value of each account, the price of each
//! asset. Doing it again the same day replaces the figures.

use jiff::civil::Date;
use rust_decimal::Decimal;
use sqlx::PgPool;

use crate::{
    db::wealth::{
        assets,
        history::{self, AccountSnapshot, DailyPrice},
        holdings,
    },
    domain::wealth::{
        kinds::PriceSource,
        valuation::{Rates, convert_to_eur, holding_value},
    },
    wealth::Wealth,
};

/// Writes the value of each active account, with the prices and balances known now.
pub async fn take_snapshots(db: &PgPool, date: Date) -> sqlx::Result<Vec<AccountSnapshot>> {
    let wealth = Wealth::load(db, date).await?;
    let snapshots: Vec<_> = wealth
        .accounts()
        .map(|valued| AccountSnapshot {
            account_id: valued.account.id,
            value_eur: valued.valuation.total_eur,
            gain_eur: valued.valuation.gain().map(|gain| gain.amount),
            is_complete: valued.valuation.is_complete(),
        })
        .collect();
    history::save_snapshots(db, date, &snapshots).await?;
    Ok(snapshots)
}

/// Names of the assets, by what happened.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DailyReport {
    pub saved: Vec<String>,
    pub without_price: Vec<String>,
    pub failed: Vec<String>,
}

/// Writes the price shown of each asset held. One that fails does not stop the others.
pub async fn record_daily_prices(db: &PgPool, date: Date) -> sqlx::Result<DailyReport> {
    let rates = assets::latest_rates(db).await?.rates;
    let mut report = DailyReport::default();
    for asset in assets::held(db).await? {
        let Some(price) = asset.last_price else {
            report.without_price.push(asset.name);
            continue;
        };
        let quantities: Vec<_> = holdings::of_asset(db, asset.id)
            .await?
            .iter()
            .map(|holding| holding.quantity)
            .collect();
        let day = DailyPrice {
            asset_id: asset.id,
            price,
            quantity: (!quantities.is_empty()).then(|| quantities.iter().sum()),
            value_eur: total_in_eur(&quantities, price, &asset.currency, &rates),
            currency: asset.currency,
            source: asset.last_price_source.unwrap_or(PriceSource::Manual),
            priced_at: asset.last_price_at,
        };
        match history::save_daily_price(db, date, &day).await {
            Ok(()) => report.saved.push(asset.name),
            Err(error) => {
                tracing::error!(%error, asset = asset.id, "daily price not saved");
                report.failed.push(asset.name);
            }
        }
    }
    Ok(report)
}

/// Rounded one by one, as on the pages. None without an exchange rate: never a partial total.
fn total_in_eur(
    quantities: &[Decimal],
    price: Decimal,
    currency: &str,
    rates: &Rates,
) -> Option<Decimal> {
    if quantities.is_empty() {
        return None;
    }
    quantities
        .iter()
        .map(|quantity| {
            let value = holding_value(*quantity, Some(price))?;
            convert_to_eur(value, currency, rates)
        })
        .sum()
}
