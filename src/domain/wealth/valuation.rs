//! Value of the holdings and of the accounts, in euros.
//!
//! Each holding is rounded to the cent, then the rounded values are added: the total shown is
//! always the exact sum of the rows shown. Costs are converted at today's rate too, so a gain in
//! euros also holds the effect of the exchange rate.

use std::collections::BTreeMap;

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::money::{round, to_cents};

pub const EURO: &str = "EUR";

/// Units of each currency for one euro, as published by the European Central Bank.
pub type Rates = BTreeMap<String, Decimal>;

/// None without a rate for this currency.
pub fn convert_to_eur(amount: Decimal, currency: &str, rates: &Rates) -> Option<Decimal> {
    if currency == EURO {
        return Some(amount);
    }
    let rate = rates.get(currency).filter(|rate| **rate > Decimal::ZERO)?;
    Some(to_cents(amount / rate))
}

/// None when the price is unknown.
pub fn holding_value(quantity: Decimal, price: Option<Decimal>) -> Option<Decimal> {
    price.map(|price| to_cents(quantity * price))
}

pub fn cost_basis(quantity: Decimal, average_cost: Decimal) -> Decimal {
    to_cents(quantity * average_cost)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gain {
    pub amount: Decimal,
    /// Of the cost. None when nothing was paid, or when more was taken back than paid.
    pub percentage: Option<Decimal>,
}

pub fn gain(value: Decimal, cost: Decimal) -> Gain {
    let amount = value - cost;
    Gain {
        amount,
        percentage: (cost > Decimal::ZERO).then(|| to_cents(amount * Decimal::ONE_HUNDRED / cost)),
    }
}

pub fn unrealised_gain(
    quantity: Decimal,
    average_cost: Decimal,
    price: Option<Decimal>,
) -> Option<Gain> {
    holding_value(quantity, price).map(|value| gain(value, cost_basis(quantity, average_cost)))
}

/// A value to add, in its own currency.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Amount {
    /// None when the price is unknown.
    pub value: Option<Decimal>,
    pub currency: String,
    pub cost: Option<Decimal>,
}

/// What was converted from one currency.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Converted {
    pub original: Decimal,
    pub eur: Decimal,
}

impl Converted {
    fn add(&mut self, other: Self) {
        self.original += other.original;
        self.eur += other.eur;
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Valuation {
    /// The total shown, conversions included.
    pub total_eur: Decimal,
    /// Sums left aside, by currency without a rate.
    pub unconverted: BTreeMap<String, Decimal>,
    pub converted: BTreeMap<String, Converted>,
    /// Holdings without a price, not counted.
    pub missing_price_count: u32,
    pub cost_eur: Decimal,
    /// Value of the holdings whose cost is known: the gain compares only those.
    pub value_with_cost_eur: Decimal,
    pub has_cost: bool,
}

impl Valuation {
    /// Whether the total really holds everything.
    pub fn is_complete(&self) -> bool {
        self.unconverted.is_empty() && self.missing_price_count == 0
    }

    pub fn gain(&self) -> Option<Gain> {
        self.has_cost
            .then(|| gain(self.value_with_cost_eur, self.cost_eur))
    }
}

pub fn account_value(amounts: &[Amount], rates: &Rates) -> Valuation {
    let mut total = Valuation::default();
    for amount in amounts {
        let Some(value) = amount.value else {
            total.missing_price_count += 1;
            continue;
        };
        let currency = &amount.currency;
        let Some(eur) = convert_to_eur(value, currency, rates) else {
            *total.unconverted.entry(currency.clone()).or_default() += value;
            continue;
        };
        total.total_eur += eur;
        if currency != EURO {
            total
                .converted
                .entry(currency.clone())
                .or_default()
                .add(Converted {
                    original: value,
                    eur,
                });
        }
        if let Some(cost) = amount
            .cost
            .and_then(|cost| convert_to_eur(cost, currency, rates))
        {
            total.has_cost = true;
            total.cost_eur += cost;
            total.value_with_cost_eur += eur;
        }
    }
    total
}

/// Subtotal of a member, total of the household.
pub fn add_up(valuations: &[Valuation]) -> Valuation {
    let mut total = Valuation::default();
    for valuation in valuations {
        total.total_eur += valuation.total_eur;
        total.missing_price_count += valuation.missing_price_count;
        total.cost_eur += valuation.cost_eur;
        total.value_with_cost_eur += valuation.value_with_cost_eur;
        total.has_cost |= valuation.has_cost;
        for (currency, sum) in &valuation.unconverted {
            *total.unconverted.entry(currency.clone()).or_default() += sum;
        }
        for (currency, converted) in &valuation.converted {
            total
                .converted
                .entry(currency.clone())
                .or_default()
                .add(*converted);
        }
    }
    total
}

/// Effect of a change of price on the quantity held today, in euros at today's rate.
pub fn holding_change(
    quantity: Decimal,
    price_change: Decimal,
    currency: &str,
    rates: &Rates,
) -> Option<Decimal> {
    convert_to_eur(to_cents(quantity * price_change), currency, rates)
}

/// Average cost of (quantity, average cost) pairs, weighted by quantity, with 6 decimals.
pub fn mean_average_cost(holdings: &[(Decimal, Decimal)]) -> Option<Decimal> {
    let quantity: Decimal = holdings.iter().map(|(quantity, _)| *quantity).sum();
    let cost: Decimal = holdings
        .iter()
        .map(|(quantity, cost)| quantity * cost)
        .sum();
    (quantity > Decimal::ZERO).then(|| round(cost / quantity, 6))
}
