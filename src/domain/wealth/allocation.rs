//! Shares of the wealth: by asset class, account, zone, currency or member.

use std::{cmp::Reverse, collections::BTreeMap};

use rust_decimal::{Decimal, RoundingStrategy, dec, prelude::ToPrimitive};
use serde::{Deserialize, Serialize};

use super::{
    kinds::AccountKind,
    valuation::{Rates, convert_to_eur},
};

/// Colours of the charter, `--cat-1` to `--cat-5`. Beyond, the shares are put together.
const COLOR_COUNT: usize = 5;

/// Class of an account whose content is unknown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ManualClass {
    Cash,
    EuroFund,
    /// Same class as the assets of that kind: they add up.
    RealEstate,
    Crypto,
    Unallocated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ManualZone {
    France,
    Unallocated,
}

/// Class and zone of an account with a balance typed by hand. A retirement or company plan can
/// hold anything: nothing is guessed.
pub fn classify_manual_account(kind: AccountKind) -> (ManualClass, ManualZone) {
    match kind {
        AccountKind::SavingsBook | AccountKind::CurrentAccount => {
            (ManualClass::Cash, ManualZone::France)
        }
        AccountKind::LifeInsurance => (ManualClass::EuroFund, ManualZone::Unallocated),
        AccountKind::RealEstate => (ManualClass::RealEstate, ManualZone::Unallocated),
        AccountKind::Crypto => (ManualClass::Crypto, ManualZone::Unallocated),
        _ => (ManualClass::Unallocated, ManualZone::Unallocated),
    }
}

/// A holding or an account, with the label it has on the chosen axis.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllocationItem<K> {
    pub key: K,
    /// None when the price is unknown.
    pub value: Option<Decimal>,
    pub currency: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Share<K> {
    pub key: K,
    pub amount: Decimal,
    pub percentage: Decimal,
}

/// Shares from the largest to the smallest, and what is left aside.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Allocation<K> {
    pub shares: Vec<Share<K>>,
    pub total: Decimal,
    pub unconverted: BTreeMap<String, Decimal>,
    pub missing_price_count: u32,
    pub negative_count: u32,
}

impl<K> Allocation<K> {
    pub fn has_exclusions(&self) -> bool {
        !self.unconverted.is_empty() || self.missing_price_count > 0 || self.negative_count > 0
    }
}

/// Percentages with one decimal whose sum is exactly 100.0: each one is cut, then the missing
/// tenths go to those that lost the most.
pub fn rounded_percentages(amounts: &[Decimal]) -> Vec<Decimal> {
    let total: Decimal = amounts.iter().sum();
    if total <= Decimal::ZERO {
        return vec![Decimal::ZERO; amounts.len()];
    }
    let exact: Vec<_> = amounts
        .iter()
        .map(|amount| amount * Decimal::ONE_HUNDRED / total)
        .collect();
    let mut cut: Vec<_> = exact
        .iter()
        .map(|value| value.round_dp_with_strategy(1, RoundingStrategy::ToZero))
        .collect();
    let missing = (Decimal::ONE_HUNDRED - cut.iter().sum::<Decimal>()) / dec!(0.1);
    let mut order: Vec<_> = (0..amounts.len()).collect();
    // A stable sort: between equal losses, the first one wins.
    order.sort_by_key(|index| Reverse(exact[*index] - cut[*index]));
    for index in order.into_iter().take(missing.to_usize().unwrap_or(0)) {
        cut[index] += dec!(0.1);
    }
    cut
}

/// Adds the items that have the same key, in euros. Unknown prices, currencies without a rate
/// and negative values are left aside and counted; a zero adds nothing.
pub fn allocate<K: Ord + Clone>(items: &[AllocationItem<K>], rates: &Rates) -> Allocation<K> {
    let mut unconverted = BTreeMap::new();
    let mut missing_price_count = 0;
    let mut negative_count = 0;
    let mut sums: BTreeMap<&K, Decimal> = BTreeMap::new();
    for item in items {
        let Some(value) = item.value else {
            missing_price_count += 1;
            continue;
        };
        match convert_to_eur(value, &item.currency, rates) {
            None => *unconverted.entry(item.currency.clone()).or_default() += value,
            Some(eur) if eur < Decimal::ZERO => negative_count += 1,
            Some(eur) if eur.is_zero() => {}
            Some(eur) => *sums.entry(&item.key).or_default() += eur,
        }
    }
    // The map gives the keys in order, and the sort is stable.
    let mut sums: Vec<_> = sums.into_iter().collect();
    sums.sort_by_key(|(_, amount)| Reverse(*amount));
    let amounts: Vec<_> = sums.iter().map(|(_, amount)| *amount).collect();
    Allocation {
        total: amounts.iter().sum(),
        shares: sums
            .into_iter()
            .zip(rounded_percentages(&amounts))
            .map(|((key, amount), percentage)| Share {
                key: key.clone(),
                amount,
                percentage,
            })
            .collect(),
        unconverted,
        missing_price_count,
        negative_count,
    }
}

/// Shares as drawn: the five largest, then the others put together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupedShares<'a, K> {
    pub main: &'a [Share<K>],
    pub others: &'a [Share<K>],
}

impl<K> GroupedShares<'_, K> {
    /// Amount and percentage of the others together. None when there are none.
    pub fn others_total(&self) -> Option<(Decimal, Decimal)> {
        (!self.others.is_empty()).then(|| {
            (
                self.others.iter().map(|share| share.amount).sum(),
                self.others.iter().map(|share| share.percentage).sum(),
            )
        })
    }
}

pub fn group_shares<K>(shares: &[Share<K>]) -> GroupedShares<'_, K> {
    let (main, others) = shares.split_at(shares.len().min(COLOR_COUNT));
    GroupedShares { main, others }
}

/// Colour, 1 to 5, of each key shown (five at most).
///
/// `household` has the keys of the whole household, largest first: their rank sets the colour,
/// so a filter on one member does not change it. A key without a rank takes the first free one.
pub fn share_colors<K: Ord + Clone>(shown: &[K], household: &[K]) -> BTreeMap<K, usize> {
    let mut colors: BTreeMap<K, usize> = household
        .iter()
        .take(COLOR_COUNT)
        .zip(1..)
        .filter(|(key, _)| shown.contains(key))
        .map(|(key, color)| (key.clone(), color))
        .collect();
    let mut free = (1..=COLOR_COUNT)
        .filter(|color| !colors.values().any(|used| used == color))
        .collect::<Vec<_>>()
        .into_iter();
    for key in shown {
        if !colors.contains_key(key)
            && let Some(color) = free.next()
        {
            colors.insert(key.clone(), color);
        }
    }
    colors
}
