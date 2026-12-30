use askama::Template;
use axum::{extract::State, response::Response};

use super::{
    error::AppError,
    income_tax, loan,
    page::{Page, render},
    rental,
};
use crate::{
    db::{
        budget::entries::{self, BudgetEntry},
        scenarios,
        wealth::history::Scope,
    },
    domain::{
        budget::{Entry, Status, month_totals},
        wealth::history::Period,
    },
    modules::Module,
    state::AppState,
    wealth::{Wealth, wealth_curve},
};

/// A figure and its details, both empty when there is nothing to tell.
type Figure = Result<(String, Vec<String>), AppError>;

/// A module and its latest figure, the same as on its own page. Without data, only its name.
struct Tile {
    module: Module,
    figure: String,
    details: Vec<String>,
}

#[derive(Template)]
#[template(path = "home.html")]
struct HomePage {
    page: Page,
    hello: String,
    today: String,
    tiles: Vec<Tile>,
}

pub async fn show(State(state): State<AppState>, page: Page) -> Result<Response, AppError> {
    let name = page.user.as_ref().map_or("", |user| &user.display_name);
    let mut tiles = Vec::new();
    for module in Module::ALL {
        let (figure, details) = match module {
            // A module that is off gives no figure.
            _ if !page.modules.is_enabled(module) => Default::default(),
            Module::Wealth => wealth_figure(&state, &page).await?,
            Module::Budget => budget_figure(&state, &page).await?,
            Module::Rental => rental_figure(&state, &page).await?,
            Module::IncomeTax => income_tax_figure(&state, &page).await?,
            Module::Loan => loan_figure(&state, &page).await?,
        };
        tiles.push(Tile {
            module,
            figure,
            details,
        });
    }
    render(&HomePage {
        hello: page.lang.text_with("home.hello", &[("name", name)]),
        today: page.lang.text_with(
            "home.today",
            &[("date", &page.lang.long_date(state.today()))],
        ),
        tiles,
        page,
    })
}

/// Total of the household, and its change over the default period.
async fn wealth_figure(state: &AppState, page: &Page) -> Figure {
    let today = state.today();
    let wealth = Wealth::load(&state.db, today).await?;
    if wealth.members.is_empty() {
        return Ok(Default::default());
    }
    let total = &wealth.total;
    let period = Period::default();
    let start = period.start(today);
    let curve = wealth_curve(&state.db, total, Scope::Household, start, today).await?;
    let mut details = Vec::new();
    if let Some(change) = &curve.change {
        let since = if change.is_fallback {
            page.with(
                "wealth.since_date",
                "date",
                page.date(change.reference_date),
            )
        } else {
            page.over_period(&period)
        };
        let amount = page.signed_money(change.amount);
        let mention = page.t("wealth.curve.with_contributions");
        details.push(format!("{amount} {since}, {mention}"));
    }
    if !total.is_complete() {
        details.push(page.t("home.partial_total"));
    } else if curve.incomplete_count() > 0 {
        details.push(page.t("home.partial_change"));
    }
    Ok((page.money(total.total_eur), details))
}

/// What is left to live on this month. Expected entries do not count: they are told.
async fn budget_figure(state: &AppState, page: &Page) -> Figure {
    let today = state.today();
    let mut db = state.db.acquire().await?;
    let entries: Vec<Entry> = entries::of_month(&mut db, today.first_of_month(), today)
        .await?
        .iter()
        .map(BudgetEntry::for_totals)
        .collect();
    if entries.is_empty() {
        return Ok(Default::default());
    }
    let mut details = vec![page.with("home.left_to_live_on", "month", page.month_year(today))];
    let expected = entries
        .iter()
        .filter(|entry| entry.status == Status::Expected);
    let expected = expected.count();
    if expected > 0 {
        details.push(page.count("home.to_confirm", expected));
    }
    let totals = month_totals(&entries, false);
    Ok((page.money(totals.left_to_live_on), details))
}

/// The figures of the simulators come from the scenario changed last. One that cannot be
/// calculated leaves only the name of the module.
async fn rental_figure(state: &AppState, page: &Page) -> Figure {
    let Some(scenario) = scenarios::latest(&state.db, Module::Rental).await? else {
        return Ok(Default::default());
    };
    let known = rental::Known::load(state).await?;
    let simulation = known.simulate(page, &scenario).ok();
    let best = simulation.as_ref().and_then(|simulation| simulation.best());
    Ok(best.map_or_else(Default::default, |best| {
        let amount = page.signed_money(best.cash_flow_after_tax);
        (
            page.with("home.per_month", "amount", amount),
            vec![page.with("home.latest_scenario", "name", &scenario.name)],
        )
    }))
}

async fn income_tax_figure(state: &AppState, page: &Page) -> Figure {
    let Some(scenario) = scenarios::latest(&state.db, Module::IncomeTax).await? else {
        return Ok(Default::default());
    };
    let known = income_tax::load(state, page).await?;
    let simulation = income_tax::simulate_scenario(page, &scenario, &known).ok();
    Ok(simulation.map_or_else(Default::default, |simulation| {
        let year = income_tax::year_of(&scenario);
        (
            page.whole_money(simulation.result().rounded_total()),
            vec![page.with("home.latest_scenario_year", "year", year)],
        )
    }))
}

async fn loan_figure(state: &AppState, page: &Page) -> Figure {
    let Some(scenario) = scenarios::latest(&state.db, Module::Loan).await? else {
        return Ok(Default::default());
    };
    let parameters = loan::parameters(state).await?;
    let simulation = loan::simulate_scenario(page, &scenario, &parameters);
    Ok(simulation.map_or_else(Default::default, |simulation| {
        let amount = page.money(simulation.loan.total_monthly_payment());
        (
            page.with("home.per_month", "amount", amount),
            vec![page.with("home.latest_scenario", "name", &scenario.name)],
        )
    }))
}
