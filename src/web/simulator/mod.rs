//! What the pages of the three simulators share: fields, saved scenarios, comparison.

pub mod scenarios;
pub mod view;

use askama::filters::Safe;
use serde::Serialize;

use super::{error::AppError, routes::RouteSet};
use crate::modules::Module;

/// Data of a page for its scripts, inside a `<script type="application/json">`.
pub fn embedded_json(data: &impl Serialize) -> Result<Safe<String>, AppError> {
    // Only "<" could end the element too early.
    let json = serde_json::to_string(data).map_err(anyhow::Error::from)?;
    Ok(Safe(json.replace('<', "\\u003c")))
}

/// Adds the pages that work the same way in the three modules.
macro_rules! shared_routes {
    ($routes:expr, $base:literal) => {
        $routes
            .post(
                concat!($base, "/scenarios/{id}/duplicate"),
                scenarios::duplicate,
            )
            .get(
                concat!($base, "/scenarios/{id}/delete"),
                scenarios::ask_delete,
            )
            .post(concat!($base, "/scenarios/{id}/delete"), scenarios::delete)
    };
}

/// The routes of a simulator, before its own.
pub fn routes(module: Module) -> RouteSet {
    let routes = RouteSet::module(module);
    match module {
        Module::Rental => shared_routes!(routes, "/rental"),
        Module::IncomeTax => shared_routes!(routes, "/income-tax"),
        Module::Loan => shared_routes!(routes, "/loan"),
        Module::Wealth | Module::Budget => routes,
    }
}
