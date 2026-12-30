//! Wealth of the household or of one member: total, curve, accounts, allocation.

use askama::Template;
use axum::{
    extract::{Query, State},
    http::{HeaderMap, HeaderValue},
    response::Response,
};
use rust_decimal::Decimal;

use super::curve::{Address, Choice, ChosenPeriod, CurveInput, CurveView, Link, Unit};
use crate::{
    db::{
        members::{self, Member},
        wealth::history::Scope,
    },
    domain::wealth::{
        allocation::{
            Allocation, AllocationItem, ManualClass, ManualZone, Share, allocate,
            classify_manual_account, group_shares, share_colors,
        },
        history::{Changes, ReferenceDates, reference_dates},
        valuation::Rates,
    },
    prices::PriceSources,
    state::AppState,
    wealth::{ValuedAccount, Wealth, total_changes, wealth_curve},
    web::{
        error::AppError,
        form::Fields,
        page::{Page, render},
    },
};

/// How the wealth is divided.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Axis {
    #[default]
    Class,
    Account,
    Region,
    Currency,
    Member,
}

impl Axis {
    pub const ALL: [Self; 5] = [
        Self::Class,
        Self::Account,
        Self::Region,
        Self::Currency,
        Self::Member,
    ];

    pub const fn code(self) -> &'static str {
        match self {
            Self::Class => "class",
            Self::Account => "account",
            Self::Region => "region",
            Self::Currency => "currency",
            Self::Member => "member",
        }
    }

    const fn name_key(self) -> &'static str {
        match self {
            Self::Class => "wealth.axis.class",
            Self::Account => "wealth.axis.account",
            Self::Region => "wealth.axis.region",
            Self::Currency => "wealth.axis.currency",
            Self::Member => "wealth.member",
        }
    }

    fn from_code(code: &str) -> Self {
        let mut all = Self::ALL.into_iter();
        all.find(|axis| axis.code() == code).unwrap_or_default()
    }
}

/// Shares are keyed by what is written on screen: an account valued by hand and the assets of the
/// same class add up.
struct AllocationView {
    axis: Axis,
    shares: Vec<(Share<String>, usize)>,
    /// Amount and percentage of the ones below, together.
    others_total: Option<(Decimal, Decimal)>,
    others: Vec<Share<String>>,
    negative_count: usize,
}

impl AllocationView {
    /// `household` sets the colours: a share keeps its own when one member is chosen.
    fn new(axis: Axis, shown: Allocation<String>, household: &Allocation<String>) -> Self {
        let keys = |shares: &[Share<String>]| -> Vec<String> {
            shares.iter().map(|share| share.key.clone()).collect()
        };
        let grouped = group_shares(&shown.shares);
        let colors = share_colors(&keys(grouped.main), &keys(&household.shares));
        Self {
            axis,
            shares: grouped
                .main
                .iter()
                .map(|share| (share.clone(), colors.get(&share.key).copied().unwrap_or(1)))
                .collect(),
            others_total: grouped.others_total(),
            others: grouped.others.to_vec(),
            negative_count: shown.negative_count as usize,
        }
    }

    fn axes(&self) -> [Axis; 5] {
        Axis::ALL
    }

    /// Class, start and width of each part of the bar, in percent.
    fn bar(&self) -> Vec<(String, Decimal, Decimal)> {
        let mut start = Decimal::ZERO;
        let colored = self
            .shares
            .iter()
            .map(|(share, color)| (color.to_string(), share.percentage));
        let others = self
            .others_total
            .map(|(_, rate)| ("others".to_owned(), rate));
        colored
            .chain(others)
            .map(|(color, width)| {
                let part = (color, start, width);
                start += width;
                part
            })
            .collect()
    }
}

/// How these accounts are divided. The page and the agents get the same shares.
pub fn allocation(
    page: &Page,
    accounts: &[&ValuedAccount],
    axis: Axis,
    rates: &Rates,
) -> Allocation<String> {
    let mut items = Vec::new();
    for valued in accounts {
        let account = &valued.account;
        let key = |class: String, region: String, currency: &str| match axis {
            Axis::Class => class,
            Axis::Account => account.name.clone(),
            Axis::Region => region,
            Axis::Currency => currency.to_owned(),
            Axis::Member => page.member(&account.owner_name),
        };
        for held in valued.holdings() {
            let asset = &held.asset;
            items.push(AllocationItem {
                key: key(
                    page.t(&format!("wealth.asset_class.{}", asset.asset_class.code())),
                    page.t(&format!("wealth.region.{}", asset.region.code())),
                    &asset.currency,
                ),
                value: held.value,
                currency: asset.currency.clone(),
            });
        }
        if let Some((_, value)) = valued.manual().and_then(|manual| manual.latest) {
            let (class, zone) = classify_manual_account(account.kind);
            let class = page.t(match class {
                ManualClass::Cash => "wealth.asset_class.cash",
                ManualClass::EuroFund => "wealth.asset_class.euro_fund",
                ManualClass::RealEstate => "wealth.asset_class.real_estate",
                ManualClass::Crypto => "wealth.asset_class.crypto",
                ManualClass::Unallocated => "wealth.unallocated",
            });
            let region = page.t(match zone {
                ManualZone::France => "wealth.region.france",
                ManualZone::Unallocated => "wealth.unallocated",
            });
            items.push(AllocationItem {
                key: key(class, region, &account.currency),
                value: Some(value),
                currency: account.currency.clone(),
            });
        }
    }
    allocate(&items, rates)
}

struct Board {
    wealth: Wealth,
    member: Option<Member>,
    members: Vec<Choice>,
    curve: CurveView,
    changes: Changes,
    references: ReferenceDates,
    is_detail_open: bool,
    /// Opens or closes the detail.
    detail: Link,
    allocation: AllocationView,
    automatic: Automatic,
}

/// Prices the household has a source for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Automatic {
    All,
    Crypto,
    Stocks,
    Nothing,
}

impl Automatic {
    fn new(sources: &PriceSources) -> Self {
        match (sources.has_crypto(), sources.has_stocks()) {
            (true, true) => Self::All,
            (true, false) => Self::Crypto,
            (false, true) => Self::Stocks,
            (false, false) => Self::Nothing,
        }
    }
}

impl Board {
    /// Without a source there is nothing to refresh.
    fn has_refresh_button(&self) -> bool {
        self.automatic != Automatic::Nothing
    }

    /// Age of the newest price shown.
    fn newest_price_age(&self, page: &Page) -> Option<String> {
        self.wealth
            .accounts()
            .flat_map(ValuedAccount::holdings)
            .filter_map(|held| held.asset.last_price_at)
            .max()
            .map(|time| page.price_age(&time))
    }

    /// When the prices change, at the bottom of the page.
    fn prices_note(&self, page: &Page) -> String {
        page.t(match self.automatic {
            Automatic::All => "wealth.automatic.all",
            Automatic::Crypto => "wealth.automatic.crypto",
            Automatic::Stocks => "wealth.automatic.stocks",
            Automatic::Nothing => "wealth.dashboard.manual_prices",
        })
    }

    /// Explains the changes, and the star of the ones that leave something aside.
    fn changes_help(&self, page: &Page) -> String {
        let mut text = page.t("wealth.dashboard.changes_help");
        let prices = match self.automatic {
            Automatic::All => Some("wealth.automatic.all_help"),
            Automatic::Crypto => Some("wealth.automatic.crypto_help"),
            Automatic::Stocks => Some("wealth.automatic.stocks_help"),
            Automatic::Nothing => None,
        };
        if let Some(key) = prices {
            text.push(' ');
            text.push_str(&page.t(key));
        }
        let changes = [&self.changes.day, &self.changes.month, &self.changes.year];
        if changes
            .into_iter()
            .flatten()
            .any(|change| !change.is_complete)
        {
            text.push(' ');
            text.push_str(&page.t("wealth.dashboard.partial_help"));
        }
        text
    }

    async fn load(state: &AppState, page: &Page, query: &Fields) -> Result<Self, AppError> {
        let today = page.now.date();
        let db = &state.db;
        let period = ChosenPeriod::read(query, today);
        let all_members = members::all(db).await?;
        let member = query
            .number("member")
            .and_then(|id| all_members.iter().find(|member| member.id == id).cloned());
        let member_code = |member: &Member| member.id.to_string();
        let axis = Axis::from_code(query.get("axis"));
        let is_detail_open = query.get("detail") == "1";

        let mut address = Address::new(
            "/wealth".to_owned(),
            "/wealth/dashboard".to_owned(),
            vec![
                ("period", period.period.code().to_owned()),
                (
                    "member",
                    member.as_ref().map(member_code).unwrap_or_default(),
                ),
            ],
        );
        if axis != Axis::default() {
            address = address.with("axis", axis.code());
        }
        let detail = if is_detail_open {
            let closed = address.link();
            address = address.with("detail", "1");
            closed
        } else {
            address.with("detail", "1").link()
        };

        let mut wealth = Wealth::load(db, today).await?;
        let of = |wealth: &Wealth| {
            let accounts: Vec<_> = wealth.accounts().collect();
            allocation(page, &accounts, axis, &wealth.rates)
        };
        let household = of(&wealth);
        let mut scope = Scope::Household;
        if let Some(member) = &member {
            wealth = wealth.of_member(member.id);
            scope = Scope::Member(member.id);
        }
        wealth.add_changes(db, period.start, today).await?;
        let curve = wealth_curve(db, &wealth.total, scope, period.start, today).await?;
        let mut choices = vec![(String::new(), page.t("wealth.everybody"))];
        choices.extend(
            all_members
                .iter()
                .map(|member| (member_code(member), page.member(&member.name))),
        );
        Ok(Self {
            changes: total_changes(db, &wealth.total, scope, today).await?,
            references: reference_dates(today),
            allocation: AllocationView::new(axis, of(&wealth), &household),
            members: address.choices("member", choices),
            curve: CurveView::new(
                page,
                CurveInput {
                    title: page.t("wealth.curve.wealth_title"),
                    address,
                    target: "#dashboard",
                    period,
                    curve,
                    unit: Unit::Euros,
                    ends_now: true,
                    average_cost: None,
                    contributions: &[],
                    contributions_note: String::new(),
                    shows_percentage: true,
                    mention: page.t("wealth.curve.with_contributions"),
                },
            )?,
            wealth,
            member,
            is_detail_open,
            detail,
            automatic: Automatic::new(&state.prices),
        })
    }
}

#[derive(Template)]
#[template(path = "wealth/wealth.html")]
struct WealthPage {
    page: Page,
    board: Board,
}

#[derive(Template)]
#[template(path = "wealth/dashboard_part.html")]
struct DashboardPart {
    page: Page,
    board: Board,
}

pub async fn show(
    State(state): State<AppState>,
    page: Page,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let board = Board::load(&state, &page, &query).await?;
    render(&WealthPage { page, board })
}

/// The living part of the page: again every minute, and at each change of choice.
pub async fn part(
    State(state): State<AppState>,
    page: Page,
    headers: HeaderMap,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let board = Board::load(&state, &page, &query).await?;
    let address = board.curve.address.link().page;
    let mut response = render(&DashboardPart { page, board })?;
    // A list has no address of its own, unlike a link.
    if headers
        .get("hx-trigger-name")
        .is_some_and(|name| name == "axis")
    {
        let address = HeaderValue::try_from(address).map_err(anyhow::Error::from)?;
        response.headers_mut().insert("hx-replace-url", address);
    }
    Ok(response)
}
