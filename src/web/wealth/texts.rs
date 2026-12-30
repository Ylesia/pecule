//! Words and drawings that several wealth pages share.

use jiff::{Timestamp, civil::Date};
use rust_decimal::Decimal;

use super::account_address;
use crate::{
    db::wealth::{accounts::Account, assets::Asset},
    domain::wealth::{
        history::{Period, PriceAge, is_price_stale, price_age},
        kinds::{ContributionKind, PriceSource},
        valuation::{Converted, EURO},
    },
    web::page::Page,
};

impl Page {
    pub fn account_address(&self, id: &i64) -> String {
        account_address(*id)
    }

    pub fn account_kind(&self, account: &Account) -> String {
        self.t(&format!("wealth.account_kind.{}", account.kind.code()))
    }

    pub fn asset_kind(&self, asset: &Asset) -> String {
        self.t(&format!("wealth.asset_kind.{}", asset.kind.code()))
    }

    pub fn contribution_kind(&self, kind: &ContributionKind) -> String {
        self.t(&format!("wealth.contribution_kind.{}", kind.code()))
    }

    /// "3 min ago".
    pub fn price_age(&self, priced_at: &Timestamp) -> String {
        let (key, count) = match price_age(*priced_at, self.now.timestamp()) {
            PriceAge::JustNow => return self.t("wealth.age.just_now"),
            PriceAge::Minutes(count) => ("wealth.age.minutes", count),
            PriceAge::Hours(count) => ("wealth.age.hours", count),
            PriceAge::Days(count) => ("wealth.age.days", count),
        };
        self.with(key, "count", count.to_string())
    }

    pub fn has_stale_price(&self, asset: &Asset) -> bool {
        is_price_stale(asset.is_crypto(), asset.last_price_at, self.now.timestamp())
    }

    /// Where the price shown comes from: "typed by hand", "Yahoo Finance". Empty when unknown.
    pub fn price_origin(&self, asset: &Asset) -> String {
        asset
            .last_price_source
            .map(|source| {
                self.t(match source {
                    PriceSource::Manual => "wealth.price_origin.manual",
                    PriceSource::CoinMarketCap => "wealth.price_origin.coinmarketcap",
                    PriceSource::Yahoo => "wealth.price_origin.yahoo",
                })
            })
            .unwrap_or_default()
    }

    /// Colour of a gain: green from zero on.
    pub fn gain_class(&self, amount: &Decimal) -> &'static str {
        if *amount < Decimal::ZERO {
            "text-danger"
        } else {
            "text-success"
        }
    }

    /// Colour of a change: grey when nothing moved.
    pub fn change_class(&self, amount: &Decimal) -> &'static str {
        if amount.is_zero() {
            "text-body-secondary"
        } else {
            self.gain_class(amount)
        }
    }

    /// "including 500.00 USD \u{2248} 460.00 \u{20ac}".
    pub fn converted(&self, sum: &Converted, currency: &str) -> String {
        self.lang.text_with(
            "wealth.converted",
            &[
                ("original", &self.money_in(sum.original, currency)),
                ("euros", &self.money(sum.eur)),
            ],
        )
    }

    /// Contributions typed after the latest balance.
    pub fn typed_after(&self, amount: &Decimal, currency: &str, date: &Date) -> String {
        self.lang.text_with(
            "wealth.performance.typed_after",
            &[
                ("amount", &self.signed_money_in(amount, currency)),
                ("date", &self.date(date)),
            ],
        )
    }

    /// "\u{2248} +5.2 %/year", or a dash.
    pub fn yearly_return(&self, rate: &Option<Decimal>) -> String {
        match rate {
            Some(_) => self.with(
                "wealth.yearly_return.value",
                "rate",
                self.signed_percentage(rate),
            ),
            None => "\u{2013}".to_owned(),
        }
    }

    pub fn share_percentage(&self, value: &Decimal) -> String {
        self.percentage(&Some(*value))
    }

    /// Next to a field: the euro sign, or the code of another currency.
    pub fn unit<'a>(&self, currency: &'a str) -> &'a str {
        if currency == EURO {
            "\u{20ac}"
        } else {
            currency
        }
    }

    /// "Since the end of June".
    pub fn since_end_of(&self, month: &Date) -> String {
        let name = self.t(&format!("date.month.m{}", month.month()));
        self.with("wealth.dashboard.since_end_of", "month", name)
    }

    /// When the figures were calculated.
    pub fn updated_at(&self) -> String {
        self.lang.text_with(
            "wealth.dashboard.updated_at",
            &[
                ("date", &self.date(self.now.date())),
                ("time", &self.now.strftime("%H:%M").to_string()),
            ],
        )
    }

    /// "7 d", on a button.
    pub fn period_name(&self, period: &Period) -> String {
        self.t(&format!("wealth.period.{}.name", period_key(*period)))
    }

    /// "over 7 days", in a sentence.
    pub fn over_period(&self, period: &Period) -> String {
        self.t(&format!("wealth.period.{}.text", period_key(*period)))
    }
}

const fn period_key(period: Period) -> &'static str {
    match period {
        Period::Week => "week",
        Period::Month => "month",
        Period::Quarter => "quarter",
        Period::Year => "year",
        Period::SinceJanuary => "since_january",
        Period::All => "all",
    }
}
