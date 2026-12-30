use askama::{Template, filters::Safe};
use axum::{
    extract::FromRequestParts,
    http::{HeaderMap, request::Parts},
    response::{Html, IntoResponse, Redirect, Response},
};

use jiff::{Timestamp, ZonedDateTime, civil::Date};
use rust_decimal::Decimal;

use super::{assets, error::AppError, flash::Message, icons};
use crate::{
    db::users::CurrentUser,
    domain::{budget::savings_rate_tone, money::round},
    format::read_number,
    i18n::Lang,
    modules::{Module, ModuleSwitches},
};

/// A small value, given as it is or behind any number of `&`: templates add some of their own.
pub trait Plain<T> {
    fn plain(self) -> T;
}

macro_rules! plain {
    ($($kind:ty),+) => { $(impl Plain<$kind> for $kind {
        fn plain(self) -> $kind {
            self
        }
    })+ };
}
plain!(Date, Decimal, usize);

impl<T, V: Plain<T> + Copy> Plain<T> for &V {
    fn plain(self) -> T {
        (*self).plain()
    }
}

/// What every page needs: language, user, menu. Filled by `gate`, received by the handlers.
#[derive(Clone)]
pub struct Page {
    pub lang: Lang,
    pub modules: ModuleSwitches,
    pub setup_done: bool,
    pub user: Option<CurrentUser>,
    /// Module of the page, highlighted in the menu.
    pub section: Option<Module>,
    pub csrf_token: String,
    pub path: String,
    /// When the page is made, in the time zone of the household.
    pub now: ZonedDateTime,
    /// Results of the previous action, shown once.
    pub messages: Vec<Message>,
    /// Proposals of the agents to look at. None for a page that does not tell it: for another
    /// user than an administrator, or when the access of the agents is off.
    pub waiting_proposals: Option<i64>,
}

impl Page {
    /// Who acts. The gate lets nobody else reach a page that needs it.
    pub fn user_id(&self) -> Result<i64, AppError> {
        self.user
            .as_ref()
            .map(|user| user.id)
            .ok_or(AppError::Forbidden)
    }

    pub fn is_admin(&self) -> bool {
        self.user.as_ref().is_some_and(|user| user.is_admin)
    }

    pub fn t(&self, key: &str) -> String {
        self.lang.text(key)
    }

    /// Text of `key`, where `%{name}` is replaced.
    pub fn with(&self, key: &str, name: &str, value: impl AsRef<str>) -> String {
        self.lang.text_with(key, &[(name, value.as_ref())])
    }

    pub fn count(&self, key: &str, count: impl Plain<usize>) -> String {
        self.lang.count(key, count.plain())
    }

    pub fn money(&self, value: impl Plain<Decimal>) -> String {
        self.lang.money(value.plain())
    }

    pub fn signed_money(&self, value: impl Plain<Decimal>) -> String {
        self.lang.signed_money(value.plain())
    }

    pub fn month_year(&self, month: impl Plain<Date>) -> String {
        self.lang.month_year(month.plain())
    }

    pub fn month_title(&self, month: impl Plain<Date>) -> String {
        self.lang.month_title(month.plain())
    }

    pub fn short_month(&self, month: &Date) -> String {
        self.lang.short_month(*month)
    }

    pub fn date(&self, date: impl Plain<Date>) -> String {
        self.lang.short_date(date.plain())
    }

    pub fn date_time(&self, time: &Timestamp) -> String {
        let time = time.to_zoned_datetime(self.now.time_zone().clone());
        self.lang.short_date_time(&time)
    }

    /// "500,00 USD".
    pub fn money_in(&self, value: impl Plain<Decimal>, currency: &str) -> String {
        self.lang.money_in(value.plain(), currency)
    }

    pub fn signed_money_in(&self, value: impl Plain<Decimal>, currency: &str) -> String {
        self.lang.signed_money_in(value.plain(), currency)
    }

    pub fn quantity(&self, value: impl Plain<Decimal>) -> String {
        self.lang.quantity(value.plain())
    }

    /// Rounded to be read, without its currency.
    pub fn price(&self, value: impl Plain<Decimal>) -> String {
        self.lang.price(value.plain())
    }

    /// With all its decimals.
    pub fn exact_price(&self, value: impl Plain<Decimal>) -> String {
        self.lang.exact_price(value.plain())
    }

    pub fn price_in(&self, value: impl Plain<Decimal>, currency: &str) -> String {
        self.lang.price_in(value.plain(), currency)
    }

    pub fn signed_percentage(&self, value: &Option<Decimal>) -> String {
        self.lang.signed_percentage(*value)
    }

    /// "2026-12", in the addresses and the fields.
    pub fn month_code(&self, month: impl Plain<Date>) -> String {
        month_code(month.plain())
    }

    /// Without the euro sign, for the tables.
    pub fn number(&self, value: impl Plain<Decimal>) -> String {
        self.lang.number(value.plain())
    }

    /// For the narrow cells of the year page: no cents from 100 on.
    pub fn short_number(&self, value: impl Plain<Decimal>) -> String {
        self.lang.short_number(value.plain())
    }

    /// For the field of a form.
    pub fn typed_amount(&self, value: impl Plain<Decimal>) -> String {
        self.lang.typed_amount(value.plain())
    }

    pub fn percentage(&self, value: &Option<Decimal>) -> String {
        self.lang.percentage(*value)
    }

    /// "15,65 %" with two decimals.
    pub fn percent(&self, value: impl Plain<Decimal>, decimals: u32) -> String {
        self.lang.percent(value.plain(), decimals)
    }

    /// 0.4525 gives "45,25 %".
    pub fn rate(&self, fraction: impl Plain<Decimal>) -> String {
        self.lang.rate(fraction.plain())
    }

    /// Rounded to the euro.
    pub fn whole_money(&self, value: impl Plain<Decimal>) -> String {
        self.lang.whole_money(value.plain())
    }

    /// Colour of a savings rate: "tone-0" is red, "tone-12" is green.
    pub fn rate_class(&self, value: &Option<Decimal>) -> String {
        let hue = savings_rate_tone(*value).unwrap_or_default();
        format!("tone-{}", round(hue / Decimal::TEN, 0).normalize())
    }

    /// The exact amount of a cell that [`Page::short_number`] rounds, or nothing.
    pub fn exact_amount(&self, value: &Option<Decimal>) -> String {
        self.lang.exact_amount(*value)
    }

    /// Name of a member. The shared one has none: it follows the language.
    pub fn member(&self, name: &Option<String>) -> String {
        name.clone().unwrap_or_else(|| self.t("member.shared"))
    }

    pub fn icon(&self, name: &str) -> Safe<String> {
        icons::icon(name)
    }

    pub fn asset(&self, path: &str) -> String {
        asset(path)
    }

    pub fn all_modules(&self) -> [Module; 5] {
        Module::ALL
    }

    pub fn languages(&self) -> [Lang; 2] {
        Lang::ALL
    }

    pub fn is_enabled(&self, module: &Module) -> bool {
        self.modules.is_enabled(*module)
    }

    pub fn is_current(&self, module: &Module) -> bool {
        self.section == Some(*module)
    }
}

impl<S: Sync> FromRequestParts<S> for Page {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, AppError> {
        parts
            .extensions
            .get::<Self>()
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("page opened without going through the gate").into())
    }
}

pub fn month_code(month: Date) -> String {
    format!("{:04}-{:02}", month.year(), month.month())
}

/// Address of a file of `static/`. It changes with the files, so browsers can keep them.
pub fn asset(path: &str) -> String {
    format!("/static/{}/{path}", assets::version())
}

pub fn render(template: &impl Template) -> Result<Response, AppError> {
    Ok(Html(template.render()?).into_response())
}

pub fn go_to(address: &str) -> Response {
    Redirect::to(address).into_response()
}

pub fn is_htmx(headers: &HeaderMap) -> bool {
    headers.contains_key("hx-request")
}

/// Number of an object in an address.
pub fn read_id(text: &str) -> Result<i64, AppError> {
    read_number(text).ok_or(AppError::NotFound)
}
