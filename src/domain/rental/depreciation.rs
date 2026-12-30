//! Yearly loss of value deducted from furnished rents (LMNP reel): full years, straight line.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::parameters::DepreciationRules;

/// A part of the building with its own duration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Component {
    /// Of the building.
    pub share: Decimal,
    pub years: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Depreciation {
    pub building: Decimal,
    pub furniture: Decimal,
    pub works: Decimal,
}

impl Depreciation {
    pub fn total(&self) -> Decimal {
        self.building + self.furniture + self.works
    }
}

pub fn straight_line(base: Decimal, years: i32, year: i32) -> Decimal {
    if years > 0 && year <= years {
        base / Decimal::from(years)
    } else {
        Decimal::ZERO
    }
}

/// Each component stops at the end of its own duration.
pub fn component_depreciation(base: Decimal, components: &[Component], year: i32) -> Decimal {
    components
        .iter()
        .map(|component| straight_line(base * component.share, component.years, year))
        .sum()
}

/// What is depreciated and over how long.
#[derive(Debug, Clone, Deserialize)]
pub struct DepreciationPlan {
    /// Building without its land.
    pub building_base: Decimal,
    pub furniture: Decimal,
    pub works: Decimal,
    pub building_years: i32,
    pub furniture_years: i32,
    pub works_years: i32,
    /// Replace `building_years`.
    pub components: Option<Vec<Component>>,
}

pub fn yearly_depreciation(plan: &DepreciationPlan, year: i32) -> Depreciation {
    Depreciation {
        building: match &plan.components {
            Some(components) => component_depreciation(plan.building_base, components, year),
            None => straight_line(plan.building_base, plan.building_years, year),
        },
        furniture: straight_line(plan.furniture, plan.furniture_years, year),
        works: straight_line(plan.works, plan.works_years, year),
    }
}

/// Depreciation of the year within the limits of the law. The base is the building without its
/// land, plus the works; the furniture is outside the limits unless the rules say otherwise.
pub fn capped_depreciation(
    depreciation: &Depreciation,
    building_and_works_base: Decimal,
    furniture_base: Decimal,
    rules: &DepreciationRules,
) -> Decimal {
    let (limited, free, base) = if rules.cap_includes_furniture {
        (
            depreciation.total(),
            Decimal::ZERO,
            building_and_works_base + furniture_base,
        )
    } else {
        (
            depreciation.building + depreciation.works,
            depreciation.furniture,
            building_and_works_base,
        )
    };
    let by_rate = (rules.max_rate > Decimal::ZERO).then(|| rules.max_rate * base);
    let by_household = (rules.household_cap > Decimal::ZERO).then_some(rules.household_cap);
    [by_rate, by_household]
        .into_iter()
        .flatten()
        .fold(limited, Decimal::min)
        + free
}

/// The land loses no value.
pub fn building_base(
    price: Decimal,
    agency_fee: Decimal,
    notary_fee: Decimal,
    land_share: Decimal,
) -> Decimal {
    (price + agency_fee + notary_fee) * (Decimal::ONE - land_share)
}
