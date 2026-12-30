//! Lists of the administration: the same page for all of them.

use askama::{Template, filters::Safe};
use axum::response::Response;

use crate::{
    db::admin::Part,
    web::{
        error::AppError,
        form::Fields,
        page::{Page, render},
    },
};

const ROWS_PER_PAGE: i64 = 100;
const LAST_PAGE: i64 = 100_000;

pub enum Cell {
    Text(String),
    /// Set on the right.
    Number(String),
    Flag(bool),
    /// "#3d7cc9".
    Color(String),
    /// Made by our own code, never something typed.
    Drawing(Safe<String>),
}

impl Cell {
    pub const fn is_number(&self) -> bool {
        matches!(self, Self::Number(_))
    }
}

/// A button at the end of a row.
pub enum RowAction {
    /// Opens a page.
    Open { address: String, text: String },
    /// Acts at once.
    Post { address: String, text: String },
}

pub struct Row {
    /// Page of the object. The first cell is the link.
    pub address: Option<String>,
    pub cells: Vec<Cell>,
    pub action: Option<RowAction>,
    /// Sent when the row is ticked, in a list with a [`Selection`].
    pub choice: Option<String>,
}

impl Row {
    pub const fn new(cells: Vec<Cell>) -> Self {
        Self {
            address: None,
            cells,
            action: None,
            choice: None,
        }
    }

    pub fn linked(address: String, cells: Vec<Cell>) -> Self {
        Self {
            address: Some(address),
            ..Self::new(cells)
        }
    }
}

/// What to do with the rows that are ticked.
pub struct Selection {
    pub address: &'static str,
    pub text: String,
}

pub struct Choice {
    pub value: String,
    pub label: String,
    pub is_chosen: bool,
}

/// A choice above the list. Changing it reloads the page.
pub enum Filter {
    Search {
        value: String,
    },
    Select {
        name: &'static str,
        label: String,
        choices: Vec<Choice>,
    },
}

impl Filter {
    /// `choices` are values and names. The first choice, "all", is added.
    pub fn select(
        page: &Page,
        query: &Fields,
        name: &'static str,
        choices: impl IntoIterator<Item = (String, String)>,
    ) -> Self {
        let chosen = query.get(name);
        let all = Choice {
            value: String::new(),
            label: page.t("admin.list.all"),
            is_chosen: chosen.is_empty(),
        };
        let others = choices.into_iter().map(|(value, label)| Choice {
            is_chosen: value == chosen,
            value,
            label,
        });
        Self::Select {
            name,
            label: page.field_name(name),
            choices: std::iter::once(all).chain(others).collect(),
        }
    }

    pub fn search(query: &Fields) -> Self {
        Self::Search {
            value: query.get("search").to_owned(),
        }
    }
}

/// Whether a text searched for is in one of these, whatever the case.
pub fn is_found(query: &Fields, texts: &[&str]) -> bool {
    let searched = query.get("search").to_lowercase();
    searched.is_empty()
        || texts
            .iter()
            .any(|text| text.to_lowercase().contains(&searched))
}

/// Whether a filter lets this value through.
pub fn is_kept(query: &Fields, name: &str, value: &str) -> bool {
    let chosen = query.get(name);
    chosen.is_empty() || chosen == value
}

/// A page of a long list.
#[derive(Debug, Clone, Copy)]
pub struct Paging {
    number: i64,
}

impl Paging {
    pub fn read(query: &Fields) -> Self {
        let number = query.number("page").unwrap_or(1);
        Self {
            number: number.clamp(1, LAST_PAGE),
        }
    }

    /// One row more than a page: it tells whether there is a next one.
    pub const fn part(self) -> Part {
        Part {
            limit: ROWS_PER_PAGE + 1,
            offset: (self.number - 1) * ROWS_PER_PAGE,
        }
    }
}

pub struct List {
    /// Page of the administration, also in the name of its texts.
    pub subject: &'static str,
    /// Names of the fields shown: `admin.field.<name>`.
    pub columns: Vec<&'static str>,
    pub rows: Vec<Row>,
    pub filters: Vec<Filter>,
    /// Address of the page that adds one.
    pub new_address: Option<String>,
    /// Buttons above the list.
    pub actions: Vec<RowAction>,
    /// Button under the list, for the ticked rows.
    pub selection: Option<Selection>,
    pub previous: Option<String>,
    pub next: Option<String>,
}

impl List {
    pub fn new(subject: &'static str, columns: &[&'static str], rows: Vec<Row>) -> Self {
        Self {
            subject,
            columns: columns.to_vec(),
            rows,
            filters: Vec::new(),
            new_address: None,
            actions: Vec::new(),
            selection: None,
            previous: None,
            next: None,
        }
    }

    #[must_use]
    pub fn with_filters(mut self, filters: Vec<Filter>) -> Self {
        self.filters = filters;
        self
    }

    #[must_use]
    pub fn with_actions(mut self, actions: Vec<RowAction>) -> Self {
        self.actions = actions;
        self
    }

    pub fn has_row_actions(&self) -> bool {
        self.rows.iter().any(|row| row.action.is_some())
    }

    /// Rank, name of the column and content of each cell.
    pub fn cells<'a>(
        &'a self,
        row: &'a Row,
    ) -> impl Iterator<Item = (usize, &'static str, &'a Cell)> {
        let columns = self.columns.iter().copied().zip(&row.cells);
        columns
            .enumerate()
            .map(|(rank, (column, cell))| (rank, column, cell))
    }

    /// Links to the pages before and after this one. The rows come from [`Paging::part`].
    #[must_use]
    pub fn with_paging(mut self, page: &Page, query: &Fields, paging: Paging) -> Self {
        let address = |number: i64| {
            let mut address = format!("{}?page={number}", page.path);
            for (name, value) in query.iter() {
                if name != "page" && !value.is_empty() {
                    address.push_str(&format!("&{}={}", encode(name), encode(value)));
                }
            }
            address
        };
        let page_length = usize::try_from(ROWS_PER_PAGE).unwrap_or(usize::MAX);
        if self.rows.len() > page_length {
            self.rows.truncate(page_length);
            self.next = Some(address(paging.number + 1));
        }
        if paging.number > 1 {
            self.previous = Some(address(paging.number - 1));
        }
        self
    }
}

impl Page {
    /// Name of a page of the administration.
    pub fn subject_name(&self, subject: &str) -> String {
        self.t(&format!("admin.subject.{subject}"))
    }

    pub fn field_name(&self, field: &str) -> String {
        self.t(&format!("admin.field.{field}"))
    }
}

fn encode(text: &str) -> String {
    text.bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-_.".contains(&byte) {
                char::from(byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

#[derive(Template)]
#[template(path = "admin/list.html")]
struct ListPage {
    page: Page,
    list: List,
}

impl ListPage {
    /// Sentence under the title, for the pages that need one.
    fn about(&self) -> String {
        about(&self.page, self.list.subject)
    }
}

/// What a page is for. Empty when its title says it all.
pub fn about(page: &Page, subject: &str) -> String {
    let key = match subject {
        "agent_calls" => "admin.about.agent_calls",
        "agent_proposals" => "admin.about.agent_proposals",
        "agent_tokens" => "admin.about.agent_tokens",
        "accounts" => "admin.about.accounts",
        "budget_entries" => "admin.about.budget_entries",
        "changes" => "admin.about.changes",
        "daily_prices" => "admin.about.daily_prices",
        "default_icons" => "admin.about.default_icons",
        "exchange_rates" => "admin.about.exchange_rates",
        "members" => "admin.about.members",
        "price_incidents" => "admin.about.price_incidents",
        "price_updates" => "admin.about.price_updates",
        "recurring_entries" => "admin.about.recurring_entries",
        "scenarios" => "admin.about.scenarios",
        "snapshots" => "admin.about.snapshots",
        "subscriptions" => "admin.about.subscriptions",
        "tax_parameters" => "admin.about.tax_parameters",
        "users" => "admin.about.users",
        _ => return String::new(),
    };
    page.t(key)
}

pub fn show(page: Page, list: List) -> Result<Response, AppError> {
    render(&ListPage { page, list })
}
