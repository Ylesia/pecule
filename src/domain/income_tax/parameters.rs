use std::collections::BTreeMap;

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::{
    legal_rules::INCOME_TAX_BRACKETS,
    tax_parameters::{MissingParameters, Reader, TaxParameter, YearValues},
};

/// Income above `above` for one household share is taxed at `rate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bracket {
    pub above: Decimal,
    pub rate: Decimal,
}

/// Values for the income earned in `year`; rates are fractions. The meaning of each one is the
/// label of its key in `docs/glossary.md`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncomeTaxParameters {
    pub year: i32,
    /// From the lowest to the highest.
    pub brackets: Vec<Bracket>,
    pub family_quotient_half_share_cap: Decimal,
    pub low_tax_relief_single: Decimal,
    pub low_tax_relief_couple: Decimal,
    pub low_tax_relief_rate: Decimal,
    pub collection_threshold_before_credits: Decimal,
    pub collection_threshold_after_credits: Decimal,
    pub work_expenses_rate: Decimal,
    pub work_expenses_min: Decimal,
    pub work_expenses_max: Decimal,
    pub overtime_exemption_cap: Decimal,
    pub adult_child_support_max: Decimal,
    pub per_deduction_floor: Decimal,
    pub per_deduction_cap: Decimal,
    pub per_salary_rate: Decimal,
    pub home_help_rate: Decimal,
    pub home_help_cap: Decimal,
    pub home_help_increase_per_person: Decimal,
    pub home_help_cap_max: Decimal,
    pub home_help_cap_first_year: Decimal,
    pub home_help_cap_max_first_year: Decimal,
    pub childcare_rate: Decimal,
    pub childcare_cap: Decimal,
    pub donations_rate: Decimal,
    pub donations_income_limit: Decimal,
    pub aid_donations_rate: Decimal,
    pub aid_donations_cap: Decimal,
    pub union_dues_rate: Decimal,
    pub union_dues_salary_limit: Decimal,
    pub tax_breaks_overall_cap: Decimal,
    pub flat_tax_rate: Decimal,
    pub dividend_allowance: Decimal,
    pub capital_deductible_csg: Decimal,
}

impl IncomeTaxParameters {
    /// All of them are needed: another year is never used instead, the brackets change yearly.
    pub fn from_values(year: i32, values: &YearValues) -> Result<Self, MissingParameters> {
        let mut reader = Reader::new(year, values);
        let parameters = Self {
            year,
            brackets: INCOME_TAX_BRACKETS
                .iter()
                .map(|(threshold, rate)| Bracket {
                    above: reader.required(*threshold),
                    rate: *rate,
                })
                .collect(),
            family_quotient_half_share_cap: reader
                .required(TaxParameter::FamilyQuotientHalfShareCap),
            low_tax_relief_single: reader.required(TaxParameter::LowTaxReliefSingle),
            low_tax_relief_couple: reader.required(TaxParameter::LowTaxReliefCouple),
            low_tax_relief_rate: reader.required(TaxParameter::LowTaxReliefRate),
            collection_threshold_before_credits: reader
                .required(TaxParameter::CollectionThresholdBeforeCredits),
            collection_threshold_after_credits: reader
                .required(TaxParameter::CollectionThresholdAfterCredits),
            work_expenses_rate: reader.required(TaxParameter::WorkExpensesRate),
            work_expenses_min: reader.required(TaxParameter::WorkExpensesMin),
            work_expenses_max: reader.required(TaxParameter::WorkExpensesMax),
            overtime_exemption_cap: reader.required(TaxParameter::OvertimeExemptionCap),
            adult_child_support_max: reader.required(TaxParameter::AdultChildSupportMax),
            per_deduction_floor: reader.required(TaxParameter::PerDeductionFloor),
            per_deduction_cap: reader.required(TaxParameter::PerDeductionCap),
            per_salary_rate: reader.required(TaxParameter::PerSalaryRate),
            home_help_rate: reader.required(TaxParameter::HomeHelpRate),
            home_help_cap: reader.required(TaxParameter::HomeHelpCap),
            home_help_increase_per_person: reader.required(TaxParameter::HomeHelpIncreasePerPerson),
            home_help_cap_max: reader.required(TaxParameter::HomeHelpCapMax),
            home_help_cap_first_year: reader.required(TaxParameter::HomeHelpCapFirstYear),
            home_help_cap_max_first_year: reader.required(TaxParameter::HomeHelpCapMaxFirstYear),
            childcare_rate: reader.required(TaxParameter::ChildcareRate),
            childcare_cap: reader.required(TaxParameter::ChildcareCap),
            donations_rate: reader.required(TaxParameter::DonationsRate),
            donations_income_limit: reader.required(TaxParameter::DonationsIncomeLimit),
            aid_donations_rate: reader.required(TaxParameter::AidDonationsRate),
            aid_donations_cap: reader.required(TaxParameter::AidDonationsCap),
            union_dues_rate: reader.required(TaxParameter::UnionDuesRate),
            union_dues_salary_limit: reader.required(TaxParameter::UnionDuesSalaryLimit),
            tax_breaks_overall_cap: reader.required(TaxParameter::TaxBreaksOverallCap),
            flat_tax_rate: reader.required(TaxParameter::FlatTaxRate),
            dividend_allowance: reader.required(TaxParameter::DividendAllowance),
            capital_deductible_csg: reader.required(TaxParameter::CapitalDeductibleCsg),
        };
        reader.finish(parameters)
    }

    pub fn load(years: &BTreeMap<i32, YearValues>, year: i32) -> Result<Self, MissingParameters> {
        let none = YearValues::new();
        Self::from_values(year, years.get(&year).unwrap_or(&none))
    }
}

/// Year shown first: the latest one that is not an estimate, or the earliest one when they all
/// are. Each year comes with "is it an estimate?".
pub fn default_year(years: &[(i32, bool)]) -> Option<i32> {
    let known = years.iter().filter(|(_, is_estimate)| !is_estimate);
    known
        .map(|(year, _)| *year)
        .max()
        .or_else(|| years.iter().map(|(year, _)| *year).min())
}
