//! Small forms: holding, contribution, price typed by hand, and the questions before deleting.

use askama::Template;
use axum::{
    Form,
    extract::{Path, Query, State},
    response::Response,
};
use rust_decimal::Decimal;
use sqlx::PgConnection;
use tower_sessions::Session;

use super::{account::FIRST_YEAR, account_address};
use crate::{
    db::wealth::{
        accounts::{self, Account},
        assets::{self, Asset},
        contributions::{self, Conflict, Contribution, ContributionInput},
        holdings::{self, Holding, HoldingInput, Saved},
    },
    domain::wealth::kinds::ContributionKind,
    format::{AMOUNT, PRICE, QUANTITY},
    i18n::Lang,
    state::AppState,
    web::{
        error::AppError,
        flash::{self, Message},
        form::{Fields, FormReader, FormState},
        page::{Page, go_to, read_id, render},
    },
};

const LABEL_LENGTH: usize = 200;

async fn find_account(state: &AppState, id: i64) -> Result<Account, AppError> {
    let account = accounts::find(&state.db, id).await?;
    account.ok_or(AppError::NotFound)
}

/// Says what was done, then goes back to the account.
async fn back_to_account(
    session: &Session,
    account_id: i64,
    text: String,
) -> Result<Response, AppError> {
    flash::add(session, Message::success(text)).await?;
    Ok(go_to(&account_address(account_id)))
}

#[derive(Template)]
#[template(path = "wealth/delete.html")]
struct DeletePage {
    page: Page,
    title_key: &'static str,
    description: String,
    account_id: i64,
}

// ----- Holding -----

#[derive(Template)]
#[template(path = "wealth/holding_form.html")]
struct HoldingPage {
    page: Page,
    account: Account,
    /// None for a new one.
    id: Option<i64>,
    form: FormState,
    assets: Vec<Asset>,
}

async fn show_holding(
    state: &AppState,
    page: Page,
    account: Account,
    id: Option<i64>,
    form: FormState,
) -> Result<Response, AppError> {
    render(&HoldingPage {
        page,
        account,
        id,
        form,
        assets: assets::all(&state.db).await?,
    })
}

/// An account that can receive holdings.
async fn account_with_holdings(state: &AppState, id: &str) -> Result<Account, AppError> {
    let account = find_account(state, read_id(id)?).await?;
    if account.has_holdings() {
        Ok(account)
    } else {
        Err(AppError::NotFound)
    }
}

async fn find_holding(state: &AppState, id: &str) -> Result<Holding, AppError> {
    let holding = holdings::find(&state.db, read_id(id)?).await?;
    holding.ok_or(AppError::NotFound)
}

pub async fn new_holding(
    State(state): State<AppState>,
    page: Page,
    Path(id): Path<String>,
) -> Result<Response, AppError> {
    let account = account_with_holdings(&state, &id).await?;
    show_holding(&state, page, account, None, FormState::default()).await
}

pub async fn edit_holding(
    State(state): State<AppState>,
    page: Page,
    Path(id): Path<String>,
) -> Result<Response, AppError> {
    let holding = find_holding(&state, &id).await?;
    let account = find_account(&state, holding.account_id).await?;
    let form = holding_values(page.lang, &holding);
    show_holding(&state, page, account, Some(holding.id), form).await
}

pub async fn add_holding(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Path(id): Path<String>,
    Form(fields): Form<Fields>,
) -> Result<Response, AppError> {
    let account = account_with_holdings(&state, &id).await?;
    save_holding(&state, page, &session, account, None, &fields).await
}

pub async fn update_holding(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Path(id): Path<String>,
    Form(fields): Form<Fields>,
) -> Result<Response, AppError> {
    let holding = find_holding(&state, &id).await?;
    let account = find_account(&state, holding.account_id).await?;
    save_holding(&state, page, &session, account, Some(holding.id), &fields).await
}

/// The form of a holding that exists.
pub fn holding_values(lang: Lang, holding: &Holding) -> FormState {
    FormState::new([
        ("asset", holding.asset_id.to_string()),
        ("quantity", lang.typed_quantity(holding.quantity)),
        ("average_cost", lang.typed_price(holding.average_cost)),
    ])
}

/// What was typed for a holding of this account. None when a field is wrong.
pub async fn read_holding(
    db: &mut PgConnection,
    lang: Lang,
    account_id: i64,
    id: Option<i64>,
    fields: &Fields,
) -> Result<(FormState, Option<HoldingInput>), AppError> {
    let assets = assets::all(&mut *db).await?;
    let mut form = FormReader::new(lang, fields);
    let asset = form.choice("asset", |typed| {
        assets.iter().find(|asset| asset.id.to_string() == typed)
    });
    let quantity = form.number("quantity", QUANTITY);
    if quantity.is_some_and(|quantity| quantity <= Decimal::ZERO) {
        form.refuse(
            "quantity",
            lang.text("wealth.holding.quantity_not_positive"),
        );
    }
    let average_cost = form.number("average_cost", PRICE);
    if average_cost.is_some_and(|cost| cost < Decimal::ZERO) {
        form.refuse("average_cost", lang.text("wealth.holding.cost_negative"));
    }
    let already_held = holdings::of_accounts(db, &[account_id]).await?;
    let is_duplicate = |asset: &Asset| {
        let mut others = already_held.iter().filter(|other| Some(other.id) != id);
        others.any(|other| other.asset_id == asset.id)
    };
    if asset.is_some_and(is_duplicate) {
        form.refuse("asset", lang.text("wealth.holding.duplicate"));
    }
    let form = form.state;
    let (true, Some(asset), Some(quantity), Some(average_cost)) =
        (form.is_valid(), asset, quantity, average_cost)
    else {
        return Ok((form, None));
    };
    let input = HoldingInput {
        asset_id: asset.id,
        quantity,
        average_cost,
    };
    Ok((form, Some(input)))
}

async fn save_holding(
    state: &AppState,
    page: Page,
    session: &Session,
    account: Account,
    id: Option<i64>,
    fields: &Fields,
) -> Result<Response, AppError> {
    let lang = page.lang;
    let mut db = state.db.acquire().await?;
    let (mut form, input) = read_holding(&mut db, lang, account.id, id, fields).await?;
    drop(db);
    if let Some(input) = input {
        let saved = match id {
            Some(id) => holdings::update(&state.db, id, &input).await?,
            None => holdings::add(&state.db, account.id, &input).await?,
        };
        if matches!(saved, Saved::Done(_)) {
            let asset = assets::find(&state.db, input.asset_id).await?;
            let name = asset.map(|asset| asset.name).unwrap_or_default();
            let text = page.with("wealth.holding.saved", "name", &name);
            return back_to_account(session, account.id, text).await;
        }
        // Added by someone else a moment ago.
        let mut again = FormReader::new(lang, fields);
        again.refuse("asset", lang.text("wealth.holding.duplicate"));
        for name in ["asset", "quantity", "average_cost"] {
            again.state.set(name, fields.get(name).to_owned());
        }
        form = again.state;
    }
    show_holding(state, page, account, id, form).await
}

fn holding_description(page: &Page, holding: &Holding) -> String {
    let values = [
        ("asset", holding.asset_name.as_str()),
        ("account", holding.account_name.as_str()),
    ];
    page.lang.text_with("wealth.holding.description", &values)
}

pub async fn ask_delete_holding(
    State(state): State<AppState>,
    page: Page,
    Path(id): Path<String>,
) -> Result<Response, AppError> {
    let holding = find_holding(&state, &id).await?;
    render(&DeletePage {
        title_key: "wealth.holding.ask_delete",
        description: holding_description(&page, &holding),
        account_id: holding.account_id,
        page,
    })
}

pub async fn delete_holding(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Path(id): Path<String>,
) -> Result<Response, AppError> {
    let holding = find_holding(&state, &id).await?;
    holdings::delete(&state.db, holding.id).await?;
    let text = page.with("wealth.holding.deleted", "name", &holding.asset_name);
    back_to_account(&session, holding.account_id, text).await
}

// ----- Balance typed by hand -----

pub async fn ask_delete_balance(
    State(state): State<AppState>,
    page: Page,
    Path(id): Path<String>,
) -> Result<Response, AppError> {
    let balance = accounts::find_balance(&state.db, read_id(&id)?).await?;
    let balance = balance.ok_or(AppError::NotFound)?;
    let account = find_account(&state, balance.account_id).await?;
    let values = [
        ("account", account.name.as_str()),
        ("date", &page.date(balance.date)),
        ("amount", &page.money_in(balance.value, &account.currency)),
    ];
    render(&DeletePage {
        title_key: "wealth.balance.ask_delete",
        description: page.lang.text_with("wealth.balance.description", &values),
        account_id: account.id,
        page,
    })
}

pub async fn delete_balance(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Path(id): Path<String>,
) -> Result<Response, AppError> {
    let balance = accounts::find_balance(&state.db, read_id(&id)?).await?;
    let balance = balance.ok_or(AppError::NotFound)?;
    accounts::delete_balance(&state.db, balance.id).await?;
    let text = page.with("wealth.balance.deleted", "date", page.date(balance.date));
    back_to_account(&session, balance.account_id, text).await
}

// ----- Contribution -----

#[derive(Template)]
#[template(path = "wealth/contribution_form.html")]
struct ContributionPage {
    page: Page,
    account: Account,
    /// None for a new one.
    id: Option<i64>,
    form: FormState,
}

impl ContributionPage {
    fn kinds(&self) -> &'static [ContributionKind] {
        ContributionKind::ALL
    }
}

async fn find_contribution(state: &AppState, id: &str) -> Result<Contribution, AppError> {
    let contribution = contributions::find(&state.db, read_id(id)?).await?;
    contribution.ok_or(AppError::NotFound)
}

pub async fn new_contribution(
    State(state): State<AppState>,
    page: Page,
    Path(id): Path<String>,
) -> Result<Response, AppError> {
    let account = find_account(&state, read_id(&id)?).await?;
    let form = FormState::new([
        ("kind", ContributionKind::Contribution.code().to_owned()),
        ("date", page.now.date().to_string()),
    ]);
    render(&ContributionPage {
        page,
        account,
        id: None,
        form,
    })
}

pub async fn edit_contribution(
    State(state): State<AppState>,
    page: Page,
    Path(id): Path<String>,
) -> Result<Response, AppError> {
    let known = find_contribution(&state, &id).await?;
    let account = find_account(&state, known.account_id).await?;
    let form = FormState::new([
        ("kind", known.kind.code().to_owned()),
        ("amount", page.lang.typed_price(known.amount.abs())),
        ("date", known.date.to_string()),
        ("label", known.label),
    ]);
    render(&ContributionPage {
        page,
        account,
        id: Some(known.id),
        form,
    })
}

pub async fn add_contribution(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Path(id): Path<String>,
    Form(fields): Form<Fields>,
) -> Result<Response, AppError> {
    let account = find_account(&state, read_id(&id)?).await?;
    save_contribution(&state, page, &session, account, None, &fields).await
}

pub async fn update_contribution(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Path(id): Path<String>,
    Form(fields): Form<Fields>,
) -> Result<Response, AppError> {
    let known = find_contribution(&state, &id).await?;
    let account = find_account(&state, known.account_id).await?;
    save_contribution(&state, page, &session, account, Some(known.id), &fields).await
}

async fn save_contribution(
    state: &AppState,
    page: Page,
    session: &Session,
    account: Account,
    id: Option<i64>,
    fields: &Fields,
) -> Result<Response, AppError> {
    let lang = page.lang;
    let mut form = FormReader::new(lang, fields);
    let kind = form.choice("kind", ContributionKind::from_code);
    let amount = form.number("amount", AMOUNT);
    if amount.is_some_and(|amount| amount <= Decimal::ZERO) {
        form.refuse(
            "amount",
            lang.text("wealth.contribution.amount_not_positive"),
        );
    }
    let date = form.date_from("date", FIRST_YEAR);
    let label = form.text("label", LABEL_LENGTH);

    // The account stays locked from the check to the end.
    let mut tx = state.db.begin().await?;
    if let Some((kind, date)) = kind.zip(date) {
        match contributions::conflict(&mut tx, account.id, id, kind, date).await? {
            Some(Conflict::SecondOpeningAmount) => {
                form.refuse("kind", lang.text("wealth.contribution.second_opening"));
            }
            Some(Conflict::EarlierContribution(first)) => {
                let key = "wealth.contribution.earlier_exists";
                form.refuse("date", page.with(key, "date", page.date(first)));
            }
            Some(Conflict::BeforeOpeningAmount(opening)) => {
                let key = "wealth.contribution.before_opening";
                form.refuse("date", page.with(key, "date", page.date(opening)));
            }
            None => {}
        }
    }
    let form = form.state;
    let (true, Some(kind), Some(amount), Some(date)) = (form.is_valid(), kind, amount, date) else {
        return render(&ContributionPage {
            page,
            account,
            id,
            form,
        });
    };
    let is_withdrawal = kind == ContributionKind::Withdrawal;
    let input = ContributionInput {
        kind,
        amount: if is_withdrawal { -amount } else { amount },
        date,
        label,
    };
    match id {
        Some(id) => contributions::update(&mut tx, id, &input).await?,
        None => {
            let user_id = page.user_id()?;
            contributions::add(&mut tx, account.id, &input, user_id).await?;
        }
    }
    tx.commit().await?;
    let text = lang.text_with(
        "wealth.contribution.saved",
        &[
            ("kind", &page.contribution_kind(&kind)),
            ("date", &page.date(date)),
            ("amount", &page.money_in(amount, &account.currency)),
        ],
    );
    back_to_account(session, account.id, text).await
}

fn contribution_description(page: &Page, account: &Account, contribution: &Contribution) -> String {
    let amount = contribution.amount.abs();
    page.lang.text_with(
        "wealth.contribution.description",
        &[
            ("kind", &page.contribution_kind(&contribution.kind)),
            ("date", &page.date(contribution.date)),
            ("account", &account.name),
            ("amount", &page.money_in(amount, &account.currency)),
        ],
    )
}

pub async fn ask_delete_contribution(
    State(state): State<AppState>,
    page: Page,
    Path(id): Path<String>,
) -> Result<Response, AppError> {
    let contribution = find_contribution(&state, &id).await?;
    let account = find_account(&state, contribution.account_id).await?;
    render(&DeletePage {
        title_key: "wealth.contribution.ask_delete",
        description: contribution_description(&page, &account, &contribution),
        account_id: account.id,
        page,
    })
}

pub async fn delete_contribution(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Path(id): Path<String>,
) -> Result<Response, AppError> {
    let contribution = find_contribution(&state, &id).await?;
    let account = find_account(&state, contribution.account_id).await?;
    contributions::delete(&state.db, contribution.id).await?;
    let description = contribution_description(&page, &account, &contribution);
    let text = page.with("wealth.contribution.deleted", "description", description);
    back_to_account(&session, account.id, text).await
}

// ----- Price typed by hand -----

#[derive(Template)]
#[template(path = "wealth/price_form.html")]
struct PricePage {
    page: Page,
    asset: Asset,
    /// Account to go back to.
    account_id: Option<i64>,
    form: FormState,
}

impl PricePage {
    fn back_address(&self) -> String {
        back_address(self.account_id)
    }

    /// "Latest price: 12.50 EUR, on 21/07/2026 at 10:00."
    fn latest(&self) -> String {
        let Some((price, time)) = self.asset.last_price.zip(self.asset.last_price_at) else {
            return self.page.t("wealth.price.no_dated_price");
        };
        let time = time.to_zoned_datetime(self.page.now.time_zone().clone());
        self.page.lang.text_with(
            "wealth.price.latest",
            &[
                ("price", &self.page.price(price)),
                ("currency", &self.asset.currency),
                ("date", &self.page.date(time.date())),
                ("time", &time.strftime("%H:%M").to_string()),
            ],
        )
    }
}

fn back_address(account_id: Option<i64>) -> String {
    account_id.map_or_else(|| "/wealth".to_owned(), account_address)
}

/// The asset, and the account named by `?account=` when it exists.
async fn asset_and_account(
    state: &AppState,
    id: &str,
    query: &Fields,
) -> Result<(Asset, Option<i64>), AppError> {
    let asset = assets::find(&state.db, read_id(id)?).await?;
    let account = match query.number("account") {
        Some(id) => accounts::find(&state.db, id).await?,
        None => None,
    };
    Ok((
        asset.ok_or(AppError::NotFound)?,
        account.map(|account| account.id),
    ))
}

pub async fn ask_price(
    State(state): State<AppState>,
    page: Page,
    Path(id): Path<String>,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let (asset, account_id) = asset_and_account(&state, &id, &query).await?;
    let price = asset.last_price.map(|price| page.lang.typed_price(price));
    let form = FormState::new([("price", price.unwrap_or_default())]);
    render(&PricePage {
        page,
        asset,
        account_id,
        form,
    })
}

pub async fn save_price(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Path(id): Path<String>,
    Query(query): Query<Fields>,
    Form(fields): Form<Fields>,
) -> Result<Response, AppError> {
    let (asset, account_id) = asset_and_account(&state, &id, &query).await?;
    let mut form = FormReader::new(page.lang, &fields);
    let price = form.number("price", PRICE);
    if price.is_some_and(|price| price < Decimal::ZERO) {
        form.refuse("price", page.t("wealth.price.negative"));
    }
    let form = form.state;
    let (true, Some(price)) = (form.is_valid(), price) else {
        return render(&PricePage {
            page,
            asset,
            account_id,
            form,
        });
    };
    assets::type_price(&state.db, asset.id, price, page.now.timestamp()).await?;
    let values = [
        ("name", asset.name.as_str()),
        ("price", &page.price(price)),
        ("currency", asset.currency.as_str()),
    ];
    let text = page.lang.text_with("wealth.price.saved", &values);
    flash::add(&session, Message::success(text)).await?;
    Ok(go_to(&back_address(account_id)))
}
