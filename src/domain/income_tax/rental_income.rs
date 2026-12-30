//! What a letting adds to the income tax. The rules are those of the rental calculator.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::{
    benefits::{Benefits, tax_with_benefits},
    household::Household,
    parameters::IncomeTaxParameters,
    tax::IncomeTax,
    to_euro,
};
use crate::domain::rental::{
    Letting, Regime,
    parameters::RentalParameters,
    taxes::{
        FoncierReelYear, LmnpCarry, LmnpReelYear, foncier_reel_tax, lmnp_reel_tax, micro_bic_tax,
        micro_foncier_tax,
    },
};

/// One letting, one year.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RentalIncome {
    pub regime: Regime,
    /// Taxable, never negative.
    pub base: Decimal,
    /// Deficit taken from the other income, never negative.
    pub deficit_on_income: Decimal,
    pub social_contributions: Decimal,
    /// Micro regimes and saved projections.
    pub revenue: Decimal,
    /// Typed deficit above the yearly limit.
    pub deficit_carried: Decimal,
    /// Ceiling of the micro regime, when exceeded.
    pub exceeded_ceiling: Option<Decimal>,
}

impl RentalIncome {
    /// To add to the income of the household. Negative for a deficit.
    pub fn taxable(&self) -> Decimal {
        self.base - self.deficit_on_income
    }
}

/// Typed by hand. A profit and a deficit of foncier reel are not typed the same way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case", tag = "regime")]
pub enum TypedRental {
    MicroFoncier {
        revenue: Decimal,
    },
    MicroBic {
        revenue: Decimal,
        recharged_costs: Decimal,
    },
    FoncierProfit {
        result: Decimal,
    },
    /// Positive amount, without the interest of the loan.
    FoncierDeficit {
        deficit: Decimal,
    },
    /// After depreciation; a loss counts as 0.
    LmnpReel {
        result: Decimal,
    },
}

/// Only the base, the deficit and the social contributions are used: the income tax depends on
/// the whole household, so the marginal rate given to the rental rules is 0.
pub fn typed_rental_income(typed: TypedRental, parameters: &RentalParameters) -> RentalIncome {
    let no_rate = Decimal::ZERO;
    let foncier_reel = |rents, other_costs| {
        let year = FoncierReelYear {
            rents,
            loan_costs: Decimal::ZERO,
            other_costs,
            marginal_rate: no_rate,
            year: 1,
        };
        foncier_reel_tax(&year, parameters, Vec::new()).0
    };
    let (regime, revenue, tax) = match typed {
        TypedRental::MicroFoncier { revenue } => (
            Regime::MicroFoncier,
            revenue,
            micro_foncier_tax(revenue, no_rate, parameters),
        ),
        TypedRental::MicroBic {
            revenue,
            recharged_costs,
        } => {
            let revenue = revenue + recharged_costs;
            (
                Regime::MicroBic,
                revenue,
                micro_bic_tax(revenue, no_rate, parameters),
            )
        }
        TypedRental::FoncierProfit { result } => (
            Regime::FoncierReel,
            Decimal::ZERO,
            foncier_reel(result, Decimal::ZERO),
        ),
        TypedRental::FoncierDeficit { deficit } => (
            Regime::FoncierReel,
            Decimal::ZERO,
            foncier_reel(Decimal::ZERO, deficit),
        ),
        TypedRental::LmnpReel { result } => {
            let year = LmnpReelYear {
                revenue: result.max(Decimal::ZERO),
                costs: Decimal::ZERO,
                depreciation: Decimal::ZERO,
                depreciation_computed: Decimal::ZERO,
                marginal_rate: no_rate,
                year: 1,
                calendar_year: None,
            };
            let (tax, _) = lmnp_reel_tax(&year, parameters, LmnpCarry::default());
            (Regime::LmnpReel, Decimal::ZERO, tax)
        }
    };
    RentalIncome {
        regime,
        base: tax.base,
        deficit_on_income: tax.deficit_on_income,
        social_contributions: tax.social_contributions,
        revenue,
        deficit_carried: tax.deficit_carried,
        exceeded_ceiling: tax.exceeded_ceiling,
    }
}

/// From a year of a saved projection, with the social contributions of the year.
pub fn imported_rental_income(
    regime: Regime,
    revenue: Decimal,
    base: Decimal,
    deficit_on_income: Decimal,
    parameters: &RentalParameters,
) -> RentalIncome {
    let social_rate = match regime.letting() {
        Letting::Unfurnished => parameters.rental_income_social_rate,
        Letting::Furnished => parameters.furnished_social_rate,
    };
    let ceiling = match regime {
        Regime::MicroFoncier => Some(parameters.micro_foncier_ceiling),
        Regime::MicroBic => Some(parameters.micro_bic_ceiling),
        Regime::FoncierReel | Regime::LmnpReel => None,
    };
    RentalIncome {
        regime,
        base,
        deficit_on_income,
        social_contributions: base * social_rate,
        revenue,
        deficit_carried: Decimal::ZERO,
        exceeded_ceiling: ceiling.filter(|ceiling| revenue > *ceiling),
    }
}

pub fn add_rental(household: &Household, rental: &RentalIncome) -> Household {
    Household {
        rental_income: household.rental_income + rental.taxable(),
        social_contributions: household.social_contributions + rental.social_contributions,
        ..household.clone()
    }
}

/// Difference between the amounts shown with and without the letting. Negative: it lowers the
/// tax.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RentalCost {
    pub income_tax: Decimal,
    pub social_contributions: Decimal,
    pub total: Decimal,
}

/// `household` is without the letting and before the benefits; `with` is the result with it.
pub fn rental_cost(
    household: &Household,
    benefits: &Benefits,
    with: &IncomeTax,
    parameters: &IncomeTaxParameters,
) -> RentalCost {
    let without = tax_with_benefits(household, benefits, parameters);
    RentalCost {
        income_tax: with.rounded_net_tax() - without.rounded_net_tax(),
        social_contributions: to_euro(with.social_contributions)
            - to_euro(without.social_contributions),
        total: with.rounded_total() - without.rounded_total(),
    }
}
