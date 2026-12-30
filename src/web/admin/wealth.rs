//! Accounts, assets and exchange rates.

use jiff::civil::Date;
use rust_decimal::Decimal;
use sqlx::PgConnection;

use super::{
    budget::{member_choices, with_blank},
    editor::{
        Checked, Context, Control, Deletion, Editor, Input, Object, Paths, Saved, Section, choices,
        paths,
    },
    icons,
    list::{Cell, Filter, List, Paging, Row, RowAction, is_found, is_kept},
    people::{LAST_ORDER, sort_order_input},
};
use crate::{
    db::{
        admin::{
            icons::{Owner, delete_unused_logos},
            wealth::{self, AccountInput, AccountRow, AssetInput, AssetRow},
        },
        members,
    },
    domain::wealth::{
        isin::{IsinProblem, check_isin},
        kinds::{AccountKind, AssetClass, AssetKind, PriceSource, Region, TrackingMode},
        valuation::EURO,
    },
    format::{PRICE, Precision, read_date},
    web::{
        error::AppError,
        form::{Fields, FormReader, FormState, checkbox_value},
        page::{Page, read_id},
    },
};

const RATE: Precision = Precision {
    digits: 14,
    decimals: 6,
};

fn account_kind_name(page: &Page, kind: AccountKind) -> String {
    page.t(&format!("wealth.account_kind.{}", kind.code()))
}

fn tracking_mode_name(page: &Page, mode: TrackingMode) -> String {
    page.t(&format!("wealth.tracking_mode.{}", mode.code()))
}

fn asset_kind_name(page: &Page, kind: AssetKind) -> String {
    page.t(&format!("wealth.asset_kind.{}", kind.code()))
}

fn asset_class_name(page: &Page, class: AssetClass) -> String {
    page.t(&format!("wealth.asset_class.{}", class.code()))
}

fn region_name(page: &Page, region: Region) -> String {
    page.t(&format!("wealth.region.{}", region.code()))
}

/// Codes and names, for a filter.
fn options<T: Copy>(
    values: &[T],
    code: impl Fn(T) -> &'static str,
    name: impl Fn(T) -> String,
) -> Vec<(String, String)> {
    let option = |value: &T| (code(*value).to_owned(), name(*value));
    values.iter().map(option).collect()
}

/// Three capital letters. Small ones are accepted and changed.
fn read_currency(page: &Page, form: &mut FormReader<'_>) -> String {
    let currency = form.required_text("currency", 3).to_uppercase();
    if !currency.is_empty() && !is_currency(&currency) {
        form.refuse("currency", page.t("admin.problem.currency"));
    }
    form.state.set("currency", currency.clone());
    currency
}

fn is_currency(text: &str) -> bool {
    text.len() == 3 && text.bytes().all(|byte| byte.is_ascii_uppercase())
}

pub struct Accounts;

async fn find_account(db: &mut PgConnection, key: &str) -> Result<Option<AccountRow>, AppError> {
    Ok(wealth::accounts(db, Some(read_id(key)?)).await?.pop())
}

impl Editor for Accounts {
    const PATHS: Paths = paths!("/admin/accounts");
    const SUBJECT: &'static str = "accounts";
    const HAS_FILE: bool = true;

    async fn list(
        context: &Context<'_>,
        db: &mut PgConnection,
        query: &Fields,
    ) -> Result<List, AppError> {
        let page = context.page;
        let members = members::all(&mut *db).await?.into_iter();
        let members = members.map(|member| (member.id.to_string(), page.member(&member.name)));
        let kinds = options(AccountKind::ALL, AccountKind::code, |kind| {
            account_kind_name(page, kind)
        });
        let filters = vec![
            Filter::search(query),
            Filter::select(page, query, "owner", members),
            Filter::select(page, query, "kind", kinds),
        ];
        let rows = wealth::accounts(db, None)
            .await?
            .into_iter()
            .filter(|account| {
                let fields = &account.fields;
                is_found(query, &[&fields.name, &fields.institution])
                    && is_kept(query, "owner", &fields.owner_id.to_string())
                    && is_kept(query, "kind", fields.kind.code())
            })
            .map(|account| {
                let fields = account.fields;
                Row::linked(
                    Self::PATHS.object(account.id),
                    vec![
                        Cell::Text(fields.name.clone()),
                        Cell::Drawing(page.item_icon(&account.icon, &fields.name, 42)),
                        Cell::Text(account_kind_name(page, fields.kind)),
                        Cell::Text(fields.institution),
                        Cell::Text(page.member(&account.owner_name)),
                        Cell::Text(fields.currency),
                        Cell::Text(tracking_mode_name(page, fields.tracking_mode)),
                        Cell::Flag(fields.is_active),
                    ],
                )
            });
        let columns = [
            "name",
            "icon",
            "kind",
            "institution",
            "owner",
            "currency",
            "tracking_mode",
            "is_active",
        ];
        Ok(List::new(Self::SUBJECT, &columns, rows.collect()).with_filters(filters))
    }

    async fn load(
        _page: &Page,
        db: &mut PgConnection,
        key: &str,
    ) -> Result<Option<Object>, AppError> {
        Ok(find_account(db, key).await?.map(|account| {
            let fields = account.fields;
            let mut form = FormState::new([
                ("name", fields.name.clone()),
                ("kind", fields.kind.code().to_owned()),
                ("institution", fields.institution),
                ("owner", fields.owner_id.to_string()),
                ("currency", fields.currency),
                ("tracking_mode", fields.tracking_mode.code().to_owned()),
                ("sort_order", fields.sort_order.to_string()),
                ("is_active", checkbox_value(fields.is_active)),
            ]);
            icons::fill(&mut form, &account.icon);
            Object {
                name: fields.name,
                form,
            }
        }))
    }

    fn blank(_page: &Page, _query: &Fields) -> FormState {
        FormState::new([
            ("currency", EURO.to_owned()),
            ("tracking_mode", TrackingMode::Holdings.code().to_owned()),
            ("sort_order", "0".to_owned()),
            ("is_active", checkbox_value(true)),
            ("icon_choice", "auto".to_owned()),
        ])
    }

    async fn sections(
        page: &Page,
        db: &mut PgConnection,
        key: Option<&str>,
    ) -> Result<Vec<Section>, AppError> {
        let known = match key {
            Some(key) => find_account(db, key).await?,
            None => None,
        };
        let members = member_choices(page, db).await?;
        let kinds = choices(AccountKind::ALL, AccountKind::code, |kind| {
            account_kind_name(page, kind)
        });
        let modes = choices(TrackingMode::ALL, TrackingMode::code, |mode| {
            page.t(match mode {
                TrackingMode::Holdings => "admin.choice.holdings",
                TrackingMode::ManualBalance => "admin.choice.manual_balance",
            })
        });
        let icon = known
            .as_ref()
            .map(|account| (&account.icon, account.fields.name.as_str()));
        let automatic = known.as_ref().map_or_else(
            || page.t("admin.icon.of_kind"),
            |account| {
                let kind = account_kind_name(page, account.fields.kind);
                page.with("admin.icon.of_this_kind", "kind", kind)
            },
        );
        Ok(vec![
            Section::new(vec![
                Input::new(page, "name", Control::Text { max: 80 }),
                Input::new(page, "kind", Control::Select(with_blank(page, kinds))),
                Input::new(page, "institution", Control::Text { max: 80 }),
                Input::new(page, "owner", Control::Select(members)),
                Input::new(page, "currency", Control::Text { max: 3 })
                    .help(page.t("admin.help.account_currency")),
                Input::new(page, "tracking_mode", Control::Select(modes)),
                sort_order_input(page),
                Input::new(page, "is_active", Control::Checkbox)
                    .help(page.t("admin.help.account_active")),
            ]),
            icons::section(page, icon, automatic),
        ])
    }

    async fn save(
        context: &Context<'_>,
        db: &mut PgConnection,
        key: Option<&str>,
        form: &mut FormReader<'_>,
        file: Option<Vec<u8>>,
    ) -> Result<Option<Saved>, AppError> {
        let page = context.page;
        let known = match key {
            Some(key) => find_account(db, key).await?,
            None => None,
        };
        if let Some(key) = key {
            wealth::lock_account(db, read_id(key)?).await?;
        }
        let input = Self::read(page, db, key, form).await?;
        let known_icon = known.as_ref().map(|account| &account.icon);
        let icon = icons::read(page, form, file, known_icon).await?;
        let (true, Some(input), Some(icon)) = (form.state.is_valid(), input, icon) else {
            return Ok(None);
        };
        let id = known.as_ref().map(|account| account.id);
        let id = wealth::save_account(db, id, &input).await?;
        let had_logo = known_icon.is_some_and(|icon| icon.logo.is_some());
        let mut saved = Saved::new(id);
        icons::write(page, db, Owner::Account(id), &icon, had_logo, &mut saved).await?;
        Ok(Some(saved))
    }

    async fn delete(
        context: &Context<'_>,
        db: &mut PgConnection,
        key: &str,
    ) -> Result<Deletion, AppError> {
        let id = read_id(key)?;
        wealth::lock_account(db, id).await?;
        if wealth::account_content(db, id).await?.has_history {
            let reason = context.page.t("admin.problem.account_history");
            return Ok(Deletion::Refused(reason));
        }
        wealth::delete_account(db, id).await?;
        delete_unused_logos(db).await?;
        Ok(Deletion::Done)
    }
}

impl Checked for Accounts {
    type Input = AccountInput;

    async fn read(
        page: &Page,
        db: &mut PgConnection,
        key: Option<&str>,
        form: &mut FormReader<'_>,
    ) -> Result<Option<AccountInput>, AppError> {
        let known = match key {
            Some(key) => find_account(db, key).await?,
            None => None,
        };
        let members = members::all(&mut *db).await?;
        let name = form.required_text("name", 80);
        let kind = form.choice("kind", AccountKind::from_code);
        let institution = form.text("institution", 80);
        let owner = form.choice("owner", |typed| {
            members.iter().find(|known| known.id.to_string() == typed)
        });
        let currency = read_currency(page, form);
        let mode = form.choice("tracking_mode", TrackingMode::from_code);
        let order = form.whole_number("sort_order", 0, LAST_ORDER);
        let is_active = form.checkbox("is_active");
        if let Some(account) = &known {
            // Changing the mode would silently leave the figures of the other one out.
            let content = wealth::account_content(db, account.id).await?;
            let problem = match mode {
                Some(TrackingMode::ManualBalance) if content.has_holdings => {
                    Some("admin.problem.has_holdings")
                }
                Some(TrackingMode::Holdings) if content.has_balances => {
                    Some("admin.problem.has_balances")
                }
                _ => None,
            };
            if let Some(key) = problem {
                form.refuse("tracking_mode", page.t(key));
            }
        }
        let (true, Some(kind), Some(owner), Some(mode), Some(sort_order)) =
            (form.state.is_valid(), kind, owner, mode, order)
        else {
            return Ok(None);
        };
        Ok(Some(AccountInput {
            name,
            kind,
            institution,
            owner_id: owner.id,
            currency,
            tracking_mode: mode,
            is_active,
            sort_order,
        }))
    }
}

pub struct Assets;

async fn find_asset(db: &mut PgConnection, key: &str) -> Result<Option<AssetRow>, AppError> {
    Ok(wealth::assets(db, Some(read_id(key)?)).await?.pop())
}

pub fn price_source_name(page: &Page, source: PriceSource) -> String {
    page.t(match source {
        PriceSource::Manual => "admin.choice.typed_by_hand",
        PriceSource::CoinMarketCap => "wealth.price_origin.coinmarketcap",
        PriceSource::Yahoo => "wealth.price_origin.yahoo",
    })
}

fn isin_problem(page: &Page, isin: &str) -> Option<String> {
    let problem = check_isin(isin).err()?;
    Some(page.t(match problem {
        IsinProblem::Format => "admin.problem.isin_format",
        IsinProblem::CheckDigit => "admin.problem.isin_check_digit",
    }))
}

impl Editor for Assets {
    const PATHS: Paths = paths!("/admin/assets");
    const SUBJECT: &'static str = "assets";
    /// Two assets can have the same name, not the same number.
    const UNIQUE_FIELD: &'static str = "isin";
    const HAS_FILE: bool = true;

    async fn list(
        context: &Context<'_>,
        db: &mut PgConnection,
        query: &Fields,
    ) -> Result<List, AppError> {
        let page = context.page;
        let kinds = options(AssetKind::ALL, AssetKind::code, |kind| {
            asset_kind_name(page, kind)
        });
        let sources = options(PriceSource::ALL, PriceSource::code, |source| {
            price_source_name(page, source)
        });
        let filters = vec![
            Filter::search(query),
            Filter::select(page, query, "kind", kinds),
            Filter::select(page, query, "price_source", sources),
        ];
        let rows = wealth::assets(db, None)
            .await?
            .into_iter()
            .filter(|asset| {
                let fields = &asset.fields;
                is_found(query, &[&fields.name, &fields.isin, &fields.symbol])
                    && is_kept(query, "kind", fields.kind.code())
                    && is_kept(query, "price_source", fields.price_source.code())
            })
            .map(|asset| {
                let fields = asset.fields;
                let price = asset.last_price;
                let price = price.map(|price| page.price_in(price, &fields.currency));
                let priced_at = asset.last_price_at.map(|time| page.date_time(&time));
                Row::linked(
                    Self::PATHS.object(asset.id),
                    vec![
                        Cell::Text(fields.name.clone()),
                        Cell::Drawing(page.item_icon(&asset.icon, &fields.name, 42)),
                        Cell::Text(asset_kind_name(page, fields.kind)),
                        Cell::Text(fields.isin),
                        Cell::Text(price_source_name(page, fields.price_source)),
                        Cell::Text(fields.symbol),
                        Cell::Text(asset_class_name(page, fields.asset_class)),
                        Cell::Text(region_name(page, fields.region)),
                        Cell::Number(price.unwrap_or_default()),
                        Cell::Text(priced_at.unwrap_or_default()),
                    ],
                )
            });
        let columns = [
            "name",
            "icon",
            "kind",
            "isin",
            "price_source",
            "symbol",
            "asset_class",
            "region",
            "last_price",
            "priced_at",
        ];
        Ok(List::new(Self::SUBJECT, &columns, rows.collect())
            .with_filters(filters)
            .with_actions(vec![reset_action(page)]))
    }

    async fn load(
        page: &Page,
        db: &mut PgConnection,
        key: &str,
    ) -> Result<Option<Object>, AppError> {
        let lang = page.lang;
        Ok(find_asset(db, key).await?.map(|asset| {
            let fields = asset.fields;
            let price = asset.last_price.map(|price| lang.typed_price(price));
            let mut form = FormState::new([
                ("name", fields.name.clone()),
                ("kind", fields.kind.code().to_owned()),
                ("isin", fields.isin),
                ("currency", fields.currency),
                ("price_source", fields.price_source.code().to_owned()),
                ("symbol", fields.symbol),
                ("asset_class", fields.asset_class.code().to_owned()),
                ("region", fields.region.code().to_owned()),
                ("sector", fields.sector),
                ("last_price", price.unwrap_or_default()),
            ]);
            icons::fill(&mut form, &asset.icon);
            Object {
                name: fields.name,
                form,
            }
        }))
    }

    fn blank(_page: &Page, _query: &Fields) -> FormState {
        FormState::new([
            ("currency", EURO.to_owned()),
            ("price_source", PriceSource::Manual.code().to_owned()),
            ("icon_choice", "auto".to_owned()),
        ])
    }

    async fn sections(
        page: &Page,
        db: &mut PgConnection,
        key: Option<&str>,
    ) -> Result<Vec<Section>, AppError> {
        let known = match key {
            Some(key) => find_asset(db, key).await?,
            None => None,
        };
        let kinds = choices(AssetKind::ALL, AssetKind::code, |kind| {
            asset_kind_name(page, kind)
        });
        let sources = choices(PriceSource::ALL, PriceSource::code, |source| {
            price_source_name(page, source)
        });
        let classes = choices(AssetClass::ALL, AssetClass::code, |class| {
            asset_class_name(page, class)
        });
        let regions = choices(Region::ALL, Region::code, |region| {
            region_name(page, region)
        });
        let mut price =
            Input::new(page, "last_price", Control::Decimal).help(page.t("admin.help.last_price"));
        if let Some(asset) = &known
            && let (Some(time), Some(source)) = (asset.last_price_at, asset.last_price_source)
        {
            let (time, source) = (page.date_time(&time), price_source_name(page, source));
            let values = [("date", time.as_str()), ("source", source.as_str())];
            price.help = page.lang.text_with("admin.help.last_price_of", &values);
        }
        let icon = known
            .as_ref()
            .map(|asset| (&asset.icon, asset.fields.name.as_str()));
        let automatic = known.as_ref().map_or_else(
            || page.t("admin.icon.of_kind"),
            |asset| {
                let kind = asset_kind_name(page, asset.fields.kind);
                page.with("admin.icon.of_this_kind", "kind", kind)
            },
        );
        let mut automatic_price = Section::titled(
            page.t("admin.section.automatic_price"),
            vec![
                Input::new(page, "price_source", Control::Select(sources)),
                Input::new(page, "symbol", Control::Text { max: 30 })
                    .help(page.t("admin.help.symbol")),
            ],
        );
        automatic_price.text = page.t("admin.section.automatic_price_text");
        Ok(vec![
            Section::new(vec![
                Input::new(page, "name", Control::Text { max: 120 }),
                Input::new(page, "kind", Control::Select(with_blank(page, kinds))),
                Input::new(page, "isin", Control::Text { max: 12 }).help(page.t("admin.help.isin")),
                Input::new(page, "currency", Control::Text { max: 3 })
                    .help(page.t("admin.help.asset_currency")),
            ]),
            automatic_price,
            Section::titled(
                page.t("admin.section.allocation"),
                vec![
                    Input::new(
                        page,
                        "asset_class",
                        Control::Select(with_blank(page, classes)),
                    ),
                    Input::new(page, "region", Control::Select(with_blank(page, regions))),
                    Input::new(page, "sector", Control::Text { max: 60 }),
                ],
            ),
            Section::titled(page.t("admin.section.last_price"), vec![price]),
            icons::section(page, icon, automatic),
        ])
    }

    async fn save(
        context: &Context<'_>,
        db: &mut PgConnection,
        key: Option<&str>,
        form: &mut FormReader<'_>,
        file: Option<Vec<u8>>,
    ) -> Result<Option<Saved>, AppError> {
        let page = context.page;
        let known = match key {
            Some(key) => find_asset(db, key).await?,
            None => None,
        };
        let read = Self::read(page, db, key, form).await?;
        let known_icon = known.as_ref().map(|asset| &asset.icon);
        let icon = icons::read(page, form, file, known_icon).await?;
        let (true, Some((input, price)), Some(icon)) = (form.state.is_valid(), read, icon) else {
            return Ok(None);
        };
        let id = known.as_ref().map(|asset| asset.id);
        let id = wealth::save_asset(db, id, &input).await?;
        if price != known.as_ref().and_then(|asset| asset.last_price) {
            let now = context.state.now().timestamp();
            wealth::set_last_price(db, id, price.map(|price| (price, now))).await?;
        }
        let had_logo = known_icon.is_some_and(|icon| icon.logo.is_some());
        let mut saved = Saved::new(id);
        icons::write(page, db, Owner::Asset(id), &icon, had_logo, &mut saved).await?;
        Ok(Some(saved))
    }

    async fn delete(
        _context: &Context<'_>,
        db: &mut PgConnection,
        key: &str,
    ) -> Result<Deletion, AppError> {
        wealth::delete_asset(db, read_id(key)?).await?;
        delete_unused_logos(db).await?;
        Ok(Deletion::Done)
    }
}

impl Checked for Assets {
    type Input = (AssetInput, Option<Decimal>);

    async fn read(
        page: &Page,
        _db: &mut PgConnection,
        _key: Option<&str>,
        form: &mut FormReader<'_>,
    ) -> Result<Option<(AssetInput, Option<Decimal>)>, AppError> {
        let name = form.required_text("name", 120);
        let kind = form.choice("kind", AssetKind::from_code);
        let isin = form.text("isin", 12).to_uppercase();
        form.state.set("isin", isin.clone());
        if !isin.is_empty()
            && let Some(problem) = isin_problem(page, &isin)
        {
            form.refuse("isin", problem);
        }
        let currency = read_currency(page, form);
        let price_source = form.choice("price_source", PriceSource::from_code);
        let symbol = form.text("symbol", 30);
        match price_source {
            Some(PriceSource::CoinMarketCap) => {
                if symbol.is_empty() || !symbol.bytes().all(|byte| byte.is_ascii_digit()) {
                    form.refuse("symbol", page.t("admin.problem.coinmarketcap_symbol"));
                }
                if currency != EURO {
                    form.refuse("currency", page.t("admin.problem.coinmarketcap_currency"));
                }
            }
            Some(PriceSource::Yahoo) if symbol.is_empty() => {
                form.refuse("symbol", page.t("admin.problem.yahoo_symbol"));
            }
            _ => {}
        }
        let asset_class = form.choice("asset_class", AssetClass::from_code);
        let region = form.choice("region", Region::from_code);
        let sector = form.text("sector", 60);
        let price = form.optional_number("last_price", PRICE);
        if price.is_some_and(|price| price < Decimal::ZERO) {
            form.refuse("last_price", page.t("admin.problem.negative_price"));
        }
        let (true, Some(kind), Some(price_source), Some(asset_class), Some(region)) = (
            form.state.is_valid(),
            kind,
            price_source,
            asset_class,
            region,
        ) else {
            return Ok(None);
        };
        let input = AssetInput {
            name,
            isin,
            symbol,
            kind,
            currency,
            price_source,
            asset_class,
            region,
            sector,
        };
        Ok(Some((input, price)))
    }
}

pub struct ExchangeRates;

/// "USD-2026-12-29".
fn read_rate_key(key: &str) -> Result<(&str, Date), AppError> {
    key.split_once('-')
        .filter(|(currency, _)| is_currency(currency))
        .and_then(|(currency, date)| Some((currency, read_date(date)?)))
        .ok_or(AppError::NotFound)
}

fn rate_key(currency: &str, date: Date) -> String {
    format!("{currency}-{date}")
}

impl Editor for ExchangeRates {
    const PATHS: Paths = paths!("/admin/exchange-rates");
    const SUBJECT: &'static str = "exchange_rates";
    const UNIQUE_FIELD: &'static str = "date";

    async fn list(
        context: &Context<'_>,
        _db: &mut PgConnection,
        query: &Fields,
    ) -> Result<List, AppError> {
        let page = context.page;
        let db = &context.state.db;
        let currencies = wealth::rate_currencies(db).await?.into_iter();
        let currencies = currencies.map(|currency| (currency.clone(), currency));
        let filters = vec![Filter::select(page, query, "currency", currencies)];
        let paging = Paging::read(query);
        let rows = wealth::rates(db, query.get("currency"), paging.part()).await?;
        let rows = rows.into_iter().map(|rate| {
            let source = page.t(if rate.is_manual {
                "admin.choice.typed_by_hand"
            } else {
                "admin.choice.ecb"
            });
            Row::linked(
                Self::PATHS.object(rate_key(&rate.currency, rate.date)),
                vec![
                    Cell::Text(rate.currency),
                    Cell::Text(page.date(rate.date)),
                    Cell::Number(page.exact_price(rate.rate)),
                    Cell::Text(source),
                ],
            )
        });
        let columns = ["currency", "date", "rate", "source"];
        Ok(List::new(Self::SUBJECT, &columns, rows.collect())
            .with_filters(filters)
            .with_paging(page, query, paging))
    }

    async fn load(
        page: &Page,
        db: &mut PgConnection,
        key: &str,
    ) -> Result<Option<Object>, AppError> {
        let (currency, date) = read_rate_key(key)?;
        let rate = wealth::find_rate(db, currency, date).await?;
        Ok(rate.map(|rate| Object {
            name: format!("{currency} \u{b7} {}", page.date(date)),
            form: FormState::new([
                ("currency", currency.to_owned()),
                ("date", date.to_string()),
                ("rate", page.lang.typed_price(rate)),
            ]),
        }))
    }

    fn blank(page: &Page, _query: &Fields) -> FormState {
        FormState::new([("date", page.now.date().to_string())])
    }

    async fn sections(
        page: &Page,
        _db: &mut PgConnection,
        key: Option<&str>,
    ) -> Result<Vec<Section>, AppError> {
        let (currency, date) = match key {
            Some(key) => {
                let (currency, date) = read_rate_key(key)?;
                (
                    Control::Fixed(currency.to_owned()),
                    Control::Fixed(page.date(date)),
                )
            }
            None => (Control::Text { max: 3 }, Control::Date),
        };
        Ok(vec![Section::new(vec![
            Input::new(page, "currency", currency),
            Input::new(page, "date", date),
            Input::new(page, "rate", Control::Decimal).help(page.t("admin.help.rate")),
        ])])
    }

    async fn save(
        context: &Context<'_>,
        db: &mut PgConnection,
        key: Option<&str>,
        form: &mut FormReader<'_>,
        _file: Option<Vec<u8>>,
    ) -> Result<Option<Saved>, AppError> {
        let page = context.page;
        let rate = form.number("rate", RATE);
        if rate.is_some_and(|rate| rate <= Decimal::ZERO) {
            form.refuse("rate", page.t("admin.problem.rate_not_positive"));
        }
        if let Some(key) = key {
            let (currency, date) = read_rate_key(key)?;
            let (true, Some(rate)) = (form.state.is_valid(), rate) else {
                return Ok(None);
            };
            wealth::update_rate(db, currency, date, rate).await?;
            return Ok(Some(Saved::new(key)));
        }
        let currency = read_currency(page, form);
        if currency == EURO {
            form.refuse("currency", page.t("admin.problem.rate_of_euro"));
        }
        let date = form.date("date");
        let (true, Some(date), Some(rate)) = (form.state.is_valid(), date, rate) else {
            return Ok(None);
        };
        wealth::add_rate(db, &currency, date, rate).await?;
        Ok(Some(Saved::new(rate_key(&currency, date))))
    }

    async fn delete(
        _context: &Context<'_>,
        db: &mut PgConnection,
        key: &str,
    ) -> Result<Deletion, AppError> {
        let (currency, date) = read_rate_key(key)?;
        wealth::delete_rate(db, currency, date).await?;
        Ok(Deletion::Done)
    }
}

/// Opens the page that deletes the daily prices, from the lists of assets and of prices.
pub fn reset_action(page: &Page) -> RowAction {
    RowAction::Open {
        address: super::history::RESET.to_owned(),
        text: page.t("admin.reset.open"),
    }
}
