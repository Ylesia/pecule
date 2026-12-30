//! What only the administration pages read or write.

pub mod budget;
pub mod changes;
pub mod export;
pub mod icons;
pub mod lists;
pub mod logins;
pub mod people;
pub mod tax_parameters;
pub mod wealth;

/// A part of a long list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part {
    pub limit: i64,
    pub offset: i64,
}

impl Part {
    /// One row only.
    pub const FIRST: Self = Self {
        limit: 1,
        offset: 0,
    };
}
