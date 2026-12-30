//! Holdings, and balances typed by hand.

use sqlx::PgConnection;

use super::{Effect, Outcome, Proposable, Verdict};
use crate::{
    db::{
        agent::Values,
        budget::subscriptions::Answer,
        wealth::{
            accounts::{self, Account},
            assets,
            holdings::{self, Holding, Saved},
        },
    },
    web::{
        admin::editor::{Choice, Context, Control, Input},
        error::AppError,
        form::{Fields, FormState},
        page::{Page, read_id},
        wealth::{
            account::{NOTE_LENGTH, balance_values, read_balance},
            forms::{holding_values, read_holding},
        },
    },
};

fn input(page: &Page, name: &'static str, label: &str, control: Control) -> Input {
    Input::labelled(name, page.t(label), control)
}

/// On the pages, the address says which account. Here it is a field, for an addition only.
async fn account_input(
    page: &Page,
    db: &mut PgConnection,
    known: Option<i64>,
    has_holdings: bool,
) -> Result<Input, AppError> {
    let control = if let Some(id) = known {
        let account = accounts::find(db, id).await?.ok_or(AppError::NotFound)?;
        Control::Fixed(account.name)
    } else {
        let accounts = accounts::active(db).await?.into_iter();
        let accounts = accounts.filter(|account| account.has_holdings() == has_holdings);
        let choice = |account: Account| {
            let owner = page.member(&account.owner_name);
            Choice::new(account.id, format!("{owner} \u{b7} {}", account.name))
        };
        Control::Select(accounts.map(choice).collect())
    };
    Ok(input(page, "account", "admin.field.account", control))
}

/// The account chosen for an addition, or why there is none.
async fn read_account(
    page: &Page,
    db: &mut PgConnection,
    fields: &Fields,
    has_holdings: bool,
) -> Result<Result<Account, Verdict>, AppError> {
    let account = match fields.number("account") {
        Some(id) => accounts::find(db, id).await?,
        None => None,
    };
    let account = account.filter(|account| account.has_holdings() == has_holdings);
    Ok(account.ok_or_else(|| {
        let mut verdict = Verdict::default();
        let key = if fields.get("account").is_empty() {
            "form.required"
        } else {
            "form.not_in_list"
        };
        verdict.state.refuse("account", page.t(key));
        verdict
    }))
}

pub(super) struct HoldingForm;

async fn find_holding(
    db: &mut PgConnection,
    key: Option<&str>,
) -> Result<Option<Holding>, AppError> {
    match key {
        Some(key) => Ok(holdings::find(db, read_id(key)?).await?),
        None => Ok(None),
    }
}

impl Proposable for HoldingForm {
    const TITLE: &'static [&'static str] = &["asset", "account", "quantity"];

    async fn inputs(
        page: &Page,
        db: &mut PgConnection,
        key: Option<&str>,
    ) -> Result<Vec<Input>, AppError> {
        let known = find_holding(db, key).await?;
        let account = known.map(|holding| holding.account_id);
        let assets = assets::all(&mut *db).await?.into_iter();
        let assets = assets.map(|asset| Choice::new(asset.id, asset.name));
        Ok(vec![
            account_input(page, db, account, true).await?,
            input(
                page,
                "asset",
                "wealth.asset.one",
                Control::Select(assets.collect()),
            ),
            input(page, "quantity", "wealth.field.quantity", Control::Decimal),
            input(
                page,
                "average_cost",
                "wealth.field.average_cost",
                Control::Decimal,
            )
            .help(page.t("wealth.field.average_cost_help")),
        ])
    }

    async fn find(
        page: &Page,
        db: &mut PgConnection,
        key: &str,
    ) -> Result<Option<FormState>, AppError> {
        let known = find_holding(db, Some(key)).await?;
        Ok(known.map(|holding| {
            let mut form = holding_values(page.lang, &holding);
            form.set("account", holding.account_id.to_string());
            form
        }))
    }

    fn blank(_page: &Page, _proposed: &Values) -> FormState {
        FormState::default()
    }

    async fn check(
        page: &Page,
        db: &mut PgConnection,
        key: Option<&str>,
        fields: &Fields,
    ) -> Result<Verdict, AppError> {
        let known = find_holding(db, key).await?;
        let (account, mut verdict) = match &known {
            Some(holding) => (holding.account_id, Verdict::default()),
            None => match read_account(page, db, fields, true).await? {
                Ok(account) => (account.id, Verdict::default()),
                // The other fields are still checked: every mistake at once.
                Err(verdict) => (0, verdict),
            },
        };
        let id = known.map(|holding| holding.id);
        let (state, _) = read_holding(db, page.lang, account, id, fields).await?;
        for (name, message) in state.errors() {
            verdict.state.refuse(name, message.to_owned());
        }
        Ok(verdict)
    }

    async fn save(
        context: &Context<'_>,
        db: &mut PgConnection,
        key: Option<&str>,
        fields: &Fields,
        _answer: &Answer,
    ) -> Result<Outcome, AppError> {
        let known = find_holding(db, key).await?;
        let account = match (&known, key) {
            (Some(holding), _) => holding.account_id,
            (None, None) => fields.number("account").ok_or(AppError::NotFound)?,
            (None, Some(_)) => return Ok(Outcome::Gone),
        };
        let id = known.map(|holding| holding.id);
        let (_, input) = read_holding(db, context.page.lang, account, id, fields).await?;
        let Some(input) = input else {
            return Ok(Outcome::Gone);
        };
        let saved = match id {
            Some(id) => holdings::update(db, id, &input).await?,
            None => holdings::add(db, account, &input).await?,
        };
        Ok(match saved {
            Saved::Done(id) => Outcome::Done(id.to_string()),
            Saved::Duplicate => Outcome::Duplicate,
        })
    }
}

pub(super) struct BalanceForm;

async fn find_balance(
    db: &mut PgConnection,
    key: Option<&str>,
) -> Result<Option<accounts::ManualBalance>, AppError> {
    match key {
        Some(key) => Ok(accounts::find_balance(db, read_id(key)?).await?),
        None => Ok(None),
    }
}

impl Proposable for BalanceForm {
    const TITLE: &'static [&'static str] = &["account", "balance", "date"];

    async fn inputs(
        page: &Page,
        db: &mut PgConnection,
        key: Option<&str>,
    ) -> Result<Vec<Input>, AppError> {
        let known = find_balance(db, key).await?;
        let account = known.as_ref().map(|balance| balance.account_id);
        let date = known.map_or(Control::Date, |balance| {
            Control::Fixed(page.date(balance.date))
        });
        Ok(vec![
            account_input(page, db, account, false).await?,
            input(page, "balance", "wealth.value", Control::Decimal),
            input(page, "date", "wealth.balance.date", date),
            input(
                page,
                "note",
                "wealth.field.note",
                Control::Text { max: NOTE_LENGTH },
            ),
        ])
    }

    async fn find(
        page: &Page,
        db: &mut PgConnection,
        key: &str,
    ) -> Result<Option<FormState>, AppError> {
        let known = find_balance(db, Some(key)).await?;
        Ok(known.map(|balance| {
            let mut form = balance_values(page.lang, &balance);
            form.set("account", balance.account_id.to_string());
            form
        }))
    }

    fn blank(page: &Page, _proposed: &Values) -> FormState {
        FormState::new([("date", page.now.date().to_string())])
    }

    async fn check(
        page: &Page,
        db: &mut PgConnection,
        key: Option<&str>,
        fields: &Fields,
    ) -> Result<Verdict, AppError> {
        let known = find_balance(db, key).await?;
        let date = known.map(|balance| balance.date);
        let mut verdict = Verdict::default();
        if date.is_none()
            && let Err(refused) = read_account(page, db, fields, false).await?
        {
            verdict = refused;
        }
        let (state, _) = read_balance(page.lang, fields, date);
        for (name, message) in state.errors() {
            verdict.state.refuse(name, message.to_owned());
        }
        Ok(verdict)
    }

    /// A day has one balance: a new one takes the place of the old one.
    async fn effect(
        page: &Page,
        db: &mut PgConnection,
        key: Option<&str>,
        fields: &Fields,
    ) -> Result<Effect, AppError> {
        let (_, input) = read_balance(page.lang, fields, None);
        let (None, Some(account), Some((_, date, _))) = (key, fields.number("account"), input)
        else {
            return Ok(Effect::default());
        };
        let balances = accounts::balances_in(db, account).await?;
        let Some(old) = balances.into_iter().find(|balance| balance.date == date) else {
            return Ok(Effect::default());
        };
        let amount = page.number(old.value);
        let mut replaced = balance_values(page.lang, &old);
        // The date is the same: only the two others are replaced.
        replaced = FormState::new([
            ("balance", replaced.value("balance").to_owned()),
            ("note", replaced.value("note").to_owned()),
        ]);
        Ok(Effect {
            remark: Some(page.with("agent.remark.replaces_balance", "amount", amount)),
            replaced: Some(replaced),
            acts_unchanged: false,
        })
    }

    async fn save(
        context: &Context<'_>,
        db: &mut PgConnection,
        key: Option<&str>,
        fields: &Fields,
        _answer: &Answer,
    ) -> Result<Outcome, AppError> {
        let known = find_balance(db, key).await?;
        let account = match (&known, key) {
            (Some(balance), _) => balance.account_id,
            (None, None) => fields.number("account").ok_or(AppError::NotFound)?,
            (None, Some(_)) => return Ok(Outcome::Gone),
        };
        let date = known.map(|balance| balance.date);
        let (_, input) = read_balance(context.page.lang, fields, date);
        let Some((value, date, note)) = input else {
            return Ok(Outcome::Gone);
        };
        let user_id = context.user_id()?;
        let (id, _) = accounts::save_balance(db, account, date, value, &note, user_id).await?;
        Ok(Outcome::Done(id.to_string()))
    }
}
