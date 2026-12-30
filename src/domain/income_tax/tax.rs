//! The tax of a household, each step kept to be shown.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::{
    brackets::{FamilyQuotient, family_quotient, low_tax_relief},
    household::{FilerIncome, Household, capital_under_brackets, filer_income, total_deductions},
    parameters::IncomeTaxParameters,
    to_euro,
};

/// Exact amounts, except the taxable income.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncomeTax {
    pub year: i32,
    pub filers: Vec<FilerIncome>,
    pub rental_income: Decimal,
    /// Dividends and interest taxed with the brackets.
    pub capital_income: Decimal,
    pub total_income: Decimal,
    pub deductions: Decimal,
    /// Counted in `deductions`.
    pub capital_csg: Decimal,
    /// To the euro.
    pub taxable_income: Decimal,
    pub quotient: FamilyQuotient,
    pub low_tax_relief: Decimal,
    pub tax_after_relief: Decimal,
    /// Part of the reductions above the tax.
    pub lost_reductions: Decimal,
    pub tax_after_reductions: Decimal,
    /// On dividends and interest.
    pub flat_tax: Decimal,
    /// Before the collection thresholds.
    pub tax_after_credits: Decimal,
    /// Too small to be claimed.
    pub is_waived: bool,
    /// Negative: a refund.
    pub net_tax: Decimal,
    pub social_contributions: Decimal,
    pub total: Decimal,
    /// Positive: left to pay. Negative: a refund.
    pub balance: Decimal,
    /// Tax after relief on the taxable income. None without income.
    pub average_rate: Option<Decimal>,
}

impl IncomeTax {
    pub fn marginal_rate(&self) -> Decimal {
        self.quotient.marginal_rate
    }

    /// Compared with the first collection threshold.
    pub fn tax_before_credits(&self) -> Decimal {
        self.tax_after_reductions + self.flat_tax
    }

    pub fn rounded_net_tax(&self) -> Decimal {
        to_euro(self.net_tax)
    }

    pub fn rounded_total(&self) -> Decimal {
        to_euro(self.total)
    }

    pub fn rounded_balance(&self) -> Decimal {
        to_euro(self.balance)
    }
}

/// A small tax is not claimed; a refund is always paid. Also says if the tax was waived.
pub fn apply_collection_thresholds(
    before_credits: Decimal,
    after_credits: Decimal,
    parameters: &IncomeTaxParameters,
) -> (Decimal, bool) {
    if after_credits <= Decimal::ZERO {
        return (after_credits, false);
    }
    let is_waived = before_credits < parameters.collection_threshold_before_credits
        || after_credits < parameters.collection_threshold_after_credits;
    if is_waived {
        (Decimal::ZERO, true)
    } else {
        (after_credits, false)
    }
}

/// The flat tax comes after the relief and the reductions, which do not touch it. Credits and
/// collection thresholds apply to the sum.
pub fn compute_tax(household: &Household, parameters: &IncomeTaxParameters) -> IncomeTax {
    let adults = household.filers.count();
    let filers: Vec<_> = household
        .filers
        .iter()
        .map(|filer| filer_income(filer, parameters))
        .collect();
    let (capital_income, capital_csg, flat_tax) = if household.is_capital_under_brackets {
        let (income, csg) = capital_under_brackets(household, parameters);
        (income, csg, Decimal::ZERO)
    } else {
        let flat_tax = parameters.flat_tax_rate * household.capital();
        (Decimal::ZERO, Decimal::ZERO, flat_tax)
    };
    let total_income = filers.iter().map(|filer| filer.net).sum::<Decimal>()
        + household.rental_income
        + capital_income;
    let deductions = total_deductions(household) + capital_csg;
    let taxable_income = to_euro((total_income - deductions).max(Decimal::ZERO));

    let quotient = family_quotient(taxable_income, adults, household.children, parameters);
    let relief = low_tax_relief(quotient.gross_tax, adults, parameters);
    let tax_after_relief = quotient.gross_tax - relief;
    let tax_after_reductions = (tax_after_relief - household.reductions).max(Decimal::ZERO);
    let before_credits = tax_after_reductions + flat_tax;
    let tax_after_credits = before_credits - household.credits;
    let (net_tax, is_waived) =
        apply_collection_thresholds(before_credits, tax_after_credits, parameters);
    let total = net_tax + household.social_contributions;

    IncomeTax {
        year: parameters.year,
        filers,
        rental_income: household.rental_income,
        capital_income,
        total_income,
        deductions,
        capital_csg,
        taxable_income,
        quotient,
        low_tax_relief: relief,
        tax_after_relief,
        lost_reductions: (household.reductions - tax_after_relief).max(Decimal::ZERO),
        tax_after_reductions,
        flat_tax,
        tax_after_credits,
        is_waived,
        net_tax,
        social_contributions: household.social_contributions,
        total,
        balance: total - household.withheld_tax - household.capital_tax_withheld()
            + household.credit_advances,
        average_rate: tax_after_relief.checked_div(taxable_income),
    }
}
