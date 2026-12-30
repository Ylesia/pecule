//! Withholding rates of a couple: one for the household, or one each.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::{
    brackets::{low_tax_relief, quotient_by_shares},
    household::FilerIncome,
    parameters::IncomeTaxParameters,
    rental_income::RentalIncome,
    tax::IncomeTax,
    to_euro,
};
use crate::domain::{money::round, payments::TWELVE, rental::Letting};

/// A percentage with one decimal, as a fraction. Never negative.
pub fn round_rate(rate: Decimal) -> Decimal {
    round(rate.max(Decimal::ZERO), 3)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WithheldPartner {
    /// Before the work expenses.
    pub salary: Decimal,
    /// Salary, other income and furnished letting of this partner.
    pub reference: Decimal,
    /// None without own income.
    pub rate: Option<Decimal>,
}

/// The three rates (fractions), and what explains them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WithholdingRates {
    /// After relief, before reductions and credits, without the flat tax.
    pub tax: Decimal,
    /// Share of the income subject to withholding.
    pub factor: Decimal,
    /// Unfurnished letting: always at the household rate.
    pub common_income: Decimal,
    /// None without income.
    pub household_rate: Option<Decimal>,
    pub partners: [WithheldPartner; 2],
    /// Place of the partner with the lowest own income, computed first by the rule.
    pub lowest: usize,
    /// Taxable, with half of the common income and deductions.
    pub lowest_income: Decimal,
    pub lowest_shares: Decimal,
    pub lowest_tax: Decimal,
    pub lowest_factor: Decimal,
}

impl WithholdingRates {
    pub fn reference(&self) -> Decimal {
        self.partners.iter().map(|p| p.reference).sum::<Decimal>() + self.common_income
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("individual rates are for a couple")]
pub struct NotACouple;

fn factor(withheld: Decimal, capital: Decimal) -> Decimal {
    if capital.is_zero() {
        Decimal::ONE
    } else {
        withheld
            .checked_div(withheld + capital)
            .unwrap_or(Decimal::ONE)
    }
}

/// French tax code, articles 204 H and 204 M. `declared_by` is the partner who declares a
/// furnished letting; None: half each. An unfurnished one is a common income.
///
/// Deductions and deficits lower the tax, never the reference income. Dividends and interest
/// under the brackets are not subject to withholding: half each in the tax, then the factor
/// takes their share away.
pub fn withholding_rates(
    result: &IncomeTax,
    rental: Option<&RentalIncome>,
    declared_by: Option<usize>,
    parameters: &IncomeTaxParameters,
) -> Result<WithholdingRates, NotACouple> {
    let [first, second] = result.filers.as_slice() else {
        return Err(NotACouple);
    };
    let half = |amount: Decimal| amount / Decimal::TWO;
    let base = rental.map_or(Decimal::ZERO, |rental| rental.base);
    let deficit = rental.map_or(Decimal::ZERO, |rental| rental.deficit_on_income);
    let is_furnished = rental.is_some_and(|r| r.regime.letting() == Letting::Furnished);
    let (common_income, furnished) = match declared_by {
        _ if !is_furnished => (base, [Decimal::ZERO; 2]),
        None => (Decimal::ZERO, [half(base); 2]),
        Some(0) => (Decimal::ZERO, [base, Decimal::ZERO]),
        Some(_) => (Decimal::ZERO, [Decimal::ZERO, base]),
    };
    let nets = [first.net + furnished[0], second.net + furnished[1]];
    let references = [
        first.salary + first.other_income + furnished[0],
        second.salary + second.other_income + furnished[1],
    ];

    let tax = result.tax_after_relief;
    let household_factor = factor(nets[0] + nets[1] + common_income, result.capital_income);
    let reference = references[0] + references[1] + common_income;
    let household_rate = (tax * household_factor)
        .checked_div(reference)
        .map(round_rate);

    // First the partner with the lowest income: the same calculation for one adult, with half
    // of what belongs to the household.
    let (lowest, highest) = if nets[0] <= nets[1] { (0, 1) } else { (1, 0) };
    let lowest_net = nets[lowest] + half(common_income);
    let lowest_income = to_euro(
        (lowest_net + half(result.capital_income) - half(result.deductions + deficit))
            .max(Decimal::ZERO),
    );
    let quotient = quotient_by_shares(
        lowest_income,
        half(result.quotient.adult_shares),
        half(result.quotient.shares),
        parameters,
    );
    let lowest_tax = quotient.gross_tax - low_tax_relief(quotient.gross_tax, 1, parameters);
    let lowest_factor = factor(lowest_net, half(result.capital_income));
    let mut rates = [None, None];
    if !references[lowest].is_zero() {
        rates[lowest] = Some(round_rate(
            lowest_tax * lowest_factor / (references[lowest] + half(common_income)),
        ));
    }
    // The other one pays the rest, from the rates already rounded.
    if !references[highest].is_zero() {
        let already = rates[lowest].unwrap_or_default() * references[lowest]
            + household_rate.unwrap_or_default() * common_income;
        rates[highest] = Some(round_rate(
            (tax * household_factor - already) / references[highest],
        ));
    }

    let partner = |salary, place: usize| WithheldPartner {
        salary,
        reference: references[place],
        rate: rates[place],
    };
    Ok(WithholdingRates {
        tax,
        factor: household_factor,
        common_income,
        household_rate,
        partners: [partner(first.salary, 0), partner(second.salary, 1)],
        lowest,
        lowest_income,
        lowest_shares: quotient.shares,
        lowest_tax,
        lowest_factor,
    })
}

/// What a choice of rates takes over a year.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WithholdingChoice {
    /// On the salary of each partner; None without salary.
    pub monthly: [Option<Decimal>; 2],
    /// For the household, to the euro, with the instalments of the letting.
    pub total: Decimal,
    /// To the euro. Positive: left to pay. Negative: a refund.
    pub balance: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WithholdingComparison {
    /// To the euro, after reductions and credits, without the flat tax.
    pub net_tax: Decimal,
    pub individual: WithholdingChoice,
    pub same_rate: WithholdingChoice,
}

/// The balance is the difference of the amounts shown. It has neither the social contributions
/// of the letting nor the flat tax, which the bank keeps.
pub fn compare_withholding(rates: &WithholdingRates, result: &IncomeTax) -> WithholdingComparison {
    let net_tax = to_euro(result.net_tax - result.flat_tax);
    let household_rate = rates.household_rate.unwrap_or_default();
    let choice = |applied: [Decimal; 2]| {
        let own: Decimal = applied
            .iter()
            .zip(&rates.partners)
            .map(|(rate, partner)| rate * partner.reference)
            .sum();
        let total = to_euro(household_rate * rates.common_income + own);
        let monthly = |place: usize| {
            let salary = rates.partners[place].salary;
            (!salary.is_zero()).then(|| applied[place] * salary / TWELVE)
        };
        WithholdingChoice {
            monthly: [monthly(0), monthly(1)],
            total,
            balance: net_tax - total,
        }
    };
    let own_rate = |place: usize| rates.partners[place].rate.unwrap_or_default();
    WithholdingComparison {
        net_tax,
        individual: choice([own_rate(0), own_rate(1)]),
        same_rate: choice([household_rate; 2]),
    }
}

/// One person who files alone: a single rate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SingleWithholding {
    /// After relief, before reductions and credits, without the flat tax.
    pub tax: Decimal,
    /// Share of the income subject to withholding.
    pub factor: Decimal,
    /// Before the work expenses, with the letting.
    pub reference: Decimal,
    /// None without income.
    pub rate: Option<Decimal>,
    /// To the euro, after reductions and credits, without the flat tax.
    pub net_tax: Decimal,
    /// On the salary; None without salary.
    pub monthly: Option<Decimal>,
    /// To the euro, with the instalments of the letting.
    pub total: Decimal,
    /// To the euro. Positive: left to pay. Negative: a refund.
    pub balance: Decimal,
}

/// Same rules as the household rate of a couple.
pub fn single_withholding(result: &IncomeTax, rental: Option<&RentalIncome>) -> SingleWithholding {
    let sum = |amount: fn(&FilerIncome) -> Decimal| result.filers.iter().map(amount).sum();
    let salary: Decimal = sum(|filer| filer.salary);
    let other_income: Decimal = sum(|filer| filer.other_income);
    let net: Decimal = sum(|filer| filer.net);
    let base = rental.map_or(Decimal::ZERO, |rental| rental.base);
    let tax = result.tax_after_relief;
    let factor = factor(net + base, result.capital_income);
    let reference = salary + other_income + base;
    let rate = (tax * factor).checked_div(reference).map(round_rate);
    let applied = rate.unwrap_or_default();
    let net_tax = to_euro(result.net_tax - result.flat_tax);
    let total = to_euro(applied * reference);
    SingleWithholding {
        tax,
        factor,
        reference,
        rate,
        net_tax,
        monthly: (!salary.is_zero()).then(|| applied * salary / TWELVE),
        total,
        balance: net_tax - total,
    }
}
