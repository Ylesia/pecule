//! Sale on 31 December of a year, its tax, and what the whole operation earned.

use std::collections::BTreeMap;

use jiff::civil::Date;
use rust_decimal::{Decimal, RoundingStrategy, dec};
use serde::{Deserialize, Serialize};

use super::{
    Letting, Regime, RentalError,
    depreciation::Depreciation,
    parameters::{DepreciationRules, ParametersByYear, PropertyGainRates, parameters_for_year},
    projection::{Assumptions, Financing, ProjectedYear, Property, RegimeYear, best_of},
    purchase::notary_fee,
    taxes::RentalTax,
};
use crate::domain::{
    dates::same_day_after_months,
    irr,
    legal_rules::{
        FLAT_WORKS_MIN_YEARS, SURTAX_BRACKETS, SurtaxBracket, holding_period_allowances,
    },
    money::to_cents,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaleRequest {
    /// Calendar year.
    pub year: i32,
    /// None: the value of the property after its growth.
    pub price: Option<Decimal>,
    /// Taken from the price.
    pub costs: Decimal,
}

/// 29 February gives 28 February in a year without one.
pub fn add_years(date: Date, count: i32) -> Date {
    same_day_after_months(date, count * 12)
}

/// The day of the sale is included, so the holding ends on the next 1 January.
pub fn holding_end(sale_year: i32) -> Date {
    i16::try_from(sale_year + 1)
        .ok()
        .and_then(|year| Date::new(year, 1, 1).ok())
        .unwrap_or(Date::MAX)
}

/// Whole years from `start` to `end`, that day excluded.
pub fn full_years(start: Date, end: Date) -> i32 {
    let years = i32::from(end.year()) - i32::from(start.year());
    let is_last_one_partial = add_years(start, years) > end;
    (years - i32::from(is_last_one_partial)).max(0)
}

/// Five years to the day are not enough.
pub fn is_over_five_years(start: Date, end: Date) -> bool {
    end > add_years(start, FLAT_WORKS_MIN_YEARS)
}

/// Extra tax on a large gain, after the allowance for the holding period.
pub fn property_gain_surtax(net_gain: Decimal) -> Decimal {
    let found = SURTAX_BRACKETS.iter().find(|bracket| {
        net_gain > bracket.above && bracket.up_to.is_none_or(|top| net_gain <= top)
    });
    let Some(SurtaxBracket {
        rate,
        up_to,
        smoothing,
        ..
    }) = found
    else {
        return Decimal::ZERO;
    };
    let relief = up_to
        .zip(*smoothing)
        .map_or(Decimal::ZERO, |(top, factor)| (top - net_gain) * factor);
    net_gain * rate - relief
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Basis {
    Actual,
    Flat,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AdjustedPrice {
    pub price: Decimal,
    pub costs: Decimal,
    pub costs_basis: Basis,
    pub works: Decimal,
    pub works_basis: Basis,
    /// Depreciation deducted from the rents, without the furniture.
    pub added_back: Decimal,
}

impl AdjustedPrice {
    pub fn total(&self) -> Decimal {
        self.price + self.costs + self.works - self.added_back
    }
}

/// Costs and works: the real ones or a flat share of the price, whichever is higher. The flat
/// works need more than five years. The real ones win a tie.
pub fn adjusted_purchase_price(
    price: Decimal,
    actual_costs: Option<Decimal>,
    actual_works: Decimal,
    is_over_five_years: bool,
    depreciation_added_back: Decimal,
    rates: &PropertyGainRates,
) -> AdjustedPrice {
    let flat_costs = price * rates.flat_purchase_costs;
    let (costs, costs_basis) = match actual_costs {
        Some(actual) if actual >= flat_costs => (actual, Basis::Actual),
        _ => (flat_costs, Basis::Flat),
    };
    let flat_works = if is_over_five_years {
        price * rates.flat_works
    } else {
        Decimal::ZERO
    };
    let (works, works_basis) = if flat_works > actual_works {
        (flat_works, Basis::Flat)
    } else {
        (actual_works, Basis::Actual)
    };
    AdjustedPrice {
        price,
        costs,
        costs_basis,
        works,
        works_basis,
        added_back: depreciation_added_back,
    }
}

/// Not rounded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PropertyGainTax {
    /// Before the allowances; 0 for a loss.
    pub gain: Decimal,
    /// Fractions.
    pub income_tax_allowance: Decimal,
    pub social_allowance: Decimal,
    pub income_tax: Decimal,
    pub social_contributions: Decimal,
    pub surtax: Decimal,
}

impl PropertyGainTax {
    pub fn income_tax_base(&self) -> Decimal {
        self.gain * (Decimal::ONE - self.income_tax_allowance)
    }

    pub fn social_base(&self) -> Decimal {
        self.gain * (Decimal::ONE - self.social_allowance)
    }

    pub fn total(&self) -> Decimal {
        self.income_tax + self.social_contributions + self.surtax
    }
}

/// A loss costs nothing and is not carried over.
pub fn property_gain_tax(
    gross_gain: Decimal,
    years_held: i32,
    rates: &PropertyGainRates,
) -> PropertyGainTax {
    let gain = gross_gain.max(Decimal::ZERO);
    let (income_tax_allowance, social_allowance) = holding_period_allowances(years_held);
    let base = gain * (Decimal::ONE - income_tax_allowance);
    PropertyGainTax {
        gain,
        income_tax_allowance,
        social_allowance,
        income_tax: base * rates.income_tax_rate,
        social_contributions: gain * (Decimal::ONE - social_allowance) * rates.social_rate,
        surtax: property_gain_surtax(base),
    }
}

/// Fraction of the capped depreciation of a year that is not furniture. Limits that include the
/// furniture reduce everything in proportion.
pub fn share_without_furniture(
    depreciation: &Depreciation,
    capped: Decimal,
    rules: &DepreciationRules,
) -> Decimal {
    if capped <= Decimal::ZERO {
        return Decimal::ZERO;
    }
    let furniture = if rules.cap_includes_furniture {
        let total = depreciation.total();
        if total > Decimal::ZERO {
            capped * depreciation.furniture / total
        } else {
            Decimal::ZERO
        }
    } else {
        depreciation.furniture
    };
    (capped - furniture) / capped
}

/// Depreciation of the year to add back at the sale, and what remains of the stock, both
/// without the furniture.
///
/// In proportion: what is used from the year is made like the year (`year_share`), what is used
/// from the stock is made like the stock. An expired stock is lost whole.
pub fn split_furniture(
    tax: &RentalTax,
    stock_before: Decimal,
    stock_without_furniture_before: Decimal,
    year_share: Decimal,
) -> (Decimal, Decimal) {
    let expired = tax.depreciation_stock_expired;
    let stock = stock_before - expired;
    let without_furniture = if expired > Decimal::ZERO {
        Decimal::ZERO
    } else {
        stock_without_furniture_before
    };
    let taken = tax.depreciation_used_from_stock;
    let taken_without_furniture = if stock > Decimal::ZERO {
        without_furniture * taken / stock
    } else {
        Decimal::ZERO
    };
    let added = tax.depreciation_stock - (stock - taken);
    (
        tax.depreciation_used_from_year * year_share + taken_without_furniture,
        without_furniture - taken_without_furniture + added * year_share,
    )
}

/// Yearly rate that makes the flows balance, as a fraction. The first flow is the money put in
/// (negative), then one a year. None when there is no such rate from -99 % to +1,000 %.
pub fn internal_rate_of_return(flows: &[Decimal]) -> Option<Decimal> {
    if flows.first().is_none_or(|first| *first >= Decimal::ZERO) {
        return None;
    }
    let dated: Vec<_> = flows
        .iter()
        .zip(0..)
        .map(|(amount, year)| (year * irr::DAYS_IN_YEAR, *amount))
        .collect();
    let rate = irr::yearly_rate(&dated, dec!(-0.99), dec!(10), dec!(0.0000001))?;
    // The reference rounds this one to the nearest even digit.
    Some(rate.round_dp_with_strategy(7, RoundingStrategy::MidpointNearestEven))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SaleInRegime {
    pub regime: Regime,
    pub purchase_price: AdjustedPrice,
    /// Negative for a loss.
    pub gross_gain: Decimal,
    pub tax: PropertyGainTax,
    pub total_tax: Decimal,
    pub remaining_capital: Decimal,
    /// After tax, from year 1 to the sale.
    pub total_cash_flow: Decimal,
    /// Cash flows and sale, minus what is owed and the tax on the gain.
    pub net_gain: Decimal,
    /// Money put in at the start.
    pub invested: Decimal,
    pub net_enrichment: Decimal,
    /// Fraction.
    pub irr: Option<Decimal>,
    /// The ceiling of the micro regime is respected every year until the sale.
    pub is_allowed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Sale {
    pub year: i32,
    /// Year of the projection.
    pub number: i32,
    pub purchase_date: Date,
    pub years_held: i32,
    pub is_over_five_years: bool,
    pub property_value: Decimal,
    pub price: Decimal,
    pub is_price_typed: bool,
    pub costs: Decimal,
    pub proceeds: Decimal,
    pub purchase_price: Decimal,
    pub was_main_home: bool,
    pub parameters_year: i32,
    /// The rates on property gains are not known for the year: no regime is computed.
    pub is_missing_parameters: bool,
    pub regimes: BTreeMap<Regime, SaleInRegime>,
    pub best: Option<Regime>,
}

/// By net gain.
pub fn best_regime_on_sale(regimes: &BTreeMap<Regime, SaleInRegime>) -> Option<Regime> {
    best_of(
        regimes
            .values()
            .map(|sale| (sale.regime, sale.is_allowed, sale.net_gain)),
    )
}

/// Real works that raise the purchase price. Works done before letting an owned property always
/// count. The others were already deducted from the rents in foncier reel, and not in the other
/// regimes (LMNP reel adds their depreciation back).
pub fn property_gain_works(assumptions: &Assumptions, regime: Regime) -> Decimal {
    let done = match &assumptions.property {
        Property::Purchase(_) => Decimal::ZERO,
        Property::Owned(owned) => owned.works_done,
    };
    if regime == Regime::FoncierReel {
        done
    } else {
        done + assumptions.works
    }
}

pub fn compute_sale(
    assumptions: &Assumptions,
    request: &SaleRequest,
    projection: &[ProjectedYear],
    financing: &BTreeMap<Letting, Financing>,
    parameters: &ParametersByYear,
    start_year: i32,
) -> Result<Sale, RentalError> {
    let out_of_range = RentalError::SaleOutOfRange(request.year);
    let position = projection
        .iter()
        .position(|year| year.calendar_year == request.year)
        .ok_or(out_of_range)?;
    let years = &projection[..=position];
    let sale_year = &projection[position];
    let year_parameters = parameters_for_year(parameters, request.year)?;
    let (purchase_date, purchase_price, actual_costs, was_main_home) = match &assumptions.property {
        Property::Purchase(purchase) => (
            holding_end(start_year - 1),
            purchase.price,
            Some(purchase.agency_fee + notary_fee(purchase.price, purchase.notary_rate)),
            false,
        ),
        Property::Owned(owned) => (
            owned
                .purchase_date
                .ok_or(RentalError::PurchaseDateMissing)?,
            owned.purchase_price,
            owned.actual_purchase_costs,
            owned.was_main_home,
        ),
    };
    let end = holding_end(request.year);
    let years_held = full_years(purchase_date, end);
    let is_over_five_years = is_over_five_years(purchase_date, end);
    let price = request.price.unwrap_or(sale_year.property_value);
    let proceeds = price - request.costs;

    let mut regimes = BTreeMap::new();
    if let Some(rates) = &year_parameters.property_gain {
        for regime in Regime::ALL {
            let lines: Vec<&RegimeYear> = years
                .iter()
                .filter_map(|year| year.regimes.get(&regime))
                .collect();
            let (Some(last), Some(financing)) = (lines.last(), financing.get(&regime.letting()))
            else {
                continue;
            };
            let added_back = if regime == Regime::LmnpReel {
                lines.iter().map(|line| line.depreciation_to_add_back).sum()
            } else {
                Decimal::ZERO
            };
            let adjusted = adjusted_purchase_price(
                purchase_price,
                actual_costs,
                property_gain_works(assumptions, regime),
                is_over_five_years,
                added_back,
                rates,
            );
            let gross_gain = proceeds - adjusted.total();
            let tax = property_gain_tax(gross_gain, years_held, rates);
            let total_tax = to_cents(tax.total());
            let from_sale = proceeds - last.remaining_capital - total_tax;
            let cash_flows: Vec<_> = lines
                .iter()
                .map(|line| line.yearly_cash_flow_after_tax)
                .collect();
            let total_cash_flow: Decimal = cash_flows.iter().sum();
            let gain = total_cash_flow + from_sale;
            let invested = financing.total_cost - financing.capital;
            let mut flows = vec![-invested];
            flows.extend(cash_flows);
            if let Some(last_flow) = flows.last_mut() {
                *last_flow += from_sale;
            }
            regimes.insert(
                regime,
                SaleInRegime {
                    regime,
                    purchase_price: adjusted,
                    gross_gain: to_cents(gross_gain),
                    tax,
                    total_tax,
                    remaining_capital: last.remaining_capital,
                    total_cash_flow,
                    net_gain: to_cents(gain),
                    invested,
                    net_enrichment: to_cents(gain - invested),
                    irr: internal_rate_of_return(&flows),
                    is_allowed: lines.iter().all(|line| line.is_allowed()),
                },
            );
        }
    }
    Ok(Sale {
        year: request.year,
        number: sale_year.number,
        purchase_date,
        years_held,
        is_over_five_years,
        property_value: sale_year.property_value,
        price,
        is_price_typed: request.price.is_some(),
        costs: request.costs,
        proceeds,
        purchase_price,
        was_main_home,
        parameters_year: year_parameters.year,
        is_missing_parameters: year_parameters.property_gain.is_none(),
        best: best_regime_on_sale(&regimes),
        regimes,
    })
}
