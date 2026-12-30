//! Rents, costs, yields and cash flow of a year.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::{money::power, payments::TWELVE};

/// 1 in year 1.
pub fn growth_factor(rate: Decimal, year: i32) -> Decimal {
    power(Decimal::ONE + rate, year - 1)
}

pub fn theoretical_rents(monthly_rent: Decimal) -> Decimal {
    monthly_rent * TWELVE
}

pub fn collected_rents(monthly_rent: Decimal, vacancy_months: Decimal) -> Decimal {
    monthly_rent * (TWELVE - vacancy_months)
}

/// What the tenant pays back, for the months let. The owner pays these charges all year.
pub fn recovered_charges(recoverable_charges: Decimal, vacancy_months: Decimal) -> Decimal {
    recoverable_charges * (TWELVE - vacancy_months) / TWELVE
}

/// Yearly amounts, and rates on the rents collected without charges.
#[derive(Debug, Clone, Deserialize)]
pub struct CostInputs {
    pub collected_rents: Decimal,
    pub condo_fees: Decimal,
    pub property_tax: Decimal,
    pub landlord_insurance: Decimal,
    pub management_rate: Decimal,
    pub rent_guarantee_rate: Decimal,
    pub maintenance_rate: Decimal,
    pub yearly_maintenance: Decimal,
    pub cfe: Decimal,
    pub accountant_fee: Decimal,
    pub recoverable_charges: Decimal,
}

/// Running costs of a year, without the loan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Costs {
    pub condo_fees: Decimal,
    pub property_tax: Decimal,
    pub landlord_insurance: Decimal,
    pub management: Decimal,
    pub rent_guarantee: Decimal,
    pub maintenance: Decimal,
    pub cfe: Decimal,
    pub accountant_fee: Decimal,
    pub recoverable_charges: Decimal,
}

impl Costs {
    pub fn total(&self) -> Decimal {
        self.condo_fees
            + self.property_tax
            + self.landlord_insurance
            + self.management
            + self.rent_guarantee
            + self.maintenance
            + self.cfe
            + self.accountant_fee
            + self.recoverable_charges
    }
}

pub fn yearly_costs(inputs: &CostInputs) -> Costs {
    let rents = inputs.collected_rents;
    Costs {
        condo_fees: inputs.condo_fees,
        property_tax: inputs.property_tax,
        landlord_insurance: inputs.landlord_insurance,
        management: rents * inputs.management_rate,
        rent_guarantee: rents * inputs.rent_guarantee_rate,
        maintenance: rents * inputs.maintenance_rate + inputs.yearly_maintenance,
        cfe: inputs.cfe,
        accountant_fee: inputs.accountant_fee,
        recoverable_charges: inputs.recoverable_charges,
    }
}

fn yield_on(gain: Decimal, base: Decimal) -> Option<Decimal> {
    (base > Decimal::ZERO).then(|| gain / base)
}

pub fn gross_yield(
    theoretical_rents: Decimal,
    price: Decimal,
    agency_fee: Decimal,
) -> Option<Decimal> {
    yield_on(theoretical_rents, price + agency_fee)
}

pub fn net_yield(collected: Decimal, costs: Decimal, total_cost: Decimal) -> Option<Decimal> {
    yield_on(collected - costs, total_cost)
}

pub fn after_tax_yield(
    collected: Decimal,
    costs: Decimal,
    tax: Decimal,
    total_cost: Decimal,
) -> Option<Decimal> {
    yield_on(collected - costs - tax, total_cost)
}

pub fn monthly_cash_flow_before_tax(
    collected: Decimal,
    costs: Decimal,
    monthly_payment: Decimal,
    monthly_insurance: Decimal,
) -> Decimal {
    (collected - costs - TWELVE * (monthly_payment + monthly_insurance)) / TWELVE
}

/// A negative tax (a saving on the other income) improves the cash flow.
pub fn monthly_cash_flow_after_tax(before_tax: Decimal, yearly_tax: Decimal) -> Decimal {
    before_tax - yearly_tax / TWELVE
}

/// To add from one's own pocket each month.
pub fn savings_effort(cash_flow_after_tax: Decimal) -> Decimal {
    (-cash_flow_after_tax).max(Decimal::ZERO)
}
