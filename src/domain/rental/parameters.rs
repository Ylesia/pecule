use std::collections::BTreeMap;

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::RentalError;
use crate::domain::tax_parameters::{
    MissingParameters, Reader, TaxModule, TaxParameter, YearValues, covers,
};

/// Values of one year; rates are fractions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RentalParameters {
    pub year: i32,
    pub rental_income_social_rate: Decimal,
    pub furnished_social_rate: Decimal,
    pub micro_foncier_allowance: Decimal,
    pub micro_foncier_ceiling: Decimal,
    pub micro_bic_allowance: Decimal,
    pub micro_bic_ceiling: Decimal,
    pub rental_deficit_income_cap: Decimal,
    pub rental_deficit_carry_years: i32,
    pub furnished_deficit_carry_years: i32,
    pub foncier_flat_management_fee: Decimal,
    pub depreciation: DepreciationRules,
    /// Furnished rents above it: check the professional status. 0: no warning.
    pub lmp_revenue_threshold: Decimal,
    /// None: a sale cannot be computed with this year.
    pub property_gain: Option<PropertyGainRates>,
    pub energy_class: EnergyClassYears,
}

/// Limits on the depreciation of LMNP reel. The default has none, as before 2027: it is used
/// for the years without these values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DepreciationRules {
    /// Share of the base; 0: no limit.
    pub max_rate: Decimal,
    /// A year; 0: no limit.
    pub household_cap: Decimal,
    pub is_carry_allowed: bool,
    /// Last calendar year when the stock can be used; 0: no limit.
    pub stock_last_year: i32,
    pub cap_includes_furniture: bool,
}

impl Default for DepreciationRules {
    fn default() -> Self {
        Self {
            max_rate: Decimal::ZERO,
            household_cap: Decimal::ZERO,
            is_carry_allowed: true,
            stock_last_year: 0,
            cap_includes_furniture: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PropertyGainRates {
    pub income_tax_rate: Decimal,
    pub social_rate: Decimal,
    /// Shares of the purchase price.
    pub flat_purchase_costs: Decimal,
    pub flat_works: Decimal,
}

/// First calendar years of the restrictions; 0: none.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct EnergyClassYears {
    pub g_ban: i32,
    pub f_ban: i32,
    pub e_ban: i32,
    pub fg_rent_freeze: i32,
}

pub type ParametersByYear = BTreeMap<i32, RentalParameters>;

/// The year asked, or the last known year before it: future rules are unknown.
pub fn parameters_for_year(
    years: &ParametersByYear,
    year: i32,
) -> Result<&RentalParameters, RentalError> {
    years
        .range(..=year)
        .next_back()
        .map(|(_, parameters)| parameters)
        .ok_or(RentalError::NoParameters(year))
}

/// Years with rental parameters, latest first.
pub fn available_years(years: &BTreeMap<i32, YearValues>) -> Vec<i32> {
    years
        .iter()
        .rev()
        .filter(|(_, values)| covers(values, TaxModule::Rental))
        .map(|(year, _)| *year)
        .collect()
}

/// Parameters from `start`, which must exist, to `end`. A year that only holds values of other
/// modules is skipped; a year that is there but incomplete is refused.
pub fn load_years(
    years: &BTreeMap<i32, YearValues>,
    start: i32,
    end: i32,
) -> Result<ParametersByYear, MissingParameters> {
    let mut found = ParametersByYear::new();
    let first = years.get(&start).cloned().unwrap_or_default();
    found.insert(start, RentalParameters::from_values(start, &first)?);
    for (&year, values) in years
        .iter()
        .filter(|(year, _)| **year > start && **year <= end)
    {
        if covers(values, TaxModule::Rental) {
            found.insert(year, RentalParameters::from_values(year, values)?);
        }
    }
    Ok(found)
}

impl RentalParameters {
    pub fn from_values(year: i32, values: &YearValues) -> Result<Self, MissingParameters> {
        use TaxParameter as P;

        let mut reader = Reader::new(year, values);
        let neutral = DepreciationRules::default();
        let flag = |found: Option<Decimal>, default| found.map_or(default, |v| !v.is_zero());
        let depreciation = DepreciationRules {
            max_rate: reader
                .optional(P::LmnpDepreciationMaxRate)
                .unwrap_or(neutral.max_rate),
            household_cap: reader
                .optional(P::LmnpDepreciationHouseholdCap)
                .unwrap_or(neutral.household_cap),
            is_carry_allowed: flag(
                reader.optional(P::LmnpDepreciationCarryAllowed),
                neutral.is_carry_allowed,
            ),
            stock_last_year: reader
                .optional_count(P::LmnpDepreciationStockLastYear)
                .unwrap_or(neutral.stock_last_year),
            cap_includes_furniture: flag(
                reader.optional(P::LmnpDepreciationCapIncludesFurniture),
                neutral.cap_includes_furniture,
            ),
        };
        let property_gain = (|| {
            Some(PropertyGainRates {
                income_tax_rate: reader.optional(P::PropertyGainIncomeTaxRate)?,
                social_rate: reader.optional(P::PropertyGainSocialRate)?,
                flat_purchase_costs: reader.optional(P::PropertyGainFlatPurchaseCosts)?,
                flat_works: reader.optional(P::PropertyGainFlatWorks)?,
            })
        })();
        let energy_year = |parameter| reader.optional_count(parameter).unwrap_or(0);
        let energy_class = EnergyClassYears {
            g_ban: energy_year(P::EnergyClassGBanYear),
            f_ban: energy_year(P::EnergyClassFBanYear),
            e_ban: energy_year(P::EnergyClassEBanYear),
            fg_rent_freeze: energy_year(P::EnergyClassFgRentFreezeYear),
        };
        let parameters = Self {
            year,
            rental_income_social_rate: reader.required(P::RentalIncomeSocialRate),
            furnished_social_rate: reader.required(P::FurnishedSocialRate),
            micro_foncier_allowance: reader.required(P::MicroFoncierAllowance),
            micro_foncier_ceiling: reader.required(P::MicroFoncierCeiling),
            micro_bic_allowance: reader.required(P::MicroBicAllowance),
            micro_bic_ceiling: reader.required(P::MicroBicCeiling),
            rental_deficit_income_cap: reader.required(P::RentalDeficitIncomeCap),
            rental_deficit_carry_years: reader.required_count(P::RentalDeficitCarryYears),
            furnished_deficit_carry_years: reader.required_count(P::FurnishedDeficitCarryYears),
            foncier_flat_management_fee: reader.required(P::FoncierFlatManagementFee),
            depreciation,
            lmp_revenue_threshold: reader.optional(P::LmpRevenueThreshold).unwrap_or_default(),
            property_gain,
            energy_class,
        };
        reader.finish(parameters)
    }
}
