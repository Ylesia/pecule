//! The simulators: what their forms ask, and the calculation that follows. The pages, the lists
//! and the comparisons go through the same functions, so the same inputs give the same results.

pub mod fields;
pub mod form;
pub mod income_tax;
pub mod loan;
pub mod rental;

use crate::{
    domain::tax_parameters::{MissingParameters, TaxParameter},
    i18n::Lang,
};

/// Why there is no result.
pub enum Failure {
    /// (label of the field or nothing, message)
    Mistakes(Vec<(String, String)>),
    MissingParameters(MissingParameters),
}

pub fn parameter_names(lang: Lang, parameters: &[TaxParameter]) -> Vec<String> {
    parameters
        .iter()
        .map(|parameter| lang.text(&format!("tax_parameter.{}", parameter.key())))
        .collect()
}
