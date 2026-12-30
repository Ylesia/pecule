//! Rental calculator, with the French tax rules.
//!
//! Steps between two results keep all their digits; only final results are rounded to the cent.
//! Rates are fractions (3.5 % is 0.035). Year 1 is the tax year chosen: a full year, with a
//! loan that starts in January.

pub mod checks;
pub mod depreciation;
pub mod existing_loans;
pub mod operation;
pub mod parameters;
pub mod projection;
pub mod purchase;
pub mod sale;
pub mod taxes;

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::money::to_cents;

/// With or without furniture: each has its own cost, loan and rent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Letting {
    Unfurnished,
    Furnished,
}

/// The four ways to be taxed, in the order of the pages. The first one wins a tie.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Regime {
    MicroFoncier,
    FoncierReel,
    MicroBic,
    LmnpReel,
}

impl Letting {
    pub const ALL: [Self; 2] = [Self::Unfurnished, Self::Furnished];

    pub const fn code(self) -> &'static str {
        match self {
            Self::Unfurnished => "unfurnished",
            Self::Furnished => "furnished",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|letting| letting.code() == code)
    }
}

impl Regime {
    pub const ALL: [Self; 4] = [
        Self::MicroFoncier,
        Self::FoncierReel,
        Self::MicroBic,
        Self::LmnpReel,
    ];

    pub const fn code(self) -> &'static str {
        match self {
            Self::MicroFoncier => "micro_foncier",
            Self::FoncierReel => "foncier_reel",
            Self::MicroBic => "micro_bic",
            Self::LmnpReel => "lmnp_reel",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|regime| regime.code() == code)
    }

    pub fn letting(self) -> Letting {
        match self {
            Self::MicroFoncier | Self::FoncierReel => Letting::Unfurnished,
            Self::MicroBic | Self::LmnpReel => Letting::Furnished,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RentalError {
    #[error("no tax parameters for {0} nor before")]
    NoParameters(i32),
    #[error("the sale year {0} is not in the projection")]
    SaleOutOfRange(i32),
    #[error("the purchase date is needed for a sale")]
    PurchaseDateMissing,
}

/// 0.05234 gives 5.23.
pub fn as_percentage(fraction: Decimal) -> Decimal {
    to_cents(fraction * Decimal::ONE_HUNDRED)
}
