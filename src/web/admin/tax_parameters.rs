//! Values fixed by the law, one per year. The page exists while at least one of the modules that
//! read them is on, and shows only what these modules need.

use axum::{
    extract::{Query, State},
    response::Response,
};
use rust_decimal::Decimal;
use sqlx::PgConnection;
use tower_sessions::Session;

use super::{
    budget::with_blank,
    editor::{
        Checked, Choice, Context, Control, Deletion, Editor, Input, Object, Paths, Saved, Section,
        paths,
    },
    list::{Cell, Filter, List, Row, RowAction, is_found},
};
use crate::{
    db::admin::{
        changes::{self, Action, NewChange},
        tax_parameters::{self, ParameterRow},
    },
    domain::tax_parameters::{TaxModule, TaxParameter, ValueKind},
    format::Precision,
    modules::ModuleSwitches,
    state::AppState,
    web::{
        error::AppError,
        flash::{self, Message},
        form::{Fields, FormReader, FormState, checkbox_value},
        page::{Page, go_to},
    },
};

pub const COPY: &str = "/admin/tax-parameters/copy";
const FIRST_YEAR: i32 = 2000;
const LAST_YEAR: i32 = 2100;
const SOURCE_CHARS: usize = 300;
const VALUE: Precision = Precision {
    digits: 14,
    decimals: 4,
};

/// Those that an active module reads, in the order of the modules. None when all are off.
pub fn shown_parameters(modules: ModuleSwitches) -> Result<Vec<TaxParameter>, AppError> {
    let is_shown = |parameter: &&TaxParameter| match parameter.module() {
        TaxModule::Rental => modules.rental,
        TaxModule::IncomeTax => modules.income_tax,
        TaxModule::Loan => modules.loan,
    };
    let shown: Vec<_> = TaxParameter::ALL.iter().filter(is_shown).copied().collect();
    if shown.is_empty() {
        return Err(AppError::NotFound);
    }
    Ok(shown)
}

fn parameter_name(page: &Page, parameter: TaxParameter) -> String {
    page.t(&format!("tax_parameter.{}", parameter.key()))
}

fn shown_value(page: &Page, row: &ParameterRow) -> String {
    match row.parameter.kind() {
        ValueKind::Rate => format!("{} %", page.exact_price(row.value)),
        ValueKind::Amount => page.money(row.value),
        // A year has no thousands separator.
        ValueKind::Count => row.value.normalize().to_string(),
        ValueKind::Flag => page.t(if row.value.is_zero() {
            "admin.choice.no"
        } else {
            "admin.choice.yes"
        }),
    }
}

/// "2027-flat_tax_rate".
fn read_key(modules: ModuleSwitches, key: &str) -> Result<(i16, TaxParameter), AppError> {
    let read = |key: &str| {
        let (year, name) = key.split_once('-')?;
        Some((year.parse().ok()?, TaxParameter::from_key(name)?))
    };
    let (year, parameter) = read(key).ok_or(AppError::NotFound)?;
    if shown_parameters(modules)?.contains(&parameter) {
        Ok((year, parameter))
    } else {
        Err(AppError::NotFound)
    }
}

fn row_key(year: i16, parameter: TaxParameter) -> String {
    format!("{year}-{}", parameter.key())
}

/// Year asked for in the address, or the latest one that has parameters.
async fn shown_year(context: &Context<'_>, query: &Fields) -> Result<(i16, Vec<i16>), AppError> {
    let years = tax_parameters::years(&context.state.db).await?;
    let asked = query.get("year").parse::<i16>().ok();
    let present = context.state.today().year();
    let known = |year: &i16| years.contains(year);
    let year = asked
        .filter(known)
        .or(Some(present).filter(known))
        .or(years.first().copied())
        .unwrap_or(present);
    Ok((year, years))
}

pub struct TaxParameters;

impl Editor for TaxParameters {
    const PATHS: Paths = paths!("/admin/tax-parameters");
    const SUBJECT: &'static str = "tax_parameters";
    const UNIQUE_FIELD: &'static str = "parameter";

    async fn list(
        context: &Context<'_>,
        db: &mut PgConnection,
        query: &Fields,
    ) -> Result<List, AppError> {
        let page = context.page;
        let shown = shown_parameters(page.modules)?;
        let (year, years) = shown_year(context, query).await?;
        let rows = tax_parameters::of_year(db, year, None).await?;
        let rows = rows
            .into_iter()
            .filter(|row| shown.contains(&row.parameter))
            .map(|row| {
                let name = parameter_name(page, row.parameter);
                (name, row)
            })
            .filter(|(name, row)| is_found(query, &[name, &row.source]))
            .map(|(name, row)| {
                Row::linked(
                    Self::PATHS.object(row_key(year, row.parameter)),
                    vec![
                        Cell::Text(name),
                        Cell::Number(shown_value(page, &row)),
                        Cell::Flag(row.is_estimate),
                        Cell::Text(row.source),
                    ],
                )
            });
        let columns = ["parameter", "value", "is_estimate", "legal_source"];
        let year_filter = Filter::Select {
            name: "year",
            label: page.t("admin.field.year"),
            choices: years
                .iter()
                .map(|known| super::list::Choice {
                    value: known.to_string(),
                    label: known.to_string(),
                    is_chosen: *known == year,
                })
                .collect(),
        };
        let next = (i32::from(year) + 1).to_string();
        let copy = RowAction::Post {
            address: format!("{COPY}?year={year}"),
            text: page.with("admin.tax.copy", "year", next),
        };
        let actions = if i32::from(year) < LAST_YEAR {
            vec![copy]
        } else {
            Vec::new()
        };
        Ok(List::new(Self::SUBJECT, &columns, rows.collect())
            .with_filters(vec![year_filter, Filter::search(query)])
            .with_actions(actions))
    }

    async fn load(
        page: &Page,
        db: &mut PgConnection,
        key: &str,
    ) -> Result<Option<Object>, AppError> {
        let (year, parameter) = read_key(page.modules, key)?;
        let row = tax_parameters::of_year(db, year, Some(parameter)).await?;
        Ok(row.into_iter().next().map(|row| Object {
            name: format!("{} \u{b7} {year}", parameter_name(page, parameter)),
            form: FormState::new([
                ("year", year.to_string()),
                ("parameter", parameter.key().to_owned()),
                ("value", page.lang.typed_price(row.value)),
                ("is_estimate", checkbox_value(row.is_estimate)),
                ("legal_source", row.source),
            ]),
        }))
    }

    fn blank(page: &Page, _query: &Fields) -> FormState {
        FormState::new([("year", page.now.date().year().to_string())])
    }

    async fn sections(
        page: &Page,
        _db: &mut PgConnection,
        key: Option<&str>,
    ) -> Result<Vec<Section>, AppError> {
        let (year, parameter) = match key {
            Some(key) => {
                let (year, parameter) = read_key(page.modules, key)?;
                (
                    Control::Fixed(year.to_string()),
                    Control::Fixed(parameter_name(page, parameter)),
                )
            }
            None => {
                let parameters = shown_parameters(page.modules)?
                    .into_iter()
                    .map(|parameter| Choice::new(parameter.key(), parameter_name(page, parameter)));
                let parameters = Control::Select(with_blank(page, parameters));
                (Control::Whole, parameters)
            }
        };
        Ok(vec![Section::new(vec![
            Input::new(page, "year", year).help(page.t("admin.help.tax_year")),
            Input::new(page, "parameter", parameter),
            Input::new(page, "value", Control::Decimal).help(page.t("admin.help.tax_value")),
            Input::new(page, "is_estimate", Control::Checkbox)
                .help(page.t("admin.help.is_estimate")),
            Input::new(page, "legal_source", Control::Text { max: SOURCE_CHARS })
                .help(page.t("admin.help.legal_source")),
        ])])
    }

    async fn save(
        context: &Context<'_>,
        db: &mut PgConnection,
        key: Option<&str>,
        form: &mut FormReader<'_>,
        _file: Option<Vec<u8>>,
    ) -> Result<Option<Saved>, AppError> {
        let Some(row) = Self::read(context.page, db, key, form).await? else {
            return Ok(None);
        };
        if key.is_some() {
            tax_parameters::update(db, &row).await?;
        } else {
            tax_parameters::add(db, &row).await?;
        }
        Ok(Some(Saved::new(row_key(row.year, row.parameter))))
    }

    async fn delete(
        context: &Context<'_>,
        db: &mut PgConnection,
        key: &str,
    ) -> Result<Deletion, AppError> {
        let (year, parameter) = read_key(context.page.modules, key)?;
        tax_parameters::delete(db, year, parameter).await?;
        Ok(Deletion::Done)
    }
}

impl Checked for TaxParameters {
    type Input = ParameterRow;

    async fn read(
        page: &Page,
        _db: &mut PgConnection,
        key: Option<&str>,
        form: &mut FormReader<'_>,
    ) -> Result<Option<ParameterRow>, AppError> {
        let known = key.map(|key| read_key(page.modules, key)).transpose()?;
        let (year, parameter) = match known {
            Some((year, parameter)) => (Some(year), Some(parameter)),
            None => {
                let shown = shown_parameters(page.modules)?;
                let year = form.whole_number("year", FIRST_YEAR, LAST_YEAR);
                let parameter = form.choice("parameter", |typed| {
                    TaxParameter::from_key(typed).filter(|known| shown.contains(known))
                });
                (year.and_then(|year| i16::try_from(year).ok()), parameter)
            }
        };
        let value = form.number("value", VALUE);
        if let (Some(value), Some(parameter)) = (value, parameter)
            && let Some(key) = value_problem(value, parameter.kind())
        {
            form.refuse("value", page.t(key));
        }
        let is_estimate = form.checkbox("is_estimate");
        let source = form.text("legal_source", SOURCE_CHARS);
        let (true, Some(year), Some(parameter), Some(value)) =
            (form.state.is_valid(), year, parameter, value)
        else {
            return Ok(None);
        };
        Ok(Some(ParameterRow {
            year,
            parameter,
            value,
            source,
            is_estimate,
        }))
    }
}

/// Key of the message when the value makes no sense for this kind of parameter.
fn value_problem(value: Decimal, kind: ValueKind) -> Option<&'static str> {
    if value < Decimal::ZERO {
        return Some("admin.problem.negative_value");
    }
    let is_whole = value.fract().is_zero();
    match kind {
        ValueKind::Rate if value > Decimal::ONE_HUNDRED => Some("admin.problem.rate_over_100"),
        ValueKind::Count if !is_whole => Some("form.not_a_whole_number"),
        ValueKind::Flag if !is_whole || value > Decimal::ONE => Some("admin.problem.not_a_flag"),
        _ => None,
    }
}

/// Every January: copy, then correct what changed.
pub async fn copy(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let shown = shown_parameters(page.modules)?;
    let year = query.get("year").parse::<i16>().ok();
    let year = year.filter(|year| (FIRST_YEAR..LAST_YEAR).contains(&i32::from(*year)));
    let year = year.ok_or(AppError::NotFound)?;
    let next = year + 1;
    let mut tx = state.db.begin().await?;
    let present = tax_parameters::of_year(&mut tx, year, None).await?;
    let present = present.iter().filter(|row| shown.contains(&row.parameter));
    let total = u64::try_from(present.count()).unwrap_or(u64::MAX);
    let copied = tax_parameters::copy_to_next_year(&mut tx, year, &shown).await?;
    if copied > 0 {
        let next = next.to_string();
        let change = NewChange {
            row_count: i32::try_from(copied).ok(),
            ..NewChange::new(Action::Copied, TaxParameters::SUBJECT, &next)
        };
        changes::record(&mut tx, page.user_id()?, &change).await?;
    }
    tx.commit().await?;
    let kept = total.saturating_sub(copied);
    let count = |count: u64| usize::try_from(count).unwrap_or(usize::MAX);
    let mut text = page.lang.count_with(
        "admin.tax.copied",
        count(copied),
        &[("year", &next.to_string())],
    );
    if kept > 0 {
        text.push(' ');
        text.push_str(&page.count("admin.tax.kept", count(kept)));
    }
    flash::add(&session, Message::success(text)).await?;
    Ok(go_to(&format!("{}?year={next}", TaxParameters::PATHS.list)))
}
