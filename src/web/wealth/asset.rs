//! Page of an asset: its price or the value held, with their curve, and what is held of it.

use askama::Template;
use axum::{
    extract::{Path, Query, State},
    response::Response,
};

use super::curve::{Address, Choice, ChosenPeriod, CurveInput, CurveView, Unit};
use crate::{
    db::wealth::assets,
    domain::wealth::valuation::EURO,
    state::AppState,
    wealth::AssetHoldings,
    web::{
        error::AppError,
        form::Fields,
        page::{Page, read_id, render},
    },
};

struct AssetView {
    held: AssetHoldings,
    curve: CurveView,
    /// Price, or value held.
    choices: Vec<Choice>,
    shows_value: bool,
}

impl AssetView {
    fn is_in_euros(&self) -> bool {
        self.held.asset.currency == EURO
    }

    async fn load(
        state: &AppState,
        page: &Page,
        id: &str,
        query: &Fields,
    ) -> Result<Self, AppError> {
        let db = &state.db;
        let asset = assets::find(db, read_id(id)?).await?;
        let held = AssetHoldings::load(db, asset.ok_or(AppError::NotFound)?).await?;
        let today = page.now.date();
        let period = ChosenPeriod::read(query, today);
        let shows_value = query.get("view") == "value";
        let page_address = format!("/wealth/assets/{}", held.asset.id);
        let view = if shows_value { "value" } else { "price" };
        let address = Address::new(
            page_address.clone(),
            format!("{page_address}/curve"),
            vec![
                ("period", period.period.code().to_owned()),
                ("view", view.to_owned()),
            ],
        );
        let choices = address.choices(
            "view",
            vec![
                ("price".to_owned(), page.t("wealth.price.one")),
                ("value".to_owned(), page.t("wealth.asset.my_value")),
            ],
        );
        let input = CurveInput {
            title: page.t("wealth.curve.asset_title"),
            address,
            target: "#curve",
            period,
            contributions: &[],
            contributions_note: String::new(),
            curve: if shows_value {
                held.value_curve(db, period.start, today).await?
            } else {
                held.price_curve(db, period.start, today).await?
            },
            unit: if shows_value {
                Unit::Euros
            } else {
                Unit::Price(&held.asset.currency)
            },
            ends_now: if shows_value {
                held.value_eur.is_some()
            } else {
                held.asset.last_price.is_some()
            },
            average_cost: held.average_cost.filter(|_| !shows_value),
            // A purchase or a sale would make a percentage of the value misleading.
            shows_percentage: !shows_value,
            mention: if shows_value {
                page.t("wealth.curve.with_trades")
            } else {
                String::new()
            },
        };
        Ok(Self {
            curve: CurveView::new(page, input)?,
            choices,
            shows_value,
            held,
        })
    }
}

#[derive(Template)]
#[template(path = "wealth/asset.html")]
struct AssetPage {
    page: Page,
    view: AssetView,
}

#[derive(Template)]
#[template(path = "wealth/asset_part.html")]
struct AssetPart {
    page: Page,
    view: AssetView,
}

pub async fn show(
    State(state): State<AppState>,
    page: Page,
    Path(id): Path<String>,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let view = AssetView::load(&state, &page, &id, &query).await?;
    render(&AssetPage { page, view })
}

pub async fn curve_part(
    State(state): State<AppState>,
    page: Page,
    Path(id): Path<String>,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let view = AssetView::load(&state, &page, &id, &query).await?;
    render(&AssetPart { page, view })
}
