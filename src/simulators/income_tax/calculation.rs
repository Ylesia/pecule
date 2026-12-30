//! From the form to the tax of the household, letting and benefits included. The page, the list
//! and the comparison go through [`simulate_form`]: same inputs, same results.

use rust_decimal::Decimal;

use super::{
    IncomeTaxForm, Known, NO_RENTAL, TYPED,
    rental_import::{self, Import},
};
use crate::{
    domain::{
        income_tax::{
            benefits::{Benefits, TaxWithBenefits, compute_with_benefits, tax_with_benefits},
            household::Household,
            parameters::IncomeTaxParameters,
            rental_income::{
                RentalCost, RentalIncome, add_rental, imported_rental_income, rental_cost,
                typed_rental_income,
            },
            tax::IncomeTax,
            to_euro,
        },
        rental::parameters::RentalParameters,
    },
    simulators::Failure,
};

/// Above it, for one adult, contributions on high incomes come on top, not calculated here. It
/// only shows a message.
const HIGH_INCOME_PER_ADULT: i64 = 250_000;

/// Letting of the household.
#[derive(Default)]
pub struct Rental {
    /// None: nothing is counted, and the message says why.
    pub income: Option<RentalIncome>,
    /// Rules of the year, with `income`.
    pub parameters: Option<RentalParameters>,
    pub message: String,
    pub import: Option<Import>,
}

pub struct Simulation {
    pub year: i32,
    pub is_estimated: bool,
    pub parameters: IncomeTaxParameters,
    /// With the letting, before the benefits.
    pub household: Household,
    pub household_without_rental: Household,
    pub benefits: Benefits,
    pub tax: TaxWithBenefits,
    pub rental: Rental,
    /// Result typed for a letting, 0 without one.
    pub typed_rental_result: Decimal,
}

/// "What this letting adds to your tax".
pub struct RentalEffect {
    /// To the euro.
    pub social_contributions: Decimal,
    pub cost: RentalCost,
    /// Each amount is rounded on its own: they can miss a euro.
    pub has_rounding_gap: bool,
}

impl Simulation {
    pub fn result(&self) -> &IncomeTax {
        &self.tax.result
    }

    fn high_income(&self) -> Decimal {
        Decimal::from(HIGH_INCOME_PER_ADULT) * Decimal::from(self.household.filers.count())
    }

    /// The amount that is exceeded, when it is. Under the flat tax, dividends and interest are
    /// not in the taxable income, but they count here.
    pub fn exceeded_high_income(&self) -> Option<Decimal> {
        let result = self.result();
        let capital = if result.capital_income.is_zero() {
            self.household.capital()
        } else {
            Decimal::ZERO
        };
        let limit = self.high_income();
        (result.taxable_income + capital > limit).then_some(limit)
    }

    /// The same household with one more child. The limit on home help follows; no childcare cost
    /// is invented.
    pub fn with_one_more_child(&self) -> IncomeTax {
        let larger = Household {
            children: self.household.children + 1,
            ..self.household.clone()
        };
        tax_with_benefits(&larger, &self.benefits, &self.parameters)
    }

    pub fn rental_effect(&self) -> Option<RentalEffect> {
        self.rental.income.as_ref()?;
        let result = self.result();
        let cost = rental_cost(
            &self.household_without_rental,
            &self.benefits,
            result,
            &self.parameters,
        );
        let social_contributions = to_euro(result.social_contributions);
        Some(RentalEffect {
            has_rounding_gap: result.rounded_net_tax() + social_contributions
                != result.rounded_total()
                || cost.income_tax + cost.social_contributions != cost.total,
            social_contributions,
            cost,
        })
    }
}

/// None while the scenario or its regime is not chosen.
pub(super) fn import(form: &IncomeTaxForm, known: &Known) -> Option<Import> {
    let (id, regime) = form.chosen_scenario()?;
    let year = form.year()?;
    let import = rental_import::import(form.form.lang, id, regime, year, form.copy(), known);
    Some(import)
}

fn rental_parameters(year: i32, known: &Known) -> Result<RentalParameters, Failure> {
    let values = known.parameters.get(&year).cloned().unwrap_or_default();
    RentalParameters::from_values(year, &values).map_err(Failure::MissingParameters)
}

fn rental(form: &IncomeTaxForm, year: i32, known: &Known) -> Result<Rental, Failure> {
    let nothing = |key: &str| Rental {
        message: form.form.lang.text(key),
        ..Rental::default()
    };
    if form.rental_mode() == NO_RENTAL {
        return Ok(Rental::default());
    }
    if form.rental_mode() == TYPED {
        let Some(typed) = form.typed_rental() else {
            return Ok(nothing("income_tax.import.choose_regime"));
        };
        let parameters = rental_parameters(year, known)?;
        return Ok(Rental {
            income: Some(typed_rental_income(typed, &parameters)),
            parameters: Some(parameters),
            ..Rental::default()
        });
    }
    let Some(import) = import(form, known) else {
        let key = match &known.rental_scenarios {
            None => "income_tax.import.module_off",
            Some(scenarios) if scenarios.is_empty() && !form.has_scenario() => {
                "income_tax.import.no_scenario"
            }
            Some(_) => "income_tax.import.choose_scenario",
        };
        return Ok(nothing(key));
    };
    let message = import.message.clone();
    let Some(values) = &import.values else {
        return Ok(Rental {
            message,
            import: Some(import),
            ..Rental::default()
        });
    };
    let parameters = rental_parameters(year, known)?;
    let income = imported_rental_income(
        values.regime,
        values.revenue,
        values.base,
        values.deficit,
        &parameters,
    );
    Ok(Rental {
        income: Some(income),
        parameters: Some(parameters),
        message,
        import: Some(import),
    })
}

pub fn simulate_form(form: &IncomeTaxForm, known: &Known) -> Result<Simulation, Failure> {
    let year = form.year().filter(|_| form.form.is_valid());
    let Some(year) = year else {
        return Err(Failure::Mistakes(form.form.labelled_mistakes()));
    };
    let parameters =
        IncomeTaxParameters::load(&known.parameters, year).map_err(Failure::MissingParameters)?;
    let rental = rental(form, year, known)?;
    let household_without_rental = form.household();
    let household = match &rental.income {
        Some(income) => add_rental(&household_without_rental, income),
        None => household_without_rental.clone(),
    };
    let benefits = form.benefits();
    Ok(Simulation {
        year,
        is_estimated: known.is_estimated(year),
        tax: compute_with_benefits(&household, &benefits, &parameters),
        parameters,
        household,
        household_without_rental,
        benefits,
        typed_rental_result: if form.rental_mode() == TYPED {
            form.form.amount("rental_result")
        } else {
            Decimal::ZERO
        },
        rental,
    })
}
