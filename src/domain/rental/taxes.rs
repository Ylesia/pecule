//! Tax of a year in each regime.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::parameters::RentalParameters;

/// A deficit that can still be used, born in year `origin` of the projection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CarryOver {
    pub origin: i32,
    pub amount: Decimal,
}

fn sum(carry_overs: &[CarryOver]) -> Decimal {
    carry_overs.iter().map(|carry_over| carry_over.amount).sum()
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RentalTax {
    /// Taxable income, never negative.
    pub base: Decimal,
    pub income_tax: Decimal,
    pub social_contributions: Decimal,
    /// Income tax saved on the other income, never negative.
    pub tax_saving: Decimal,
    /// Deficit taken from the other income.
    pub deficit_on_income: Decimal,
    /// Still to use after the year.
    pub deficit_carried: Decimal,
    /// Lost this year: too old.
    pub deficit_expired: Decimal,
    /// From the year and from the stock.
    pub depreciation_used: Decimal,
    /// After the year.
    pub depreciation_stock: Decimal,
    /// Before the limits.
    pub depreciation_computed: Decimal,
    /// Within the limits.
    pub depreciation_capped: Decimal,
    /// Not carried, or expired with the stock.
    pub depreciation_lost: Decimal,
    pub depreciation_used_from_year: Decimal,
    pub depreciation_used_from_stock: Decimal,
    pub depreciation_stock_expired: Decimal,
    /// Ceiling of a micro regime that the rents exceed: the regime is not allowed.
    pub exceeded_ceiling: Option<Decimal>,
}

impl RentalTax {
    /// Can be negative: the saving on the other income.
    pub fn total(&self) -> Decimal {
        self.income_tax + self.social_contributions - self.tax_saving
    }

    /// Part of the year above the limits: never deducted.
    pub fn depreciation_above_cap(&self) -> Decimal {
        self.depreciation_computed - self.depreciation_capped
    }
}

fn micro_tax(
    revenue: Decimal,
    allowance: Decimal,
    ceiling: Decimal,
    marginal_rate: Decimal,
    social_rate: Decimal,
) -> RentalTax {
    let base = revenue * (Decimal::ONE - allowance);
    RentalTax {
        base,
        income_tax: base * marginal_rate,
        social_contributions: base * social_rate,
        exceeded_ceiling: (revenue > ceiling).then_some(ceiling),
        ..RentalTax::default()
    }
}

pub fn micro_foncier_tax(
    revenue: Decimal,
    marginal_rate: Decimal,
    parameters: &RentalParameters,
) -> RentalTax {
    micro_tax(
        revenue,
        parameters.micro_foncier_allowance,
        parameters.micro_foncier_ceiling,
        marginal_rate,
        parameters.rental_income_social_rate,
    )
}

pub fn micro_bic_tax(
    revenue: Decimal,
    marginal_rate: Decimal,
    parameters: &RentalParameters,
) -> RentalTax {
    micro_tax(
        revenue,
        parameters.micro_bic_allowance,
        parameters.micro_bic_ceiling,
        marginal_rate,
        parameters.furnished_social_rate,
    )
}

/// Drops the carry-overs that are too old: born in year a, they serve until a + `carry_years`.
/// Also gives the amount lost.
pub fn valid_carry_overs(
    carry_overs: Vec<CarryOver>,
    year: i32,
    carry_years: i32,
) -> (Vec<CarryOver>, Decimal) {
    let (valid, expired): (Vec<_>, Vec<_>) = carry_overs
        .into_iter()
        .partition(|carry_over| year - carry_over.origin <= carry_years);
    let lost = sum(&expired);
    (valid, lost)
}

/// Takes the carry-overs from a positive result, oldest first. Gives what is left of both.
pub fn use_carry_overs(
    mut result: Decimal,
    mut carry_overs: Vec<CarryOver>,
) -> (Decimal, Vec<CarryOver>) {
    carry_overs.sort_by_key(|carry_over| carry_over.origin);
    for carry_over in &mut carry_overs {
        let taken = result.min(carry_over.amount);
        result -= taken;
        carry_over.amount -= taken;
    }
    carry_overs.retain(|carry_over| carry_over.amount > Decimal::ZERO);
    (result, carry_overs)
}

/// Year of a real regime.
#[derive(Debug, Clone, Deserialize)]
pub struct FoncierReelYear {
    pub rents: Decimal,
    /// Interest, insurance and fees of the loan.
    pub loan_costs: Decimal,
    /// Everything else, works included.
    pub other_costs: Decimal,
    pub marginal_rate: Decimal,
    /// Year of the projection.
    pub year: i32,
}

/// Unfurnished, real costs. Also gives the deficits to pass on to the next year.
///
/// In a deficit, the part due to the loan can only be carried over; the rest comes off the
/// other income up to a limit, and beyond it is carried over too.
pub fn foncier_reel_tax(
    inputs: &FoncierReelYear,
    parameters: &RentalParameters,
    carry_overs: Vec<CarryOver>,
) -> (RentalTax, Vec<CarryOver>) {
    let (mut carry_overs, expired) = valid_carry_overs(
        carry_overs,
        inputs.year,
        parameters.rental_deficit_carry_years,
    );
    let result = inputs.rents - inputs.loan_costs - inputs.other_costs;
    let mut tax = if result >= Decimal::ZERO {
        let (base, left) = use_carry_overs(result, carry_overs);
        carry_overs = left;
        RentalTax {
            base,
            income_tax: base * inputs.marginal_rate,
            social_contributions: base * parameters.rental_income_social_rate,
            ..RentalTax::default()
        }
    } else {
        let deficit = -result;
        let from_loan = (inputs.loan_costs - inputs.rents).max(Decimal::ZERO);
        let on_income = (deficit - from_loan).min(parameters.rental_deficit_income_cap);
        if deficit > on_income {
            carry_overs.push(CarryOver {
                origin: inputs.year,
                amount: deficit - on_income,
            });
        }
        RentalTax {
            tax_saving: on_income * inputs.marginal_rate,
            deficit_on_income: on_income,
            ..RentalTax::default()
        }
    };
    tax.deficit_carried = sum(&carry_overs);
    tax.deficit_expired = expired;
    (tax, carry_overs)
}

#[derive(Debug, Clone, Deserialize)]
pub struct LmnpReelYear {
    pub revenue: Decimal,
    /// Running costs, accountant, interest, insurance and fees of the loan.
    pub costs: Decimal,
    /// Within the limits, see `capped_depreciation`.
    pub depreciation: Decimal,
    /// Before the limits, to show it.
    pub depreciation_computed: Decimal,
    pub marginal_rate: Decimal,
    /// Year of the projection.
    pub year: i32,
    /// For the last year when the stock can be used.
    pub calendar_year: Option<i32>,
}

/// What LMNP reel passes on to the next year.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LmnpCarry {
    pub deficits: Vec<CarryOver>,
    pub depreciation_stock: Decimal,
}

/// Furnished, real costs, not professional.
///
/// A positive result is reduced by the older deficits, then the depreciation of the year, then
/// the stock. Depreciation never makes a deficit: what is not used joins the stock when the
/// rules allow it, and is lost otherwise.
pub fn lmnp_reel_tax(
    inputs: &LmnpReelYear,
    parameters: &RentalParameters,
    carry: LmnpCarry,
) -> (RentalTax, LmnpCarry) {
    let rules = &parameters.depreciation;
    let (mut deficits, deficit_expired) = valid_carry_overs(
        carry.deficits,
        inputs.year,
        parameters.furnished_deficit_carry_years,
    );
    let is_stock_expired = rules.stock_last_year != 0
        && inputs
            .calendar_year
            .is_some_and(|year| year > rules.stock_last_year);
    let (mut stock, stock_expired) = if is_stock_expired {
        (Decimal::ZERO, carry.depreciation_stock)
    } else {
        (carry.depreciation_stock, Decimal::ZERO)
    };
    let mut lost = stock_expired;
    let result = inputs.revenue - inputs.costs;
    let taxable = if result < Decimal::ZERO {
        deficits.push(CarryOver {
            origin: inputs.year,
            amount: -result,
        });
        Decimal::ZERO
    } else {
        let (left, unused) = use_carry_overs(result, deficits);
        deficits = unused;
        left
    };
    let from_year = taxable.min(inputs.depreciation);
    let from_stock = (taxable - from_year).min(stock);
    let used = from_year + from_stock;
    let base = taxable - used;
    stock -= from_stock;
    let unused = inputs.depreciation - from_year;
    if rules.is_carry_allowed {
        stock += unused;
    } else {
        lost += unused;
    }
    let tax = RentalTax {
        base,
        income_tax: base * inputs.marginal_rate,
        social_contributions: base * parameters.furnished_social_rate,
        deficit_carried: sum(&deficits),
        deficit_expired,
        depreciation_used: used,
        depreciation_stock: stock,
        depreciation_computed: inputs.depreciation_computed,
        depreciation_capped: inputs.depreciation,
        depreciation_lost: lost,
        depreciation_used_from_year: from_year,
        depreciation_used_from_stock: from_stock,
        depreciation_stock_expired: stock_expired,
        ..RentalTax::default()
    };
    (
        tax,
        LmnpCarry {
            deficits,
            depreciation_stock: stock,
        },
    )
}
