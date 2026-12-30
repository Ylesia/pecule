//! Brackets, family quotient and relief of the small taxes.

use rust_decimal::{Decimal, dec};
use serde::{Deserialize, Serialize};

use super::parameters::IncomeTaxParameters;

/// One share an adult, a half for each of the first two children, one from the third.
pub fn household_shares(adults: u32, children: u32) -> Decimal {
    Decimal::from(adults)
        + dec!(0.5) * Decimal::from(children.min(2))
        + Decimal::from(children.saturating_sub(2))
}

/// The thresholds are multiplied by the shares, rather than the income divided: same tax,
/// without a division that never ends (3 shares).
pub fn bracket_tax(income: Decimal, shares: Decimal, parameters: &IncomeTaxParameters) -> Decimal {
    let brackets = &parameters.brackets;
    let tops = brackets
        .iter()
        .skip(1)
        .map(|next| Some(next.above * shares))
        .chain(std::iter::once(None));
    brackets
        .iter()
        .zip(tops)
        .map(|(bracket, top)| {
            let top = top.map_or(income, |top| income.min(top));
            (top - bracket.above * shares).max(Decimal::ZERO) * bracket.rate
        })
        .sum()
}

/// Rate of the bracket reached; 0 under the first one.
pub fn marginal_rate(
    income: Decimal,
    shares: Decimal,
    parameters: &IncomeTaxParameters,
) -> Decimal {
    parameters
        .brackets
        .iter()
        .filter(|bracket| income > bracket.above * shares)
        .map(|bracket| bracket.rate)
        .max()
        .unwrap_or_default()
}

/// Effect of the children, whose gain is limited: the tax has a floor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FamilyQuotient {
    pub adult_shares: Decimal,
    pub shares: Decimal,
    pub tax_without_children: Decimal,
    /// Before the limit.
    pub tax_with_children: Decimal,
    pub floor: Decimal,
    pub gross_tax: Decimal,
    /// Really saved thanks to the children.
    pub gain: Decimal,
    pub is_capped: bool,
    /// Once the gain is capped, one more euro is taxed as without children: rate of that
    /// bracket.
    pub marginal_rate: Decimal,
}

pub fn family_quotient(
    income: Decimal,
    adults: u32,
    children: u32,
    parameters: &IncomeTaxParameters,
) -> FamilyQuotient {
    quotient_by_shares(
        income,
        Decimal::from(adults),
        household_shares(adults, children),
        parameters,
    )
}

fn gain_cap(adult_shares: Decimal, shares: Decimal, parameters: &IncomeTaxParameters) -> Decimal {
    parameters.family_quotient_half_share_cap * Decimal::TWO * (shares - adult_shares)
}

/// With shares already counted: the withholding rates use half of those of the household.
pub fn quotient_by_shares(
    income: Decimal,
    adult_shares: Decimal,
    shares: Decimal,
    parameters: &IncomeTaxParameters,
) -> FamilyQuotient {
    let without = bracket_tax(income, adult_shares, parameters);
    let with = bracket_tax(income, shares, parameters);
    let floor = without - gain_cap(adult_shares, shares, parameters);
    let gross_tax = with.max(floor);
    let is_capped = floor > with;
    FamilyQuotient {
        adult_shares,
        shares,
        tax_without_children: without,
        tax_with_children: with,
        floor,
        gross_tax,
        gain: without - gross_tax,
        is_capped,
        marginal_rate: marginal_rate(
            income,
            if is_capped { adult_shares } else { shares },
            parameters,
        ),
    }
}

/// A flat amount minus a share of the tax; at most the tax.
pub fn low_tax_relief(
    gross_tax: Decimal,
    adults: u32,
    parameters: &IncomeTaxParameters,
) -> Decimal {
    let flat = if adults == 2 {
        parameters.low_tax_relief_couple
    } else {
        parameters.low_tax_relief_single
    };
    (flat - parameters.low_tax_relief_rate * gross_tax)
        .max(Decimal::ZERO)
        .min(gross_tax)
}

/// A bracket in taxable income of the whole household.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BracketRow {
    pub rate: Decimal,
    pub start: Decimal,
    /// None: no limit.
    pub end: Option<Decimal>,
    /// Income of the household in this bracket.
    pub income: Decimal,
    pub tax: Decimal,
    /// The highest bracket of the household.
    pub is_reached: bool,
}

impl BracketRow {
    /// The limit of the family quotient jumps straight to the next rate.
    pub fn is_skipped(&self) -> bool {
        Some(self.start) == self.end
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BracketTable {
    pub rows: Vec<BracketRow>,
    /// Before the relief.
    pub total: Decimal,
    /// First bracket moved by the limit of the family quotient.
    pub moved: Option<BracketRow>,
    /// Where it would start without that limit.
    pub start_without_cap: Option<Decimal>,
}

impl BracketTable {
    pub fn reached(&self) -> Option<&BracketRow> {
        self.rows.iter().find(|row| row.is_reached)
    }

    /// None in the highest bracket.
    pub fn next(&self) -> Option<&BracketRow> {
        self.rows
            .iter()
            .skip_while(|row| !row.is_reached)
            .skip(1)
            .find(|row| !row.is_skipped())
    }

    /// Taxable income in more before the next bracket.
    pub fn room_left(&self) -> Option<Decimal> {
        let income: Decimal = self.rows.iter().map(|row| row.income).sum();
        self.reached()?.end.map(|end| end - income)
    }
}

/// Income from which the gain of the children is limited; None when it never is.
///
/// The gain only grows with the income, in straight lines between two thresholds: find the line
/// that reaches the limit, then the exact point on it.
pub fn cap_crossing(
    adult_shares: Decimal,
    shares: Decimal,
    parameters: &IncomeTaxParameters,
) -> Option<Decimal> {
    if shares == adult_shares {
        return None;
    }
    let cap = gain_cap(adult_shares, shares, parameters);
    let gain = |income| {
        bracket_tax(income, adult_shares, parameters) - bracket_tax(income, shares, parameters)
    };
    let mut thresholds: Vec<_> = parameters
        .brackets
        .iter()
        .flat_map(|bracket| [bracket.above * adult_shares, bracket.above * shares])
        .collect();
    thresholds.sort_unstable();
    let mut low = Decimal::ZERO;
    for high in thresholds {
        if gain(high) >= cap {
            let slope = gain(high) - gain(low);
            let distance = ((cap - gain(low)) * (high - low))
                .checked_div(slope)
                .unwrap_or_default();
            return Some(low + distance);
        }
        low = high;
    }
    None
}

/// Real brackets of the household: before the crossing the thresholds count all the shares,
/// after it only those of the adults. A rate that the adults already reached at the crossing
/// starts at the crossing itself.
pub fn bracket_table(
    income: Decimal,
    adults: u32,
    children: u32,
    parameters: &IncomeTaxParameters,
) -> BracketTable {
    let (adult_shares, shares) = (Decimal::from(adults), household_shares(adults, children));
    let crossing = cap_crossing(adult_shares, shares, parameters);
    let mut starts = vec![(Decimal::ZERO, Decimal::ZERO)];
    starts.extend(parameters.brackets.iter().map(|bracket| {
        let start = bracket.above * shares;
        let start = match crossing {
            Some(crossing) if start > crossing => crossing.max(bracket.above * adult_shares),
            _ => start,
        };
        (bracket.rate, start)
    }));
    // An income right on a threshold stays in the bracket below, as in `marginal_rate`.
    let reached = starts
        .iter()
        .rposition(|(_, start)| income > *start)
        .unwrap_or(0);
    let rows: Vec<_> = starts
        .iter()
        .enumerate()
        .map(|(index, &(rate, start))| {
            let end = starts.get(index + 1).map(|(_, next)| *next);
            let inside = (end.map_or(income, |end| income.min(end)) - start).max(Decimal::ZERO);
            BracketRow {
                rate,
                start,
                end,
                income: inside,
                tax: inside * rate,
                is_reached: index == reached,
            }
        })
        .collect();
    let (moved, start_without_cap) = rows
        .iter()
        .skip(1)
        .zip(&parameters.brackets)
        .map(|(row, bracket)| (row, bracket.above * shares))
        .find(|(row, without_cap)| row.start != *without_cap && !row.is_skipped())
        .map(|(row, without_cap)| (row.clone(), without_cap))
        .unzip();
    BracketTable {
        total: rows.iter().map(|row| row.tax).sum(),
        rows,
        moved,
        start_without_cap,
    }
}
