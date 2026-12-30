//! Rules of the law that are not tax parameters typed in the admin, all in one place.
//! They have not changed for years, but they can: then this file changes, with a new version.
//! What the law sets each year is typed in the administration.

use rust_decimal::{Decimal, dec};

use super::tax_parameters::TaxParameter;

/// The thresholds are typed each year; the rates are fixed here and in the names of the
/// thresholds.
pub const INCOME_TAX_BRACKETS: [(TaxParameter, Decimal); 4] = [
    (TaxParameter::IncomeTaxThreshold11, dec!(0.11)),
    (TaxParameter::IncomeTaxThreshold30, dec!(0.30)),
    (TaxParameter::IncomeTaxThreshold41, dec!(0.41)),
    (TaxParameter::IncomeTaxThreshold45, dec!(0.45)),
];

/// A mortgage contract may refuse an early repayment of this share of the first amount or less.
/// Used for a warning, never for an amount.
pub const REFUSABLE_PREPAYMENT_SHARE: Decimal = dec!(0.10);

/// Consumer loans: beyond this number of months left, the higher early fee applies.
pub const LONG_CONSUMER_LOAN_MONTHS: usize = 12;

/// Works can be counted as a flat share of the purchase price after more than this holding time.
pub const FLAT_WORKS_MIN_YEARS: i32 = 5;

/// Allowances on a property gain for the holding period, as fractions: (income tax, social
/// contributions).
///
/// Income tax: 6 % a year from the 6th to the 21st, 4 % for the 22nd: exempt after 22 years.
/// Social contributions: 1.65 % a year from the 6th to the 21st, 1.60 % for the 22nd, 9 % a
/// year from the 23rd to the 30th: exempt after 30 years.
pub fn holding_period_allowances(full_years: i32) -> (Decimal, Decimal) {
    let (income_tax, social) = (6..=full_years.min(30))
        .map(|year| match year {
            ..=21 => (dec!(6), dec!(1.65)),
            22 => (dec!(4), dec!(1.60)),
            _ => (dec!(0), dec!(9)),
        })
        .fold((Decimal::ZERO, Decimal::ZERO), |sum, year| {
            (sum.0 + year.0, sum.1 + year.1)
        });
    (
        income_tax / Decimal::ONE_HUNDRED,
        social / Decimal::ONE_HUNDRED,
    )
}

/// Extra tax on property gains above 50,000 euros: `rate` applies to the whole gain.
#[derive(Debug, Clone, Copy)]
pub struct SurtaxBracket {
    pub above: Decimal,
    /// None: no limit.
    pub up_to: Option<Decimal>,
    pub rate: Decimal,
    /// Softens the step between two brackets: this share of what is missing to reach `up_to`
    /// comes off the tax.
    pub smoothing: Option<Decimal>,
}

const fn bracket(
    above: Decimal,
    up_to: Decimal,
    rate: Decimal,
    smoothing: Option<Decimal>,
) -> SurtaxBracket {
    SurtaxBracket {
        above,
        up_to: Some(up_to),
        rate,
        smoothing,
    }
}

pub const SURTAX_BRACKETS: [SurtaxBracket; 10] = [
    bracket(dec!(50000), dec!(60000), dec!(0.02), Some(dec!(0.05))),
    bracket(dec!(60000), dec!(100000), dec!(0.02), None),
    bracket(dec!(100000), dec!(110000), dec!(0.03), Some(dec!(0.10))),
    bracket(dec!(110000), dec!(150000), dec!(0.03), None),
    bracket(dec!(150000), dec!(160000), dec!(0.04), Some(dec!(0.15))),
    bracket(dec!(160000), dec!(200000), dec!(0.04), None),
    bracket(dec!(200000), dec!(210000), dec!(0.05), Some(dec!(0.20))),
    bracket(dec!(210000), dec!(250000), dec!(0.05), None),
    bracket(dec!(250000), dec!(260000), dec!(0.06), Some(dec!(0.25))),
    SurtaxBracket {
        above: dec!(260000),
        up_to: None,
        rate: dec!(0.06),
        smoothing: None,
    },
];
