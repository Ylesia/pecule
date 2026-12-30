//! Page of an account: value, curve, then holdings or typed balances, and contributions.

use askama::Template;
use axum::{
    Form,
    extract::{Path, Query, State},
    response::Response,
};
use jiff::civil::Date;
use rust_decimal::Decimal;
use tower_sessions::Session;

use super::{
    account_address,
    curve::{Address, ChosenPeriod, CurveInput, CurveView, Unit},
};
use crate::{
    db::wealth::{
        accounts::{self, Account, ManualBalance},
        assets,
        contributions::Contribution,
        history::Scope,
    },
    domain::wealth::{
        performance::{SinceStart, annualised_return, since_start},
        valuation::EURO,
    },
    format::AMOUNT,
    i18n::Lang,
    state::AppState,
    wealth::{ValuedAccount, add_price_changes, value_accounts, wealth_curve},
    web::{
        error::AppError,
        flash::{self, Message},
        form::{Fields, FormReader, FormState},
        page::{Page, go_to, read_id, render},
    },
};

pub const NOTE_LENGTH: usize = 200;
/// Contributions and balances can be much older than the application.
pub const FIRST_YEAR: i16 = 1900;

/// Form of a balance typed by hand.
struct BalanceForm {
    state: FormState,
    /// The balance being corrected: its date does not change.
    edited: Option<ManualBalance>,
}

struct AccountView {
    valued: ValuedAccount,
    curve: CurveView,
    /// Money put in and taken back, against the value of today. Only for an account with holdings.
    since_start: Option<SinceStart>,
    /// The contributions cannot be converted to euros.
    is_rate_missing: bool,
    /// Yearly rate of an account whose value is typed by hand.
    annualised_return: Option<Decimal>,
    today: Date,
}

impl AccountView {
    fn account(&self) -> &Account {
        &self.valued.account
    }

    fn is_in_euros(&self) -> bool {
        self.account().currency == EURO
    }

    /// Date of the latest balance typed by hand.
    fn balance_date(&self) -> Option<Date> {
        let latest = self.valued.manual().and_then(|manual| manual.latest);
        latest.map(|(date, _)| date)
    }

    /// Why a contribution is not in the figures, or nothing.
    fn left_out(&self, page: &Page, contribution: &Contribution) -> String {
        if self
            .balance_date()
            .is_some_and(|date| contribution.date > date)
        {
            page.t("wealth.contribution.after_balance")
        } else if self.account().has_holdings() && contribution.date > self.today {
            page.t("wealth.contribution.upcoming")
        } else {
            String::new()
        }
    }

    async fn load(
        state: &AppState,
        page: &Page,
        account: Account,
        query: &Fields,
    ) -> Result<Self, AppError> {
        let db = &state.db;
        let today = page.now.date();
        let rates = assets::latest_rates(db).await?.rates;
        let mut valued = value_accounts(db, vec![account], &rates, today).await?;
        let period = ChosenPeriod::read(query, today);
        add_price_changes(db, valued.iter_mut(), &rates, period.start, today).await?;
        let valued = valued.pop().ok_or(AppError::NotFound)?;
        let account = &valued.account;
        let contributions = valued.contributions_in_eur(&rates);
        let page_address = account_address(account.id);
        let scope = Scope::Account(account.id);
        let curve = CurveView::new(
            page,
            CurveInput {
                title: page.t("wealth.curve.account_title"),
                address: Address::new(
                    page_address.clone(),
                    format!("{page_address}/curve"),
                    vec![("period", period.period.code().to_owned())],
                ),
                target: "#curve",
                period,
                curve: wealth_curve(db, &valued.valuation, scope, period.start, today).await?,
                unit: Unit::Euros,
                ends_now: true,
                average_cost: None,
                contributions: contributions.as_deref().unwrap_or_default(),
                contributions_note: if account.currency == EURO {
                    String::new()
                } else {
                    page.with("wealth.curve.converted_note", "currency", &account.currency)
                },
                shows_percentage: true,
                mention: page.t("wealth.curve.with_contributions"),
            },
        )?;
        let performance = valued.manual().map(|manual| &manual.performance);
        Ok(Self {
            since_start: contributions
                .as_deref()
                .filter(|_| account.has_holdings())
                .and_then(|contributions| {
                    let value = &valued.valuation;
                    since_start(contributions, value.total_eur, value.is_complete(), today)
                }),
            is_rate_missing: contributions.is_none(),
            annualised_return: performance.and_then(|performance| {
                let latest = valued.manual().and_then(|manual| manual.latest);
                annualised_return(
                    &performance.counted,
                    latest.map(|(date, _)| date),
                    latest.map(|(_, value)| value),
                )
            }),
            curve,
            valued,
            today,
        })
    }
}

#[derive(Template)]
#[template(path = "wealth/account.html")]
struct AccountPage {
    page: Page,
    view: AccountView,
    form: BalanceForm,
}

#[derive(Template)]
#[template(path = "wealth/account_part.html")]
struct CurvePart {
    page: Page,
    view: AccountView,
}

async fn find(state: &AppState, id: &str) -> Result<Account, AppError> {
    let account = accounts::find(&state.db, read_id(id)?).await?;
    account.ok_or(AppError::NotFound)
}

/// The balance named by `?balance=`, when it is one of this account.
async fn edited_balance(
    state: &AppState,
    account: &Account,
    query: &Fields,
) -> Result<Option<ManualBalance>, AppError> {
    let Some(id) = query.number("balance").filter(|_| !account.has_holdings()) else {
        return Ok(None);
    };
    let balance = accounts::find_balance(&state.db, id).await?;
    Ok(balance.filter(|balance| balance.account_id == account.id))
}

pub async fn show(
    State(state): State<AppState>,
    page: Page,
    Path(id): Path<String>,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let account = find(&state, &id).await?;
    let edited = edited_balance(&state, &account, &query).await?;
    let form = match &edited {
        Some(balance) => balance_values(page.lang, balance),
        None => FormState::new([("date", page.now.date().to_string())]),
    };
    let view = AccountView::load(&state, &page, account, &query).await?;
    render(&AccountPage {
        page,
        view,
        form: BalanceForm {
            state: form,
            edited,
        },
    })
}

/// The figure and the curve, then what follows the period: the forms are left alone, so nothing
/// typed is lost.
pub async fn curve_part(
    State(state): State<AppState>,
    page: Page,
    Path(id): Path<String>,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let account = find(&state, &id).await?;
    let view = AccountView::load(&state, &page, account, &query).await?;
    render(&CurvePart { page, view })
}

/// The form of a balance that exists.
pub fn balance_values(lang: Lang, balance: &ManualBalance) -> FormState {
    FormState::new([
        ("balance", lang.typed_price(balance.value)),
        ("date", balance.date.to_string()),
        ("note", balance.note.clone()),
    ])
}

/// What was typed: value, date and note. None when a field is wrong. `fixed_date` tells which
/// balance is corrected: the date sent is then ignored.
pub fn read_balance(
    lang: Lang,
    fields: &Fields,
    fixed_date: Option<Date>,
) -> (FormState, Option<(Decimal, Date, String)>) {
    let mut form = FormReader::new(lang, fields);
    let value = form.number("balance", AMOUNT);
    let date = match fixed_date {
        Some(date) => {
            form.state.set("date", date.to_string());
            Some(date)
        }
        None => form.date_from("date", FIRST_YEAR),
    };
    let note = form.text("note", NOTE_LENGTH);
    let form = form.state;
    let input = value.zip(date).filter(|_| form.is_valid());
    (form, input.map(|(value, date)| (value, date, note)))
}

/// A new balance, or the correction of `?balance=`. A date already typed gets the new value.
pub async fn save_balance(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Path(id): Path<String>,
    Query(query): Query<Fields>,
    Form(fields): Form<Fields>,
) -> Result<Response, AppError> {
    let account = find(&state, &id).await?;
    if account.has_holdings() {
        return Err(AppError::NotFound);
    }
    let edited = edited_balance(&state, &account, &query).await?;
    let fixed_date = edited.as_ref().map(|balance| balance.date);
    let (form, input) = read_balance(page.lang, &fields, fixed_date);
    let Some((value, date, note)) = input else {
        let view = AccountView::load(&state, &page, account, &query).await?;
        return render(&AccountPage {
            page,
            view,
            form: BalanceForm {
                state: form,
                edited,
            },
        });
    };
    let user_id = page.user_id()?;
    let (_, is_new) =
        accounts::save_balance(&state.db, account.id, date, value, &note, user_id).await?;
    let key = if is_new {
        "wealth.balance.saved"
    } else {
        "wealth.balance.replaced"
    };
    flash::add(
        &session,
        Message::success(page.lang.text_with(
            key,
            &[
                ("date", &page.date(date)),
                ("amount", &page.money_in(value, &account.currency)),
            ],
        )),
    )
    .await?;
    Ok(go_to(&account_address(account.id)))
}
