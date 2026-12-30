use std::collections::BTreeMap;

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::tax_parameters::{
    MissingParameters, Reader, TaxModule, TaxParameter, YearValues, covers,
};

/// Rates are fractions. An absent value only stops the section that needs it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LoanParameters {
    pub year: i32,
    pub debt_ratio_max: Option<Decimal>,
    /// In months.
    pub mortgage_duration_max: Option<i32>,
    pub mortgage_early_fee_months: Option<i32>,
    pub mortgage_early_fee_rate: Option<Decimal>,
    pub consumer_early_fee_threshold: Option<Decimal>,
    pub consumer_early_fee_rate: Option<Decimal>,
    pub consumer_early_fee_rate_short: Option<Decimal>,
}

impl LoanParameters {
    /// Values of the current year, or of the last known year before it. Two years are never
    /// mixed.
    pub fn in_force(years: &BTreeMap<i32, YearValues>, current_year: i32) -> Self {
        let latest = years
            .range(..=current_year)
            .rfind(|(_, values)| covers(values, TaxModule::Loan));
        let Some((&year, values)) = latest else {
            return Self {
                year: current_year,
                ..Self::default()
            };
        };
        let reader = Reader::new(year, values);
        Self {
            year,
            debt_ratio_max: reader.optional(TaxParameter::LoanDebtRatioMax),
            mortgage_duration_max: reader.optional_count(TaxParameter::MortgageDurationMax),
            mortgage_early_fee_months: reader.optional_count(TaxParameter::MortgageEarlyFeeMonths),
            mortgage_early_fee_rate: reader.optional(TaxParameter::MortgageEarlyFeeRate),
            consumer_early_fee_threshold: reader.optional(TaxParameter::ConsumerEarlyFeeThreshold),
            consumer_early_fee_rate: reader.optional(TaxParameter::ConsumerEarlyFeeRate),
            consumer_early_fee_rate_short: reader.optional(TaxParameter::ConsumerEarlyFeeRateShort),
        }
    }

    /// For a section that needs `needed`: names the absent ones.
    pub(super) fn missing(&self, needed: &[(TaxParameter, bool)]) -> MissingParameters {
        MissingParameters {
            year: self.year,
            missing: needed
                .iter()
                .filter(|(_, is_known)| !is_known)
                .map(|(parameter, _)| *parameter)
                .collect(),
        }
    }
}
