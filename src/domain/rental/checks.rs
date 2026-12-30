//! Warnings about the rules. They change no amount.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::{
    Regime, RentalError,
    parameters::{ParametersByYear, RentalParameters, parameters_for_year},
    projection::ProjectedYear,
};
use crate::domain::money::to_cents;

/// First calendar year when the furnished rents exceed the threshold of the professional
/// status, with that threshold.
pub fn lmp_warning(
    projection: &[ProjectedYear],
    parameters: &ParametersByYear,
) -> Result<Option<(i32, Decimal)>, RentalError> {
    for year in projection {
        let threshold = parameters_for_year(parameters, year.calendar_year)?.lmp_revenue_threshold;
        let exceeds = year
            .regimes
            .get(&Regime::MicroBic)
            .is_some_and(|result| result.rents > threshold);
        if threshold > Decimal::ZERO && exceeds {
            return Ok(Some((year.calendar_year, threshold)));
        }
    }
    Ok(None)
}

/// Rent without charges, compared with the highest one allowed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RentControl {
    /// A month.
    pub rent: Decimal,
    /// In square metres.
    pub floor_area: Decimal,
    /// Per square metre and month.
    pub reference_rent: Decimal,
    pub cap: Decimal,
}

impl RentControl {
    pub fn excess(&self) -> Decimal {
        (self.rent - self.cap).max(Decimal::ZERO)
    }

    pub fn is_compliant(&self) -> bool {
        self.excess().is_zero()
    }
}

pub fn rent_control_cap(floor_area: Decimal, reference_rent: Decimal) -> Decimal {
    to_cents(floor_area * reference_rent)
}

/// None when the area or the reference rent is not typed.
pub fn rent_control_check(
    rent: Decimal,
    floor_area: Option<Decimal>,
    reference_rent: Option<Decimal>,
) -> Option<RentControl> {
    let floor_area = floor_area.filter(|area| !area.is_zero())?;
    let reference_rent = reference_rent.filter(|reference| !reference.is_zero())?;
    Some(RentControl {
        rent,
        floor_area,
        reference_rent,
        cap: rent_control_cap(floor_area, reference_rent),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EnergyClass {
    A,
    B,
    C,
    D,
    E,
    F,
    G,
}

/// What the class allows in a calendar year.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EnergyClassStatus {
    pub year: i32,
    /// 0: never.
    pub ban_year: i32,
    /// 0: never.
    pub rent_freeze_year: i32,
}

impl EnergyClassStatus {
    pub fn is_banned(&self) -> bool {
        (1..=self.year).contains(&self.ban_year)
    }

    pub fn is_rent_frozen(&self) -> bool {
        (1..=self.year).contains(&self.rent_freeze_year)
    }
}

/// An unknown class has no restriction.
pub fn energy_class_status(
    class: Option<EnergyClass>,
    year: i32,
    parameters: &RentalParameters,
) -> EnergyClassStatus {
    let years = &parameters.energy_class;
    let (ban_year, rent_freeze_year) = match class {
        Some(EnergyClass::G) => (years.g_ban, years.fg_rent_freeze),
        Some(EnergyClass::F) => (years.f_ban, years.fg_rent_freeze),
        Some(EnergyClass::E) => (years.e_ban, 0),
        _ => (0, 0),
    };
    EnergyClassStatus {
        year,
        ban_year,
        rent_freeze_year,
    }
}

/// Each year with its own parameters.
pub fn energy_class_calendar(
    class: Option<EnergyClass>,
    years: &[i32],
    parameters: &ParametersByYear,
) -> Result<Vec<EnergyClassStatus>, RentalError> {
    years
        .iter()
        .map(|&year| {
            Ok(energy_class_status(
                class,
                year,
                parameters_for_year(parameters, year)?,
            ))
        })
        .collect()
}
