//! The wealth as it is today: accounts read from the database, then valued. The pages and the
//! evening snapshots use the same functions, so they always show the same figures.

use std::collections::HashMap;

use jiff::civil::Date;
use rust_decimal::Decimal;
use sqlx::PgPool;

use crate::{
    db::{
        members::{self, Member},
        wealth::{
            accounts::{self, Account, ManualBalance},
            assets::{self, Asset, LatestRates},
            contributions::{self, Contribution},
            history::{self, Scope},
            holdings::{self, Holding},
        },
    },
    domain::{
        dates::add_days,
        wealth::{
            history::{
                Change, Changes, Curve, Point, Snapshot, build_curve, changes, reference_dates,
            },
            performance::{self, Performance, is_balance_outdated, latest_balance, performance},
            valuation::{
                Amount, EURO, Gain, Rates, Valuation, account_value, add_up, convert_to_eur,
                cost_basis, gain, holding_change, holding_value, mean_average_cost,
            },
        },
    },
};

/// A holding with its value, in the currency of its asset.
#[derive(Debug, Clone)]
pub struct ValuedHolding {
    pub holding: Holding,
    pub asset: Asset,
    /// None when the price is unknown.
    pub value: Option<Decimal>,
    pub gain: Option<Gain>,
    /// Only for another currency than the euro. None without an exchange rate.
    pub value_eur: Option<Decimal>,
    pub gain_eur: Option<Gain>,
    /// Of the price, over the chosen period.
    pub change: Option<Change>,
    /// Effect of that change on what is held, in euros.
    pub change_eur: Option<Decimal>,
}

impl ValuedHolding {
    fn new(holding: Holding, asset: Asset, rates: &Rates) -> Self {
        let value = holding_value(holding.quantity, asset.last_price);
        let cost = cost_basis(holding.quantity, holding.average_cost);
        let to_eur = |amount| convert_to_eur(amount, &asset.currency, rates);
        let value_eur = value.filter(|_| asset.currency != EURO).and_then(to_eur);
        Self {
            gain: value.map(|value| gain(value, cost)),
            gain_eur: value_eur
                .zip(to_eur(cost))
                .map(|(value, cost)| gain(value, cost)),
            value,
            value_eur,
            change: None,
            change_eur: None,
            holding,
            asset,
        }
    }

    fn amount(&self) -> Amount {
        Amount {
            value: self.value,
            currency: self.asset.currency.clone(),
            cost: Some(cost_basis(self.holding.quantity, self.holding.average_cost)),
        }
    }
}

/// An account whose value is typed by hand.
#[derive(Debug, Clone)]
pub struct ManualContent {
    /// Latest first.
    pub balances: Vec<ManualBalance>,
    pub latest: Option<(Date, Decimal)>,
    pub is_outdated: bool,
    pub performance: Performance,
}

#[derive(Debug, Clone)]
pub enum Content {
    Holdings(Vec<ValuedHolding>),
    Manual(ManualContent),
}

#[derive(Debug, Clone)]
pub struct ValuedAccount {
    pub account: Account,
    pub content: Content,
    /// Oldest first.
    pub contributions: Vec<Contribution>,
    pub valuation: Valuation,
    /// Over the chosen period.
    pub change: Option<Change>,
}

impl ValuedAccount {
    fn new(
        account: Account,
        holdings: Vec<ValuedHolding>,
        balances: Vec<ManualBalance>,
        contributions: Vec<Contribution>,
        rates: &Rates,
        today: Date,
    ) -> Self {
        let (content, amounts): (_, Vec<_>) = if account.has_holdings() {
            let amounts = holdings.iter().map(ValuedHolding::amount).collect();
            (Content::Holdings(holdings), amounts)
        } else {
            let manual = ManualContent::new(balances, &contributions, today);
            // Without a contribution the cost is unknown: no gain, rather than a false one.
            let amount = manual.latest.map(|(_, value)| Amount {
                value: Some(value),
                currency: account.currency.clone(),
                cost: manual.performance.total_contributed,
            });
            (Content::Manual(manual), amount.into_iter().collect())
        };
        Self {
            account,
            content,
            contributions,
            valuation: account_value(&amounts, rates),
            change: None,
        }
    }

    pub fn holdings(&self) -> &[ValuedHolding] {
        match &self.content {
            Content::Holdings(holdings) => holdings,
            Content::Manual(_) => &[],
        }
    }

    pub fn manual(&self) -> Option<&ManualContent> {
        match &self.content {
            Content::Holdings(_) => None,
            Content::Manual(manual) => Some(manual),
        }
    }

    /// Contributions in euros at today's rate. None without a rate: never a partial total.
    pub fn contributions_in_eur(&self, rates: &Rates) -> Option<Vec<performance::Contribution>> {
        self.contributions
            .iter()
            .map(|c| {
                Some((
                    c.date,
                    convert_to_eur(c.amount, &self.account.currency, rates)?,
                ))
            })
            .collect()
    }
}

impl ManualContent {
    fn new(balances: Vec<ManualBalance>, contributions: &[Contribution], today: Date) -> Self {
        let dated: Vec<_> = balances.iter().map(|b| (b.date, b.value)).collect();
        let latest = latest_balance(&dated);
        let contributions: Vec<_> = contributions.iter().map(|c| (c.date, c.amount)).collect();
        Self {
            balances,
            latest,
            is_outdated: is_balance_outdated(latest.map(|(date, _)| date), today),
            performance: performance(
                &contributions,
                latest.map(|(date, _)| date),
                latest.map(|(_, value)| value),
                Some(today),
            ),
        }
    }
}

/// Reads what is in these accounts, and values it with today's prices and rates.
pub async fn value_accounts(
    db: &PgPool,
    accounts: Vec<Account>,
    rates: &Rates,
    today: Date,
) -> sqlx::Result<Vec<ValuedAccount>> {
    let ids: Vec<_> = accounts.iter().map(|account| account.id).collect();
    let holdings = holdings::of_accounts(db, &ids).await?;
    let asset_ids: Vec<_> = holdings.iter().map(|holding| holding.asset_id).collect();
    let assets: HashMap<_, _> = assets::with_ids(db, &asset_ids)
        .await?
        .into_iter()
        .map(|asset| (asset.id, asset))
        .collect();
    let mut holdings_of: HashMap<i64, Vec<ValuedHolding>> = HashMap::new();
    for holding in holdings {
        if let Some(asset) = assets.get(&holding.asset_id) {
            holdings_of
                .entry(holding.account_id)
                .or_default()
                .push(ValuedHolding::new(holding, asset.clone(), rates));
        }
    }
    let mut balances_of: HashMap<i64, Vec<ManualBalance>> = HashMap::new();
    for balance in accounts::balances(db, &ids).await? {
        balances_of
            .entry(balance.account_id)
            .or_default()
            .push(balance);
    }
    let mut contributions_of: HashMap<i64, Vec<Contribution>> = HashMap::new();
    for contribution in contributions::of_accounts(db, &ids).await? {
        contributions_of
            .entry(contribution.account_id)
            .or_default()
            .push(contribution);
    }
    Ok(accounts
        .into_iter()
        .map(|account| {
            let id = account.id;
            ValuedAccount::new(
                account,
                holdings_of.remove(&id).unwrap_or_default(),
                balances_of.remove(&id).unwrap_or_default(),
                contributions_of.remove(&id).unwrap_or_default(),
                rates,
                today,
            )
        })
        .collect())
}

/// Active accounts of a member who has some.
#[derive(Debug, Clone)]
pub struct MemberWealth {
    pub member: Member,
    pub accounts: Vec<ValuedAccount>,
    pub total: Valuation,
}

/// The active accounts of the household, or of one member.
#[derive(Debug, Clone)]
pub struct Wealth {
    pub members: Vec<MemberWealth>,
    pub total: Valuation,
    pub rates: Rates,
    /// Of the oldest exchange rate used in the total of the household.
    pub rates_date: Option<Date>,
}

impl Wealth {
    pub async fn load(db: &PgPool, today: Date) -> sqlx::Result<Self> {
        let LatestRates { rates, dates } = assets::latest_rates(db).await?;
        let mut accounts = value_accounts(db, accounts::active(db).await?, &rates, today).await?;
        let mut of_members = Vec::new();
        for member in members::all(db).await? {
            let (own, others): (Vec<_>, _) = accounts
                .into_iter()
                .partition(|valued| valued.account.owner_id == member.id);
            accounts = others;
            if !own.is_empty() {
                of_members.push(MemberWealth {
                    member,
                    total: total_of(&own),
                    accounts: own,
                });
            }
        }
        let totals: Vec<_> = of_members.iter().map(|m| m.total.clone()).collect();
        let total = add_up(&totals);
        Ok(Self {
            rates_date: dates
                .into_iter()
                .filter(|(currency, _)| total.converted.contains_key(currency))
                .map(|(_, date)| date)
                .min(),
            members: of_members,
            total,
            rates,
        })
    }

    /// Keeps one member only.
    pub fn of_member(mut self, member_id: i64) -> Self {
        self.members.retain(|of| of.member.id == member_id);
        self.total = self
            .members
            .first()
            .map(|of| of.total.clone())
            .unwrap_or_default();
        self
    }

    pub fn accounts(&self) -> impl Iterator<Item = &ValuedAccount> {
        self.members.iter().flat_map(|of| &of.accounts)
    }

    /// Fills the change of each account and of each price since `start`.
    pub async fn add_changes(
        &mut self,
        db: &PgPool,
        start: Option<Date>,
        today: Date,
    ) -> sqlx::Result<()> {
        let ids: Vec<_> = self.accounts().map(|valued| valued.account.id).collect();
        let references = history::account_references(db, &ids, start, today).await?;
        for valued in self.members.iter_mut().flat_map(|of| &mut of.accounts) {
            let now = Point {
                date: today,
                value: valued.valuation.total_eur,
                is_complete: valued.valuation.is_complete(),
            };
            valued.change = references
                .get(&valued.account.id)
                .map(|reference| Change::new(&now, reference, start, 1));
        }
        let accounts = self.members.iter_mut().flat_map(|of| &mut of.accounts);
        add_price_changes(db, accounts, &self.rates, start, today).await
    }
}

fn total_of(accounts: &[ValuedAccount]) -> Valuation {
    let valuations: Vec<_> = accounts.iter().map(|v| v.valuation.clone()).collect();
    add_up(&valuations)
}

/// Fills the change of the price of each holding since `start`.
pub async fn add_price_changes(
    db: &PgPool,
    accounts: impl Iterator<Item = &mut ValuedAccount>,
    rates: &Rates,
    start: Option<Date>,
    today: Date,
) -> sqlx::Result<()> {
    let mut all: Vec<_> = accounts
        .flat_map(|valued| match &mut valued.content {
            Content::Holdings(holdings) => holdings.as_mut_slice(),
            Content::Manual(_) => &mut [],
        })
        .collect();
    let ids: Vec<_> = all.iter().map(|valued| valued.asset.id).collect();
    let references = history::price_references(db, &ids, start, today).await?;
    for valued in &mut all {
        let Some((price, reference)) = valued
            .asset
            .last_price
            .zip(references.get(&valued.asset.id))
        else {
            continue;
        };
        let change = Change::new(&point(today, price), reference, start, 1);
        valued.change_eur = holding_change(
            valued.holding.quantity,
            change.amount,
            &valued.asset.currency,
            rates,
        );
        valued.change = Some(change);
    }
    Ok(())
}

fn point(date: Date, value: Decimal) -> Point {
    Point {
        date,
        value,
        is_complete: true,
    }
}

/// Changes since yesterday, the end of last month and the end of last year.
pub async fn total_changes(
    db: &PgPool,
    total: &Valuation,
    scope: Scope,
    today: Date,
) -> sqlx::Result<Changes> {
    // A missing evening is replaced by one of the seven days before.
    let start = add_days(reference_dates(today).previous_year_end, -7);
    let snapshots = history::snapshots(db, scope, Some(start))
        .await?
        .into_iter()
        .map(|point| {
            let snapshot = Snapshot {
                value: point.value,
                is_complete: point.is_complete,
            };
            (point.date, snapshot)
        })
        .collect();
    Ok(changes(
        total.total_eur,
        total.is_complete(),
        &snapshots,
        today,
    ))
}

/// Curve of the snapshots, ended by the value of today.
pub async fn wealth_curve(
    db: &PgPool,
    total: &Valuation,
    scope: Scope,
    start: Option<Date>,
    today: Date,
) -> sqlx::Result<Curve> {
    let points = history::snapshots(db, scope, start).await?;
    let now = Point {
        date: today,
        value: total.total_eur,
        is_complete: total.is_complete(),
    };
    Ok(build_curve(&points, Some(&now), start))
}

/// An asset, and what the active accounts hold of it, together.
#[derive(Debug, Clone)]
pub struct AssetHoldings {
    pub asset: Asset,
    pub holdings: Vec<Holding>,
    pub quantity: Decimal,
    pub average_cost: Option<Decimal>,
    pub value: Option<Decimal>,
    pub value_eur: Option<Decimal>,
    pub gain: Option<Gain>,
}

impl AssetHoldings {
    pub async fn load(db: &PgPool, asset: Asset) -> sqlx::Result<Self> {
        let holdings = holdings::of_asset(db, asset.id).await?;
        let rates = assets::latest_rates(db).await?.rates;
        let pairs: Vec<_> = holdings
            .iter()
            .map(|holding| (holding.quantity, holding.average_cost))
            .collect();
        let price = asset.last_price.filter(|_| !holdings.is_empty());
        // Rounded one by one, as on the page of each account.
        let values: Option<Vec<Decimal>> = pairs
            .iter()
            .map(|(quantity, _)| holding_value(*quantity, price))
            .collect();
        let values = values.filter(|_| price.is_some());
        let value: Option<Decimal> = values.as_ref().map(|values| values.iter().sum());
        let cost: Decimal = pairs.iter().map(|(q, cost)| cost_basis(*q, *cost)).sum();
        Ok(Self {
            quantity: pairs.iter().map(|(quantity, _)| *quantity).sum(),
            average_cost: mean_average_cost(&pairs),
            gain: value.map(|value| gain(value, cost)),
            value_eur: values.and_then(|values| {
                values
                    .into_iter()
                    .map(|value| convert_to_eur(value, &asset.currency, &rates))
                    .sum()
            }),
            value,
            holdings,
            asset,
        })
    }

    /// Curve of the price, in the currency of the asset.
    pub async fn price_curve(
        &self,
        db: &PgPool,
        start: Option<Date>,
        today: Date,
    ) -> sqlx::Result<Curve> {
        let points = history::prices(db, self.asset.id, start).await?;
        let now = self.asset.last_price.map(|price| point(today, price));
        Ok(build_curve(&points, now.as_ref(), start))
    }

    /// Curve of the value held, in euros.
    pub async fn value_curve(
        &self,
        db: &PgPool,
        start: Option<Date>,
        today: Date,
    ) -> sqlx::Result<Curve> {
        let points = history::held_values(db, self.asset.id, start).await?;
        let now = self.value_eur.map(|value| point(today, value));
        Ok(build_curve(&points, now.as_ref(), start))
    }
}
