//! Year by year, the four regimes side by side.

use std::collections::BTreeMap;

use jiff::civil::Date;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::{
    Letting, Regime, RentalError, as_percentage,
    depreciation::{
        Component, DepreciationPlan, building_base, capped_depreciation, yearly_depreciation,
    },
    existing_loans::{
        CalendarYear, ComputedLoan, DatedPayment, ExistingLoan, calendar_year_sums, compute_loans,
        loans_summary,
    },
    operation::{
        CostInputs, after_tax_yield, collected_rents, gross_yield, growth_factor,
        monthly_cash_flow_after_tax, net_yield, recovered_charges, savings_effort,
        theoretical_rents, yearly_costs,
    },
    parameters::{ParametersByYear, RentalParameters, parameters_for_year},
    purchase::{
        LoanYear, PurchasePayment, borrowed_capital, monthly_insurance, notary_fee,
        repayment_schedule, total_cost, yearly_sums,
    },
    sale::{Sale, SaleRequest, compute_sale, share_without_furniture, split_furniture},
    taxes::{
        CarryOver, FoncierReelYear, LmnpCarry, LmnpReelYear, RentalTax, foncier_reel_tax,
        lmnp_reel_tax, micro_bic_tax, micro_foncier_tax,
    },
};
use crate::domain::{
    money::to_cents,
    payments::{TWELVE, monthly_payment},
};

/// The projection always goes at least this far.
const MIN_YEARS: i32 = 10;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Purchase {
    pub price: Decimal,
    /// In euros, see `agency_fee`.
    pub agency_fee: Decimal,
    pub notary_rate: Decimal,
    pub bank_fees: Decimal,
    pub down_payment: Decimal,
    pub nominal_rate: Decimal,
    pub duration_months: i32,
    pub insurance_rate: Decimal,
}

/// A property already owned and now let. Its market value is the base of the depreciation, the
/// cost and the yields; the rest serves for the sale. Works done before are part of the value,
/// so they are not depreciated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnedProperty {
    pub market_value: Decimal,
    pub purchase_price: Decimal,
    pub purchase_date: Option<Date>,
    /// None when not typed: a flat share of the price is then used.
    pub actual_purchase_costs: Option<Decimal>,
    pub works_done: Decimal,
    pub was_main_home: bool,
    pub loans: Vec<ExistingLoan>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "property_mode")]
pub enum Property {
    Purchase(Purchase),
    Owned(OwnedProperty),
}

impl Property {
    /// Price, or market value.
    pub fn value(&self) -> Decimal {
        match self {
            Self::Purchase(purchase) => purchase.price,
            Self::Owned(owned) => owned.market_value,
        }
    }
}

/// What is typed in the form. Works and furniture are those of the purchase, or those made
/// before letting an owned property.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Assumptions {
    #[serde(flatten)]
    pub property: Property,
    pub works: Decimal,
    pub furniture: Decimal,
    /// Rents are monthly, without charges.
    pub unfurnished_rent: Decimal,
    pub furnished_rent: Decimal,
    pub vacancy_months: Decimal,
    /// Costs are yearly; the rates apply to the rents collected.
    pub non_recoverable_condo_fees: Decimal,
    pub property_tax: Decimal,
    pub landlord_insurance: Decimal,
    pub management_rate: Decimal,
    pub rent_guarantee_rate: Decimal,
    pub maintenance_rate: Decimal,
    pub yearly_maintenance: Decimal,
    /// Local business tax of furnished lettings.
    pub cfe: Decimal,
    pub cfe_exempt_first_year: bool,
    /// Paid back by the tenant, furnished only.
    pub recoverable_charges: Decimal,
    /// LMNP reel only.
    pub accountant_fee: Decimal,
    pub rent_growth: Decimal,
    pub cost_growth: Decimal,
    pub marginal_tax_rate: Decimal,
    /// The whole projection is done again with it.
    pub alternative_marginal_tax_rate: Option<Decimal>,
    pub land_share: Decimal,
    pub building_years: i32,
    pub furniture_years: i32,
    pub works_years: i32,
    /// None: the building is depreciated as a whole over `building_years`.
    pub components: Option<Vec<Component>>,
    pub property_growth: Decimal,
    pub sale: Option<SaleRequest>,
}

impl Assumptions {
    fn rent(&self, letting: Letting) -> Decimal {
        match letting {
            Letting::Unfurnished => self.unfurnished_rent,
            Letting::Furnished => self.furnished_rent,
        }
    }

    fn furniture_for(&self, letting: Letting) -> Decimal {
        match letting {
            Letting::Unfurnished => Decimal::ZERO,
            Letting::Furnished => self.furniture,
        }
    }

    fn purchase_cost(&self, purchase: &Purchase, letting: Letting) -> Decimal {
        total_cost(
            purchase.price,
            purchase.agency_fee,
            notary_fee(purchase.price, purchase.notary_rate),
            self.works,
            self.furniture_for(letting),
            purchase.bank_fees,
        )
    }
}

/// Cost, loan and rent of one way of letting. To the cent, except the payments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Financing {
    pub letting: Letting,
    pub agency_fee: Decimal,
    pub notary_fee: Decimal,
    pub total_cost: Decimal,
    /// Borrowed, or still owed at the end of the year before year 1.
    pub capital: Decimal,
    pub monthly_payment: Decimal,
    pub monthly_insurance: Decimal,
    pub monthly_rent: Decimal,
    /// Yields are percentages.
    pub gross_yield: Option<Decimal>,
    pub payments: Vec<PurchasePayment>,
    pub loan_years: Vec<LoanYear>,
    /// Owned property: on what was paid for it.
    pub gross_yield_on_purchase_price: Option<Decimal>,
}

pub fn build_financing(
    purchase: &Purchase,
    assumptions: &Assumptions,
    letting: Letting,
) -> Financing {
    let rent = assumptions.rent(letting);
    let cost = assumptions.purchase_cost(purchase, letting);
    let capital = borrowed_capital(cost, purchase.down_payment);
    let payments = repayment_schedule(capital, purchase.nominal_rate, purchase.duration_months);
    Financing {
        letting,
        agency_fee: to_cents(purchase.agency_fee),
        notary_fee: to_cents(notary_fee(purchase.price, purchase.notary_rate)),
        total_cost: to_cents(cost),
        capital: to_cents(capital),
        monthly_payment: to_cents(monthly_payment(
            capital,
            purchase.nominal_rate,
            purchase.duration_months,
        )),
        monthly_insurance: to_cents(monthly_insurance(capital, purchase.insurance_rate)),
        monthly_rent: rent,
        gross_yield: gross_yield(theoretical_rents(rent), purchase.price, purchase.agency_fee)
            .map(as_percentage),
        loan_years: yearly_sums(&payments),
        payments,
        gross_yield_on_purchase_price: None,
    }
}

/// Market value, works before letting, and furniture.
fn owned_property_cost(
    owned: &OwnedProperty,
    assumptions: &Assumptions,
    letting: Letting,
) -> Decimal {
    owned.market_value + assumptions.works + assumptions.furniture_for(letting)
}

/// The payment and insurance are those of the first payment of each loan in year 1.
pub fn build_owned_financing(
    owned: &OwnedProperty,
    assumptions: &Assumptions,
    letting: Letting,
    loans: &[ComputedLoan],
    start_year: i32,
) -> Financing {
    let rent = assumptions.rent(letting);
    let rents = theoretical_rents(rent);
    let owed = loans
        .iter()
        .flat_map(|loan| calendar_year_sums(&loan.payments, [start_year - 1]).into_values())
        .map(|year| year.remaining_capital)
        .sum();
    let first_payments: Vec<_> = loans
        .iter()
        .filter_map(|loan| loan.payments.iter().find(|p| p.year() == start_year))
        .collect();
    let paid = owned.purchase_price + owned.actual_purchase_costs.unwrap_or_default();
    Financing {
        letting,
        agency_fee: Decimal::ZERO,
        notary_fee: Decimal::ZERO,
        total_cost: to_cents(owned_property_cost(owned, assumptions, letting)),
        capital: to_cents(owed),
        monthly_payment: to_cents(first_payments.iter().map(|p| p.monthly_payment()).sum()),
        monthly_insurance: to_cents(first_payments.iter().map(|p| p.insurance).sum()),
        monthly_rent: rent,
        gross_yield: gross_yield(rents, owned.market_value, Decimal::ZERO).map(as_percentage),
        payments: Vec::new(),
        loan_years: Vec::new(),
        gross_yield_on_purchase_price: gross_yield(rents, paid, Decimal::ZERO).map(as_percentage),
    }
}

/// Years projected for a purchase: until the end of the loan.
pub fn horizon(duration_months: i32) -> i32 {
    let years = duration_months.div_euclid(12) + i32::from(duration_months.rem_euclid(12) > 0);
    years.max(MIN_YEARS)
}

/// Years projected for an owned property: until the last payment of its loans.
pub fn existing_loans_horizon(loans: &[ComputedLoan], start_year: i32) -> i32 {
    loans
        .iter()
        .filter_map(|loan| loan.payments.last())
        .map(|last| last.year() - start_year + 1)
        .fold(MIN_YEARS, i32::max)
}

pub fn year_count(property: &Property, start_year: i32) -> i32 {
    match property {
        Property::Purchase(purchase) => horizon(purchase.duration_months),
        Property::Owned(owned) => {
            existing_loans_horizon(&compute_loans(&owned.loans, start_year), start_year)
        }
    }
}

/// What the loans cost in one year of the projection.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct LoanFlows {
    pub interest: Decimal,
    pub insurance: Decimal,
    /// Payments and insurance.
    pub paid: Decimal,
    /// At the end of the year.
    pub remaining_capital: Decimal,
}

fn purchase_loan_flows(purchase: &Purchase, capital: Decimal, years: i32) -> Vec<LoanFlows> {
    let payment = monthly_payment(capital, purchase.nominal_rate, purchase.duration_months);
    let insurance = monthly_insurance(capital, purchase.insurance_rate);
    let schedule = repayment_schedule(capital, purchase.nominal_rate, purchase.duration_months);
    let loan_years = yearly_sums(&schedule);
    (1..=years)
        .map(|year| {
            let Some(found) = loan_years.iter().find(|loan_year| loan_year.year == year) else {
                return LoanFlows::default();
            };
            let count = Decimal::from(found.payment_count);
            LoanFlows {
                interest: found.interest,
                insurance: insurance * count,
                paid: payment * count + insurance * count,
                remaining_capital: found.remaining_capital,
            }
        })
        .collect()
}

/// One year in one regime. To the cent, except the tax and what is said otherwise.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RegimeYear {
    pub regime: Regime,
    /// Collected, with the charges paid back by the tenant.
    pub rents: Decimal,
    pub costs: Decimal,
    pub interest: Decimal,
    pub insurance: Decimal,
    pub tax: RentalTax,
    pub total_tax: Decimal,
    /// Monthly.
    pub cash_flow_before_tax: Decimal,
    /// Monthly.
    pub cash_flow_after_tax: Decimal,
    /// Monthly.
    pub savings_effort: Decimal,
    /// Percentages.
    pub net_yield: Option<Decimal>,
    pub after_tax_yield: Option<Decimal>,
    pub remaining_capital: Decimal,
    pub recovered_charges: Decimal,
    pub yearly_cash_flow_after_tax: Decimal,
    /// Depreciation used, without the furniture: comes back in the gain of a sale. Not rounded.
    pub depreciation_to_add_back: Decimal,
}

impl RegimeYear {
    /// False when the rents exceed the ceiling of a micro regime.
    pub fn is_allowed(&self) -> bool {
        self.tax.exceeded_ceiling.is_none()
    }

    pub fn loan_costs(&self) -> Decimal {
        self.interest + self.insurance
    }

    /// Before the saving on the other income.
    pub fn gross_tax(&self) -> Decimal {
        to_cents(self.tax.income_tax + self.tax.social_contributions)
    }

    pub fn tax_saving(&self) -> Decimal {
        to_cents(self.tax.tax_saving)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProjectedYear {
    /// From 1.
    pub number: i32,
    pub calendar_year: i32,
    pub regimes: BTreeMap<Regime, RegimeYear>,
    pub best: Option<Regime>,
    /// Year of the tax parameters used.
    pub parameters_year: i32,
    /// On 31 December.
    pub property_value: Decimal,
}

/// Highest value among the allowed regimes; the first one wins a tie.
pub(super) fn best_of(candidates: impl Iterator<Item = (Regime, bool, Decimal)>) -> Option<Regime> {
    candidates
        .filter(|(_, is_allowed, _)| *is_allowed)
        .reduce(|best, next| if next.2 > best.2 { next } else { best })
        .map(|(regime, _, _)| regime)
}

/// By cash flow after tax.
pub fn best_regime(regimes: &BTreeMap<Regime, RegimeYear>) -> Option<Regime> {
    best_of(
        regimes
            .values()
            .map(|year| (year.regime, year.is_allowed(), year.cash_flow_after_tax)),
    )
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Projection {
    pub financing: BTreeMap<Letting, Financing>,
    pub years: Vec<ProjectedYear>,
    pub alternative_marginal_tax_rate: Option<Decimal>,
    pub alternative: Option<Box<Projection>>,
    /// Owned property only.
    pub loans: Vec<ComputedLoan>,
    pub loan_years: Vec<CalendarYear>,
    pub sale: Option<Sale>,
}

impl Projection {
    pub fn first_year(&self) -> Option<&ProjectedYear> {
        self.years.first()
    }

    /// None when the rents of year 1 exceed every ceiling.
    pub fn best_of_first_year(&self) -> Option<&RegimeYear> {
        let year = self.first_year()?;
        year.regimes.get(&year.best?)
    }

    /// Best regime in years 1, 5 and 10.
    pub fn best_regimes(&self) -> BTreeMap<i32, Option<Regime>> {
        self.years
            .iter()
            .filter(|year| [1, 5, 10].contains(&year.number))
            .map(|year| (year.number, year.best))
            .collect()
    }
}

/// Consecutive years with the same tax parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ParametersSpan {
    pub parameters_year: i32,
    pub first_year: i32,
    pub last_year: i32,
}

pub fn parameters_summary(years: &[ProjectedYear]) -> Vec<ParametersSpan> {
    let mut spans: Vec<ParametersSpan> = Vec::new();
    for year in years {
        match spans.last_mut() {
            Some(span) if span.parameters_year == year.parameters_year => {
                span.last_year = year.calendar_year;
            }
            _ => spans.push(ParametersSpan {
                parameters_year: year.parameters_year,
                first_year: year.calendar_year,
                last_year: year.calendar_year,
            }),
        }
    }
    spans
}

/// Cost and loan of a way of letting, all digits kept.
struct Funding {
    cost: Decimal,
    flows: Vec<LoanFlows>,
}

/// What passes from one year to the next.
#[derive(Default)]
struct Carried {
    foncier_deficits: Vec<CarryOver>,
    lmnp: LmnpCarry,
    /// Part of the depreciation stock that is not furniture.
    stock_without_furniture: Decimal,
}

/// Rents and costs of a year for a regime.
struct YearAccounts {
    collected: Decimal,
    recovered: Decimal,
    costs: Decimal,
}

struct Projector<'a> {
    assumptions: &'a Assumptions,
    depreciation: DepreciationPlan,
    /// Deducted in year 1.
    bank_fees: Decimal,
}

impl Projector<'_> {
    fn accounts(&self, regime: Regime, year: i32) -> YearAccounts {
        let a = self.assumptions;
        let letting = regime.letting();
        let is_furnished = letting == Letting::Furnished;
        let costs_growth = growth_factor(a.cost_growth, year);
        let rent = a.rent(letting) * growth_factor(a.rent_growth, year);
        let rents = collected_rents(rent, a.vacancy_months);
        let recoverable_charges = if is_furnished {
            a.recoverable_charges * costs_growth
        } else {
            Decimal::ZERO
        };
        let recovered = recovered_charges(recoverable_charges, a.vacancy_months);
        let only_if = |condition, amount: Decimal| {
            if condition {
                amount * costs_growth
            } else {
                Decimal::ZERO
            }
        };
        let costs = yearly_costs(&CostInputs {
            collected_rents: rents,
            condo_fees: a.non_recoverable_condo_fees * costs_growth,
            property_tax: a.property_tax * costs_growth,
            landlord_insurance: a.landlord_insurance * costs_growth,
            management_rate: a.management_rate,
            rent_guarantee_rate: a.rent_guarantee_rate,
            maintenance_rate: a.maintenance_rate,
            yearly_maintenance: a.yearly_maintenance * costs_growth,
            cfe: only_if(
                is_furnished && !(year == 1 && a.cfe_exempt_first_year),
                a.cfe,
            ),
            accountant_fee: only_if(regime == Regime::LmnpReel, a.accountant_fee),
            recoverable_charges,
        });
        YearAccounts {
            collected: rents + recovered,
            recovered,
            costs: costs.total(),
        }
    }

    /// Tax of the year, and the depreciation that a sale adds back.
    fn tax(
        &self,
        regime: Regime,
        (year, calendar_year): (i32, i32),
        accounts: &YearAccounts,
        flows: &LoanFlows,
        parameters: &RentalParameters,
        carried: &mut Carried,
    ) -> (RentalTax, Decimal) {
        let a = self.assumptions;
        let rate = a.marginal_tax_rate;
        let first_year = |amount| if year == 1 { amount } else { Decimal::ZERO };
        let loan_costs = flows.interest + flows.insurance + first_year(self.bank_fees);
        match regime {
            Regime::MicroFoncier => (
                micro_foncier_tax(accounts.collected, rate, parameters),
                Decimal::ZERO,
            ),
            Regime::MicroBic => (
                micro_bic_tax(accounts.collected, rate, parameters),
                Decimal::ZERO,
            ),
            Regime::FoncierReel => {
                let (tax, deficits) = foncier_reel_tax(
                    &FoncierReelYear {
                        rents: accounts.collected,
                        loan_costs,
                        other_costs: accounts.costs
                            + parameters.foncier_flat_management_fee
                            + first_year(a.works),
                        marginal_rate: rate,
                        year,
                    },
                    parameters,
                    std::mem::take(&mut carried.foncier_deficits),
                );
                carried.foncier_deficits = deficits;
                (tax, Decimal::ZERO)
            }
            Regime::LmnpReel => {
                let rules = &parameters.depreciation;
                let depreciation = yearly_depreciation(&self.depreciation, year);
                let capped = capped_depreciation(
                    &depreciation,
                    self.depreciation.building_base + a.works,
                    a.furniture,
                    rules,
                );
                let stock_before = carried.lmnp.depreciation_stock;
                let (tax, carry) = lmnp_reel_tax(
                    &LmnpReelYear {
                        revenue: accounts.collected,
                        costs: accounts.costs + loan_costs,
                        depreciation: capped,
                        depreciation_computed: depreciation.total(),
                        marginal_rate: rate,
                        year,
                        calendar_year: Some(calendar_year),
                    },
                    parameters,
                    std::mem::take(&mut carried.lmnp),
                );
                carried.lmnp = carry;
                let (to_add_back, stock) = split_furniture(
                    &tax,
                    stock_before,
                    carried.stock_without_furniture,
                    share_without_furniture(&depreciation, capped, rules),
                );
                carried.stock_without_furniture = stock;
                (tax, to_add_back)
            }
        }
    }
}

fn regime_year(
    regime: Regime,
    accounts: &YearAccounts,
    flows: &LoanFlows,
    total_cost: Decimal,
    tax: RentalTax,
    depreciation_to_add_back: Decimal,
) -> RegimeYear {
    let (collected, costs, total_tax) = (accounts.collected, accounts.costs, tax.total());
    let yearly_before_tax = collected - costs - flows.paid;
    let before_tax = yearly_before_tax / TWELVE;
    let after_tax = monthly_cash_flow_after_tax(before_tax, total_tax);
    RegimeYear {
        regime,
        rents: to_cents(collected),
        costs: to_cents(costs),
        interest: to_cents(flows.interest),
        insurance: to_cents(flows.insurance),
        total_tax: to_cents(total_tax),
        cash_flow_before_tax: to_cents(before_tax),
        cash_flow_after_tax: to_cents(after_tax),
        savings_effort: to_cents(savings_effort(after_tax)),
        net_yield: net_yield(collected, costs, total_cost).map(as_percentage),
        after_tax_yield: after_tax_yield(collected, costs, total_tax, total_cost)
            .map(as_percentage),
        remaining_capital: to_cents(flows.remaining_capital),
        recovered_charges: to_cents(accounts.recovered),
        yearly_cash_flow_after_tax: to_cents(yearly_before_tax - total_tax),
        depreciation_to_add_back,
        tax,
    }
}

/// `start_year` is year 1. Each calendar year uses its own tax parameters, or the last known
/// ones before it.
pub fn project(
    assumptions: &Assumptions,
    parameters: &ParametersByYear,
    start_year: i32,
) -> Result<Projection, RentalError> {
    let alternative = match assumptions.alternative_marginal_tax_rate {
        None => None,
        Some(rate) => {
            let other = Assumptions {
                marginal_tax_rate: rate,
                alternative_marginal_tax_rate: None,
                ..assumptions.clone()
            };
            Some(Box::new(project(&other, parameters, start_year)?))
        }
    };
    let lettings = [Letting::Unfurnished, Letting::Furnished];
    let mut loans = Vec::new();
    let mut loan_years = Vec::new();
    let mut financing = BTreeMap::new();
    let mut funding = BTreeMap::new();
    let (agency, notary, bank_fees) = match &assumptions.property {
        Property::Purchase(purchase) => {
            let years = horizon(purchase.duration_months);
            for letting in lettings {
                let cost = assumptions.purchase_cost(purchase, letting);
                let capital = borrowed_capital(cost, purchase.down_payment);
                let flows = purchase_loan_flows(purchase, capital, years);
                funding.insert(letting, Funding { cost, flows });
                financing.insert(letting, build_financing(purchase, assumptions, letting));
            }
            let notary = notary_fee(purchase.price, purchase.notary_rate);
            (purchase.agency_fee, notary, purchase.bank_fees)
        }
        Property::Owned(owned) => {
            loans = compute_loans(&owned.loans, start_year);
            let years = existing_loans_horizon(&loans, start_year);
            let schedules: Vec<&[DatedPayment]> =
                loans.iter().map(|loan| loan.payments.as_slice()).collect();
            loan_years = loans_summary(&schedules, start_year..start_year + years);
            for letting in lettings {
                let flows = loan_years
                    .iter()
                    .map(|year| LoanFlows {
                        interest: year.interest,
                        insurance: year.insurance,
                        paid: year.total(),
                        remaining_capital: year.remaining_capital,
                    })
                    .collect();
                let cost = owned_property_cost(owned, assumptions, letting);
                funding.insert(letting, Funding { cost, flows });
                financing.insert(
                    letting,
                    build_owned_financing(owned, assumptions, letting, &loans, start_year),
                );
            }
            (Decimal::ZERO, Decimal::ZERO, Decimal::ZERO)
        }
    };
    let value = assumptions.property.value();
    let projector = Projector {
        assumptions,
        depreciation: DepreciationPlan {
            building_base: building_base(value, agency, notary, assumptions.land_share),
            furniture: assumptions.furniture,
            works: assumptions.works,
            building_years: assumptions.building_years,
            furniture_years: assumptions.furniture_years,
            works_years: assumptions.works_years,
            components: assumptions.components.clone(),
        },
        bank_fees,
    };
    let mut carried = Carried::default();
    let mut years = Vec::new();
    for number in 1..=year_count(&assumptions.property, start_year) {
        let calendar_year = start_year + number - 1;
        let year_parameters = parameters_for_year(parameters, calendar_year)?;
        let mut regimes = BTreeMap::new();
        for regime in Regime::ALL {
            let Some(funding) = funding.get(&regime.letting()) else {
                continue;
            };
            let Some(flows) = usize::try_from(number - 1)
                .ok()
                .and_then(|index| funding.flows.get(index))
            else {
                continue;
            };
            let accounts = projector.accounts(regime, number);
            let (tax, to_add_back) = projector.tax(
                regime,
                (number, calendar_year),
                &accounts,
                flows,
                year_parameters,
                &mut carried,
            );
            regimes.insert(
                regime,
                regime_year(regime, &accounts, flows, funding.cost, tax, to_add_back),
            );
        }
        years.push(ProjectedYear {
            number,
            calendar_year,
            best: best_regime(&regimes),
            regimes,
            parameters_year: year_parameters.year,
            property_value: to_cents(
                value * growth_factor(assumptions.property_growth, number + 1),
            ),
        });
    }
    let sale = match &assumptions.sale {
        None => None,
        Some(request) => Some(compute_sale(
            assumptions,
            request,
            &years,
            &financing,
            parameters,
            start_year,
        )?),
    };
    Ok(Projection {
        financing,
        years,
        alternative_marginal_tax_rate: assumptions.alternative_marginal_tax_rate,
        alternative,
        loans,
        loan_years,
        sale,
    })
}
