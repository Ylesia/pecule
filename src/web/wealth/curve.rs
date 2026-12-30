//! What the pages show around a curve: buttons, change over the period, table of the values.
//! The browser only draws: every figure and every text comes from here.

use askama::filters::Safe;
use jiff::civil::Date;
use rust_decimal::Decimal;
use serde::Serialize;

use crate::{
    domain::{
        dates::days_between,
        wealth::{
            history::{Curve, Period},
            performance::{Contribution, invested_capital},
            valuation::EURO,
        },
    },
    i18n::Lang,
    web::{error::AppError, form::Fields, page::Page, simulator::embedded_json},
};

/// The same request for the whole page, and for the part that HTMX replaces.
pub struct Link {
    pub page: String,
    pub part: String,
}

/// Address of a page with a curve, and the choices it keeps from one click to the next.
#[derive(Clone)]
pub struct Address {
    page: String,
    part: String,
    pub parameters: Vec<(&'static str, String)>,
}

impl Address {
    pub fn new(page: String, part: String, parameters: Vec<(&'static str, String)>) -> Self {
        Self {
            page,
            part,
            parameters,
        }
    }

    pub fn link(&self) -> Link {
        // Only codes and numbers: nothing to escape.
        let query: Vec<_> = self
            .parameters
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect();
        let query = query.join("&");
        Link {
            page: format!("{}?{query}", self.page),
            part: format!("{}?{query}", self.part),
        }
    }

    #[must_use]
    pub fn with(&self, name: &'static str, value: &str) -> Self {
        let mut address = self.clone();
        match address.parameters.iter_mut().find(|(key, _)| *key == name) {
            Some((_, old)) => value.clone_into(old),
            None => address.parameters.push((name, value.to_owned())),
        }
        address
    }

    /// One button for each (code, label).
    pub fn choices(&self, name: &'static str, choices: Vec<(String, String)>) -> Vec<Choice> {
        let is_chosen = |code: &str| self.parameters.iter().any(|(k, v)| *k == name && v == code);
        choices
            .into_iter()
            .map(|(code, label)| Choice {
                id: format!(
                    "curve-{name}-{}",
                    if code.is_empty() { "all" } else { &code }
                ),
                is_chosen: is_chosen(&code),
                link: self.with(name, &code).link(),
                label,
            })
            .collect()
    }
}

pub struct Choice {
    pub id: String,
    pub label: String,
    pub is_chosen: bool,
    pub link: Link,
}

/// Period read in an address; anything unknown gives the default one.
#[derive(Debug, Clone, Copy)]
pub struct ChosenPeriod {
    pub period: Period,
    pub start: Option<Date>,
}

impl ChosenPeriod {
    pub fn read(query: &Fields, today: Date) -> Self {
        let period = Period::from_code(Some(query.get("period")));
        Self {
            period,
            start: period.start(today),
        }
    }
}

/// How the values are written.
#[derive(Debug, Clone, Copy)]
pub enum Unit<'a> {
    Euros,
    /// A price, in this currency.
    Price(&'a str),
}

impl Unit<'_> {
    fn text(self, lang: Lang, value: Decimal) -> String {
        match self {
            Self::Euros => lang.money(value),
            Self::Price(currency) => lang.price_in(value, currency),
        }
    }

    fn signed_text(self, lang: Lang, value: Decimal) -> String {
        match self {
            Self::Euros => lang.signed_money(value),
            Self::Price(currency) => lang.signed_price_in(value, currency),
        }
    }

    fn currency(&self) -> &str {
        match self {
            Self::Euros => EURO,
            Self::Price(currency) => currency,
        }
    }
}

pub struct CurveInput<'a> {
    pub title: String,
    pub address: Address,
    /// What HTMX replaces.
    pub target: &'static str,
    pub period: ChosenPeriod,
    pub curve: Curve,
    pub unit: Unit<'a>,
    /// The last point is the value of the moment.
    pub ends_now: bool,
    /// Drawn as a line.
    pub average_cost: Option<Decimal>,
    /// In euros. They give the line of the money invested.
    pub contributions: &'a [Contribution],
    /// Said after "invested capital": in which currency the money was put in.
    pub contributions_note: String,
    pub shows_percentage: bool,
    /// Said after the change: "contributions included".
    pub mention: String,
}

/// Change over the period, under the main figure.
pub struct PeriodChange {
    pub amount: Decimal,
    pub text: String,
    pub percentage: Option<Decimal>,
    /// "over 1 month", or the real date of the first value.
    pub since: String,
    pub mention: String,
}

pub struct Row {
    pub date: String,
    pub text: String,
    pub is_complete: bool,
    pub is_current: bool,
    /// Money invested that day. None before the first contribution.
    pub invested: Option<String>,
}

pub struct CurveView {
    pub title: String,
    pub address: Address,
    pub target: &'static str,
    pub period: Period,
    pub periods: Vec<Choice>,
    /// None without enough points: there is no curve.
    pub change: Option<PeriodChange>,
    /// Oldest first.
    pub rows: Vec<Row>,
    pub incomplete_count: usize,
    pub average_cost: Option<String>,
    pub has_invested: bool,
    pub contributions_note: String,
    pub data: Safe<String>,
}

impl CurveView {
    /// A click cancels the request in progress: an answer with the old choice cannot come back
    /// over the new one.
    pub fn sync(&self) -> &'static str {
        if self.target == "#curve" {
            "closest section"
        } else {
            self.target
        }
    }

    pub fn new(page: &Page, input: CurveInput<'_>) -> Result<Self, AppError> {
        let lang = page.lang;
        let CurveInput { curve, unit, .. } = &input;
        let dates: Vec<_> = curve.points.iter().map(|point| point.date).collect();
        let invested = invested_capital(input.contributions, &dates);
        let last = curve.points.len().saturating_sub(1);
        let rows: Vec<_> = curve
            .points
            .iter()
            .zip(&invested)
            .enumerate()
            .map(|(rank, (point, invested))| Row {
                date: lang.short_date(point.date),
                text: unit.text(lang, point.value),
                is_complete: point.is_complete,
                is_current: input.ends_now && rank == last,
                invested: invested.map(|invested| unit.text(lang, invested)),
            })
            .collect();
        let has_invested = invested.iter().any(Option::is_some);
        let periods = Period::ALL
            .iter()
            .map(|period| (period.code().to_owned(), page.period_name(period)))
            .collect();
        Ok(Self {
            data: drawing(page, &input, &rows, &invested)?,
            change: curve.change.as_ref().map(|change| PeriodChange {
                amount: change.amount,
                text: unit.signed_text(lang, change.amount),
                percentage: change.percentage.filter(|_| input.shows_percentage),
                since: if change.is_fallback {
                    page.with(
                        "wealth.since_date",
                        "date",
                        page.date(change.reference_date),
                    )
                } else {
                    page.over_period(&input.period.period)
                },
                mention: input.mention.clone(),
            }),
            periods: input.address.choices("period", periods),
            incomplete_count: curve.incomplete_count(),
            average_cost: input.average_cost.map(|cost| unit.text(lang, cost)),
            has_invested,
            contributions_note: input.contributions_note.clone(),
            rows,
            title: input.title,
            address: input.address,
            target: input.target,
            period: input.period.period,
        })
    }

    /// What the drawing shows, in words.
    pub fn description(&self, page: &Page) -> String {
        let (Some(first), Some(last)) = (self.rows.first(), self.rows.last()) else {
            return String::new();
        };
        let mut text = page.lang.text_with(
            "wealth.curve.description",
            &[
                ("title", &self.title),
                ("from", &first.date),
                ("to", &last.date),
                ("first", &first.text),
                ("last", &last.text),
            ],
        );
        if let Some(invested) = &last.invested {
            let values = [("date", last.date.as_str()), ("amount", invested)];
            text.push(' ');
            text.push_str(&page.lang.text_with("wealth.curve.invested_on", &values));
        }
        text.push(' ');
        text.push_str(&page.t("wealth.curve.in_table"));
        text
    }
}

/// Read by `curves.js`. Values are texts: the browser turns them into numbers only to place them.
#[derive(Serialize)]
struct Drawing<'a> {
    origin: Option<Date>,
    /// Written next to the figures of the axis.
    unit: &'a str,
    unit_first: bool,
    average_cost: Option<String>,
    average_cost_text: String,
    /// Latest value, written at the end of the curve.
    label: &'a str,
    incomplete_text: String,
    points: Vec<DrawnPoint<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reference: Option<Vec<Option<DrawnReference>>>,
}

#[derive(Serialize)]
struct DrawnPoint<'a> {
    /// Days since the origin.
    day: i32,
    value: String,
    date: &'a str,
    text: String,
    is_complete: bool,
}

#[derive(Serialize)]
struct DrawnReference {
    value: String,
    text: [String; 2],
}

fn drawing(
    page: &Page,
    input: &CurveInput<'_>,
    rows: &[Row],
    invested: &[Option<Decimal>],
) -> Result<Safe<String>, AppError> {
    let points = &input.curve.points;
    let origin = points.first().map(|point| point.date);
    let has_invested = invested.iter().any(Option::is_some);
    let euro_sign = "\u{20ac}";
    let unit = match input.unit.currency() {
        EURO => euro_sign,
        currency => currency,
    };
    let cost_text = |cost| {
        page.with(
            "wealth.curve.average_cost",
            "price",
            input.unit.text(page.lang, cost),
        )
    };
    let drawing = Drawing {
        origin,
        unit,
        unit_first: unit == euro_sign && page.lang == Lang::En,
        average_cost: input.average_cost.map(|cost| cost.to_string()),
        average_cost_text: input.average_cost.map(cost_text).unwrap_or_default(),
        label: rows.last().map_or("", |row| &row.text),
        incomplete_text: page.t("wealth.curve.incomplete_point"),
        points: points
            .iter()
            .zip(rows)
            .map(|(point, row)| DrawnPoint {
                day: origin.map_or(0, |origin| days_between(origin, point.date)),
                value: point.value.to_string(),
                date: &row.date,
                text: if has_invested {
                    page.with("wealth.curve.value", "amount", &row.text)
                } else {
                    row.text.clone()
                },
                is_complete: point.is_complete,
            })
            .collect(),
        reference: has_invested.then(|| {
            points
                .iter()
                .zip(invested)
                .map(|(point, invested)| {
                    let invested = (*invested)?;
                    // An incomplete value would give a false gap.
                    let gap = if point.is_complete {
                        input.unit.signed_text(page.lang, point.value - invested)
                    } else {
                        "\u{2013}".to_owned()
                    };
                    Some(DrawnReference {
                        value: invested.to_string(),
                        text: [
                            page.with(
                                "wealth.curve.invested",
                                "amount",
                                input.unit.text(page.lang, invested),
                            ),
                            page.with("wealth.curve.gap", "amount", gap),
                        ],
                    })
                })
                .collect()
        }),
    };
    embedded_json(&drawing)
}
