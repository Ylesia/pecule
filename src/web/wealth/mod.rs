//! Wealth pages: dashboard, account, asset, and the forms.

pub(crate) mod account;
mod asset;
pub(crate) mod curve;
pub(crate) mod dashboard;
pub(crate) mod forms;
mod refresh;
mod texts;

use super::routes::RouteSet;
use crate::modules::Module;

pub fn routes() -> RouteSet {
    RouteSet::module(Module::Wealth)
        .get("/wealth", dashboard::show)
        .get("/wealth/dashboard", dashboard::part)
        .post("/wealth/refresh", refresh::submit)
        .get("/wealth/accounts/{id}", account::show)
        .post("/wealth/accounts/{id}", account::save_balance)
        .get("/wealth/accounts/{id}/curve", account::curve_part)
        .get("/wealth/accounts/{id}/holdings/new", forms::new_holding)
        .post("/wealth/accounts/{id}/holdings/new", forms::add_holding)
        .get("/wealth/holdings/{id}/edit", forms::edit_holding)
        .post("/wealth/holdings/{id}/edit", forms::update_holding)
        .get("/wealth/holdings/{id}/delete", forms::ask_delete_holding)
        .post("/wealth/holdings/{id}/delete", forms::delete_holding)
        .get("/wealth/balances/{id}/delete", forms::ask_delete_balance)
        .post("/wealth/balances/{id}/delete", forms::delete_balance)
        .get(
            "/wealth/accounts/{id}/contributions/new",
            forms::new_contribution,
        )
        .post(
            "/wealth/accounts/{id}/contributions/new",
            forms::add_contribution,
        )
        .get("/wealth/contributions/{id}/edit", forms::edit_contribution)
        .post(
            "/wealth/contributions/{id}/edit",
            forms::update_contribution,
        )
        .get(
            "/wealth/contributions/{id}/delete",
            forms::ask_delete_contribution,
        )
        .post(
            "/wealth/contributions/{id}/delete",
            forms::delete_contribution,
        )
        .get("/wealth/assets/{id}", asset::show)
        .get("/wealth/assets/{id}/curve", asset::curve_part)
        .get("/wealth/assets/{id}/price", forms::ask_price)
        .post("/wealth/assets/{id}/price", forms::save_price)
}

fn account_address(id: i64) -> String {
    format!("/wealth/accounts/{id}")
}
