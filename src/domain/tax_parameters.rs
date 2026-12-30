//! Values fixed by the law, one per year, typed in the admin. The three French modules read them.

use std::collections::BTreeMap;

use rust_decimal::{Decimal, prelude::ToPrimitive};
use serde::{Deserialize, Serialize};

/// Module that needs a parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaxModule {
    Rental,
    IncomeTax,
    Loan,
}

/// How a stored value is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueKind {
    /// Typed as a percentage (17.2), used as a fraction (0.172).
    Rate,
    /// In euros.
    Amount,
    /// A number of months or years, or a calendar year.
    Count,
    /// 0 or 1.
    Flag,
}

macro_rules! tax_parameters {
    ($($name:ident = $key:literal, $module:ident, $kind:ident;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
        pub enum TaxParameter {
            $(#[serde(rename = $key)] $name,)*
        }

        impl TaxParameter {
            pub const ALL: &[Self] = &[$(Self::$name,)*];

            /// Name in the database and in the exports.
            pub fn key(self) -> &'static str {
                match self { $(Self::$name => $key,)* }
            }

            pub fn from_key(key: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|parameter| parameter.key() == key)
            }

            pub fn module(self) -> TaxModule {
                match self { $(Self::$name => TaxModule::$module,)* }
            }

            pub fn kind(self) -> ValueKind {
                match self { $(Self::$name => ValueKind::$kind,)* }
            }
        }
    };
}

tax_parameters! {
    // Rental
    RentalIncomeSocialRate = "rental_income_social_rate", Rental, Rate;
    FurnishedSocialRate = "furnished_social_rate", Rental, Rate;
    MicroFoncierAllowance = "micro_foncier_allowance", Rental, Rate;
    MicroFoncierCeiling = "micro_foncier_ceiling", Rental, Amount;
    MicroBicAllowance = "micro_bic_allowance", Rental, Rate;
    MicroBicCeiling = "micro_bic_ceiling", Rental, Amount;
    RentalDeficitIncomeCap = "rental_deficit_income_cap", Rental, Amount;
    RentalDeficitCarryYears = "rental_deficit_carry_years", Rental, Count;
    FurnishedDeficitCarryYears = "furnished_deficit_carry_years", Rental, Count;
    FoncierFlatManagementFee = "foncier_flat_management_fee", Rental, Amount;
    LmnpDepreciationMaxRate = "lmnp_depreciation_max_rate", Rental, Rate;
    LmnpDepreciationHouseholdCap = "lmnp_depreciation_household_cap", Rental, Amount;
    LmnpDepreciationCarryAllowed = "lmnp_depreciation_carry_allowed", Rental, Flag;
    LmnpDepreciationStockLastYear = "lmnp_depreciation_stock_last_year", Rental, Count;
    LmnpDepreciationCapIncludesFurniture = "lmnp_depreciation_cap_includes_furniture", Rental, Flag;
    LmpRevenueThreshold = "lmp_revenue_threshold", Rental, Amount;
    PropertyGainIncomeTaxRate = "property_gain_income_tax_rate", Rental, Rate;
    PropertyGainSocialRate = "property_gain_social_rate", Rental, Rate;
    PropertyGainFlatPurchaseCosts = "property_gain_flat_purchase_costs", Rental, Rate;
    PropertyGainFlatWorks = "property_gain_flat_works", Rental, Rate;
    EnergyClassGBanYear = "energy_class_g_ban_year", Rental, Count;
    EnergyClassFBanYear = "energy_class_f_ban_year", Rental, Count;
    EnergyClassEBanYear = "energy_class_e_ban_year", Rental, Count;
    EnergyClassFgRentFreezeYear = "energy_class_fg_rent_freeze_year", Rental, Count;
    // IncomeTax
    IncomeTaxThreshold11 = "income_tax_threshold_11", IncomeTax, Amount;
    IncomeTaxThreshold30 = "income_tax_threshold_30", IncomeTax, Amount;
    IncomeTaxThreshold41 = "income_tax_threshold_41", IncomeTax, Amount;
    IncomeTaxThreshold45 = "income_tax_threshold_45", IncomeTax, Amount;
    FamilyQuotientHalfShareCap = "family_quotient_half_share_cap", IncomeTax, Amount;
    LowTaxReliefSingle = "low_tax_relief_single", IncomeTax, Amount;
    LowTaxReliefCouple = "low_tax_relief_couple", IncomeTax, Amount;
    LowTaxReliefRate = "low_tax_relief_rate", IncomeTax, Rate;
    CollectionThresholdBeforeCredits = "collection_threshold_before_credits", IncomeTax, Amount;
    CollectionThresholdAfterCredits = "collection_threshold_after_credits", IncomeTax, Amount;
    WorkExpensesRate = "work_expenses_rate", IncomeTax, Rate;
    WorkExpensesMin = "work_expenses_min", IncomeTax, Amount;
    WorkExpensesMax = "work_expenses_max", IncomeTax, Amount;
    OvertimeExemptionCap = "overtime_exemption_cap", IncomeTax, Amount;
    AdultChildSupportMax = "adult_child_support_max", IncomeTax, Amount;
    PerDeductionFloor = "per_deduction_floor", IncomeTax, Amount;
    PerDeductionCap = "per_deduction_cap", IncomeTax, Amount;
    PerSalaryRate = "per_salary_rate", IncomeTax, Rate;
    HomeHelpRate = "home_help_rate", IncomeTax, Rate;
    HomeHelpCap = "home_help_cap", IncomeTax, Amount;
    HomeHelpIncreasePerPerson = "home_help_increase_per_person", IncomeTax, Amount;
    HomeHelpCapMax = "home_help_cap_max", IncomeTax, Amount;
    HomeHelpCapFirstYear = "home_help_cap_first_year", IncomeTax, Amount;
    HomeHelpCapMaxFirstYear = "home_help_cap_max_first_year", IncomeTax, Amount;
    ChildcareRate = "childcare_rate", IncomeTax, Rate;
    ChildcareCap = "childcare_cap", IncomeTax, Amount;
    DonationsRate = "donations_rate", IncomeTax, Rate;
    DonationsIncomeLimit = "donations_income_limit", IncomeTax, Rate;
    AidDonationsRate = "aid_donations_rate", IncomeTax, Rate;
    AidDonationsCap = "aid_donations_cap", IncomeTax, Amount;
    UnionDuesRate = "union_dues_rate", IncomeTax, Rate;
    UnionDuesSalaryLimit = "union_dues_salary_limit", IncomeTax, Rate;
    TaxBreaksOverallCap = "tax_breaks_overall_cap", IncomeTax, Amount;
    FlatTaxRate = "flat_tax_rate", IncomeTax, Rate;
    DividendAllowance = "dividend_allowance", IncomeTax, Rate;
    CapitalDeductibleCsg = "capital_deductible_csg", IncomeTax, Rate;
    // Loan
    LoanDebtRatioMax = "loan_debt_ratio_max", Loan, Rate;
    MortgageDurationMax = "mortgage_duration_max", Loan, Count;
    MortgageEarlyFeeMonths = "mortgage_early_fee_months", Loan, Count;
    MortgageEarlyFeeRate = "mortgage_early_fee_rate", Loan, Rate;
    ConsumerEarlyFeeThreshold = "consumer_early_fee_threshold", Loan, Amount;
    ConsumerEarlyFeeRate = "consumer_early_fee_rate", Loan, Rate;
    ConsumerEarlyFeeRateShort = "consumer_early_fee_rate_short", Loan, Rate;
}

/// Values of one year, as stored.
pub type YearValues = BTreeMap<TaxParameter, Decimal>;

/// A year lacks values that a calculation needs.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
#[error("tax parameters missing for {year}: {}", missing.iter().map(|p| p.key()).collect::<Vec<_>>().join(", "))]
pub struct MissingParameters {
    pub year: i32,
    pub missing: Vec<TaxParameter>,
}

/// Reads the values of a year and notes the ones that are absent.
pub struct Reader<'a> {
    year: i32,
    values: &'a YearValues,
    missing: Vec<TaxParameter>,
}

impl<'a> Reader<'a> {
    pub fn new(year: i32, values: &'a YearValues) -> Self {
        Self {
            year,
            values,
            missing: Vec::new(),
        }
    }

    /// The value ready for the calculations: a rate becomes a fraction.
    pub fn optional(&self, parameter: TaxParameter) -> Option<Decimal> {
        let value = *self.values.get(&parameter)?;
        Some(match parameter.kind() {
            ValueKind::Rate => value / Decimal::ONE_HUNDRED,
            ValueKind::Amount => value,
            ValueKind::Count => value.trunc(),
            ValueKind::Flag => Decimal::from(u8::from(!value.is_zero())),
        })
    }

    pub fn optional_count(&self, parameter: TaxParameter) -> Option<i32> {
        self.optional(parameter)
            .map(|value| value.to_i32().unwrap_or(i32::MAX))
    }

    /// Zero when absent; `finish` then refuses the year.
    pub fn required(&mut self, parameter: TaxParameter) -> Decimal {
        self.optional(parameter).unwrap_or_else(|| {
            self.missing.push(parameter);
            Decimal::ZERO
        })
    }

    pub fn required_count(&mut self, parameter: TaxParameter) -> i32 {
        self.required(parameter).to_i32().unwrap_or(i32::MAX)
    }

    pub fn finish<T>(self, parameters: T) -> Result<T, MissingParameters> {
        if self.missing.is_empty() {
            return Ok(parameters);
        }
        Err(MissingParameters {
            year: self.year,
            missing: self.missing,
        })
    }
}

/// Does the year hold at least one parameter of `module`?
pub fn covers(values: &YearValues, module: TaxModule) -> bool {
    values.keys().any(|parameter| parameter.module() == module)
}
