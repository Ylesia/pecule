//! Administration: settings, then a page for each kind of object. Everything here is for the
//! administrators only: `RouteSet::admin` sees to it.

mod agents;
pub(crate) mod budget;
pub(crate) mod editor;
mod export;
mod history;
mod icons;
mod list;
pub(crate) mod lists;
mod people;
mod settings;
pub(crate) mod tax_parameters;
pub(crate) mod wealth;

pub use tax_parameters::TaxParameters;

use super::{page::Page, routes::RouteSet};
use editor::{Editor, add_routes};

pub fn routes() -> RouteSet {
    let mut routes = RouteSet::admin()
        .get("/admin", settings::show)
        .post("/admin", settings::submit)
        .get("/admin/budget-entries", lists::budget_entries)
        .post("/admin/budget-entries/{id}/restore", lists::restore_entry)
        .get("/admin/holdings", lists::holdings)
        .get("/admin/balances", lists::balances)
        .get("/admin/contributions", lists::contributions)
        .get("/admin/prices", lists::prices)
        .get(history::RESET, history::ask_reset)
        .post(history::RESET, history::reset)
        .get("/admin/price-updates", lists::price_updates)
        .get("/admin/price-updates/{id}", lists::price_update)
        .get("/admin/price-incidents", lists::price_incidents)
        .get("/admin/scenarios", lists::scenarios)
        .post(tax_parameters::COPY, tax_parameters::copy)
        .get("/admin/changes", lists::changes)
        .get("/admin/logins", lists::login_log)
        .post("/admin/logins/{id}/unlock", lists::unlock_login)
        .get(agents::CALLS, agents::calls)
        .get(agents::PROPOSALS, agents::list_proposals)
        .post(agents::APPROVE_SEVERAL, agents::approve_several)
        .get(agents::PROPOSAL, agents::proposal)
        .post(agents::APPROVE, agents::approve)
        .get(agents::EDIT, agents::ask_edit)
        .post(agents::EDIT, agents::edit)
        .get(agents::DELETE, agents::ask_delete)
        .post(agents::DELETE, agents::delete)
        .get("/export", export::show)
        .post("/export", export::download);
    routes = add_routes::<people::Users>(routes);
    routes = add_routes::<people::Members>(routes);
    routes = add_routes::<budget::Groups>(routes);
    routes = add_routes::<budget::Categories>(routes);
    routes = add_routes::<budget::RecurringEntries>(routes);
    routes = add_routes::<icons::Subscriptions>(routes);
    routes = add_routes::<icons::DefaultIcons>(routes);
    routes = add_routes::<wealth::Accounts>(routes);
    routes = add_routes::<wealth::Assets>(routes);
    routes = add_routes::<wealth::ExchangeRates>(routes);
    routes = add_routes::<history::DailyPrices>(routes);
    routes = add_routes::<history::Snapshots>(routes);
    routes = add_routes::<agents::AgentTokens>(routes);
    add_routes::<TaxParameters>(routes)
}

/// Pages that write in the change log.
const SUBJECTS_WITH_CHANGES: &[&str] = &[
    settings::SUBJECT,
    people::Users::SUBJECT,
    people::Members::SUBJECT,
    budget::Groups::SUBJECT,
    budget::Categories::SUBJECT,
    budget::RecurringEntries::SUBJECT,
    icons::Subscriptions::SUBJECT,
    "budget_entries",
    wealth::Accounts::SUBJECT,
    wealth::Assets::SUBJECT,
    icons::DefaultIcons::SUBJECT,
    history::DailyPrices::SUBJECT,
    history::Snapshots::SUBJECT,
    wealth::ExchangeRates::SUBJECT,
    TaxParameters::SUBJECT,
    agents::AgentTokens::SUBJECT,
    crate::agent::proposals::SUBJECT,
    "logins",
    "export",
];

/// Links of the first page: the title of a part, then the name and the address of its pages.
struct Part {
    title_key: &'static str,
    pages: Vec<(&'static str, &'static str)>,
}

fn parts(page: &Page) -> Vec<Part> {
    let mut parts = vec![
        Part {
            title_key: "admin.part.household",
            pages: vec![
                (people::Users::SUBJECT, people::Users::PATHS.list),
                (people::Members::SUBJECT, people::Members::PATHS.list),
            ],
        },
        Part {
            title_key: "module.budget",
            pages: vec![
                (budget::Groups::SUBJECT, budget::Groups::PATHS.list),
                (budget::Categories::SUBJECT, budget::Categories::PATHS.list),
                (
                    budget::RecurringEntries::SUBJECT,
                    budget::RecurringEntries::PATHS.list,
                ),
                (
                    icons::Subscriptions::SUBJECT,
                    icons::Subscriptions::PATHS.list,
                ),
                ("budget_entries", "/admin/budget-entries"),
            ],
        },
        Part {
            title_key: "module.wealth",
            pages: vec![
                (wealth::Accounts::SUBJECT, wealth::Accounts::PATHS.list),
                (wealth::Assets::SUBJECT, wealth::Assets::PATHS.list),
                ("holdings", "/admin/holdings"),
                ("balances", "/admin/balances"),
                ("contributions", "/admin/contributions"),
                (history::Snapshots::SUBJECT, history::Snapshots::PATHS.list),
                (
                    icons::DefaultIcons::SUBJECT,
                    icons::DefaultIcons::PATHS.list,
                ),
            ],
        },
        Part {
            title_key: "admin.part.prices",
            pages: vec![
                ("prices", "/admin/prices"),
                (
                    history::DailyPrices::SUBJECT,
                    history::DailyPrices::PATHS.list,
                ),
                (
                    wealth::ExchangeRates::SUBJECT,
                    wealth::ExchangeRates::PATHS.list,
                ),
                ("price_updates", "/admin/price-updates"),
                ("price_incidents", "/admin/price-incidents"),
            ],
        },
    ];
    if page.waiting_proposals.is_some() {
        parts.push(Part {
            title_key: "admin.part.agents",
            pages: vec![
                (crate::agent::proposals::SUBJECT, agents::PROPOSALS),
                (
                    agents::AgentTokens::SUBJECT,
                    agents::AgentTokens::PATHS.list,
                ),
                ("agent_calls", agents::CALLS),
            ],
        });
    }
    if page.modules.fields().iter().any(|(_, _, is_on)| *is_on) {
        parts.push(Part {
            title_key: "admin.modules",
            pages: vec![
                (TaxParameters::SUBJECT, TaxParameters::PATHS.list),
                ("scenarios", "/admin/scenarios"),
            ],
        });
    }
    parts.push(Part {
        title_key: "admin.part.follow_up",
        pages: vec![
            ("changes", "/admin/changes"),
            ("logins", "/admin/logins"),
            ("export", "/export"),
        ],
    });
    parts
}
