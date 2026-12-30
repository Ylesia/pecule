//! What goes into the calculation.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::parameters::IncomeTaxParameters;

/// Yearly income of an adult.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Filer {
    /// Total of the December payslip: already without the exempt overtime.
    pub taxable_salary: Decimal,
    /// Exempt overtime, to tax what exceeds the limit.
    pub overtime: Decimal,
    /// None: flat share of the salary.
    pub actual_work_expenses: Option<Decimal>,
    pub other_income: Decimal,
    /// Before tax and allowance, like `interest`.
    pub dividends: Decimal,
    pub interest: Decimal,
    /// Already kept by the bank.
    pub capital_tax_withheld: Decimal,
}

/// One adult, or two married or in a civil partnership.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(try_from = "Vec<Filer>", into = "Vec<Filer>")]
pub struct Filers {
    pub first: Filer,
    pub second: Option<Filer>,
}

impl Filers {
    pub fn iter(&self) -> impl Iterator<Item = &Filer> {
        std::iter::once(&self.first).chain(&self.second)
    }

    pub fn count(&self) -> u32 {
        1 + u32::from(self.second.is_some())
    }

    fn sum(&self, amount: impl Fn(&Filer) -> Decimal) -> Decimal {
        self.iter().map(amount).sum()
    }
}

impl TryFrom<Vec<Filer>> for Filers {
    type Error = &'static str;

    fn try_from(filers: Vec<Filer>) -> Result<Self, Self::Error> {
        let mut filers = filers.into_iter();
        match (filers.next(), filers.next(), filers.next()) {
            (Some(first), second, None) => Ok(Self { first, second }),
            _ => Err("a household has one or two adults"),
        }
    }
}

impl From<Filers> for Vec<Filer> {
    fn from(filers: Filers) -> Self {
        std::iter::once(filers.first).chain(filers.second).collect()
    }
}

/// Reductions, credits and rental income are plain amounts here: see `benefits` and
/// `rental_income`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Household {
    pub filers: Filers,
    pub children: u32,
    /// Taxable; negative for a deficit taken from the other income.
    pub rental_income: Decimal,
    // Deductions from the income
    pub per: Decimal,
    pub support_paid: Decimal,
    pub deductible_csg: Decimal,
    pub other_deductions: Decimal,
    // After the tax
    pub reductions: Decimal,
    pub credits: Decimal,
    /// On the rental income.
    pub social_contributions: Decimal,
    /// Already paid during the year.
    pub withheld_tax: Decimal,
    /// Tax credits already received.
    pub credit_advances: Decimal,
    /// Dividends and interest are taxed with the brackets instead of the flat tax.
    pub is_capital_under_brackets: bool,
}

impl Household {
    pub fn dividends(&self) -> Decimal {
        self.filers.sum(|filer| filer.dividends)
    }

    /// Dividends and interest, before tax.
    pub fn capital(&self) -> Decimal {
        self.filers.sum(|filer| filer.dividends + filer.interest)
    }

    pub fn capital_tax_withheld(&self) -> Decimal {
        self.filers.sum(|filer| filer.capital_tax_withheld)
    }
}

pub fn total_deductions(household: &Household) -> Decimal {
    household.per + household.support_paid + household.deductible_csg + household.other_deductions
}

/// Income added to the household, and deductible CSG, when dividends and interest are taxed
/// with the brackets. The CSG is on the amounts before the allowance on dividends.
pub fn capital_under_brackets(
    household: &Household,
    parameters: &IncomeTaxParameters,
) -> (Decimal, Decimal) {
    let (capital, dividends) = (household.capital(), household.dividends());
    let income = dividends * (Decimal::ONE - parameters.dividend_allowance) + (capital - dividends);
    (income, parameters.capital_deductible_csg * capital)
}

/// From the salary to the net income of an adult.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilerIncome {
    pub taxable_overtime: Decimal,
    /// With the taxable overtime.
    pub salary: Decimal,
    pub work_expenses: Decimal,
    pub has_actual_expenses: bool,
    pub other_income: Decimal,
    pub net: Decimal,
}

/// A share of the salary between two limits, never above the salary.
pub fn flat_work_expenses(salary: Decimal, parameters: &IncomeTaxParameters) -> Decimal {
    (parameters.work_expenses_rate * salary)
        .max(parameters.work_expenses_min)
        .min(parameters.work_expenses_max)
        .min(salary)
}

pub fn filer_income(filer: &Filer, parameters: &IncomeTaxParameters) -> FilerIncome {
    let taxable_overtime = (filer.overtime - parameters.overtime_exemption_cap).max(Decimal::ZERO);
    let salary = filer.taxable_salary + taxable_overtime;
    let work_expenses = filer
        .actual_work_expenses
        .unwrap_or_else(|| flat_work_expenses(salary, parameters));
    FilerIncome {
        taxable_overtime,
        salary,
        work_expenses,
        has_actual_expenses: filer.actual_work_expenses.is_some(),
        other_income: filer.other_income,
        net: (salary - work_expenses).max(Decimal::ZERO) + filer.other_income,
    }
}

/// Taxable income in more, as a salary in more. None when the conversion would be wrong: actual
/// expenses, upper limit of the flat expenses reached, or nobody above their lower limit.
pub fn increase_as_salary(
    increase: Decimal,
    filers: &[FilerIncome],
    parameters: &IncomeTaxParameters,
) -> Option<Decimal> {
    let rate = parameters.work_expenses_rate;
    let as_salary = increase / (Decimal::ONE - rate);
    let is_wrong = filers.iter().any(|filer| {
        filer.has_actual_expenses
            || rate * (filer.salary + as_salary) > parameters.work_expenses_max
    });
    let are_all_low = filers
        .iter()
        .all(|filer| rate * filer.salary < parameters.work_expenses_min);
    (!is_wrong && !are_all_low).then_some(as_salary)
}
