//! Everything the household typed or received, read for the export. The accounts of the users,
//! their passwords, sessions and logins are not part of it.

use futures_util::TryStreamExt;
use jiff::{Timestamp, civil::Date};
use jiff_sqlx::{Date as SqlDate, Timestamp as SqlTimestamp};
use rust_decimal::Decimal;
use sqlx::{AssertSqlSafe, PgConnection};

/// Tables of the JSON file, each with the order of its rows.
pub const TABLES: &[(&str, &str)] = &[
    ("settings", "id"),
    ("members", "id"),
    ("category_groups", "id"),
    ("categories", "id"),
    ("recurring_entries", "id"),
    ("subscriptions", "id"),
    ("budget_entries", "id"),
    ("logos", "hash"),
    ("default_icons", "kind"),
    ("assets", "id"),
    ("accounts", "id"),
    ("holdings", "id"),
    ("manual_balances", "id"),
    ("contributions", "id"),
    ("prices", "id"),
    ("daily_prices", "asset_id, date"),
    ("exchange_rates", "currency, date"),
    ("snapshots", "account_id, date"),
    ("price_update_runs", "id"),
    ("price_source_incidents", "id"),
    ("tax_parameters", "year, key"),
    ("scenarios", "id"),
];

/// Hands each row to `write`, as a JSON object. One at a time: a table can be large.
pub async fn json_rows(
    db: &mut PgConnection,
    (table, order): (&str, &str),
    mut write: impl FnMut(&str) -> std::io::Result<()>,
) -> anyhow::Result<()> {
    // PostgreSQL writes binary content in hexadecimal: base 64 is what other programs read.
    let row = if table == "logos" {
        "to_jsonb(t) || jsonb_build_object('content', translate(encode(t.content, 'base64'), E'\\n', ''))"
    } else {
        "to_jsonb(t)"
    };
    // Both names come from the list above.
    let query = format!("SELECT ({row})::text FROM {table} t ORDER BY {order}");
    let mut rows = sqlx::query_scalar::<_, String>(AssertSqlSafe(query)).fetch(db);
    while let Some(row) = rows.try_next().await? {
        write(&row)?;
    }
    Ok(())
}

/// One cell of a table, not written in a language yet.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Text(String),
    /// Key of a text, for example "budget.status.actual".
    Key(String),
    /// Name of a member. None for the shared one.
    Member(Option<String>),
    Number(Decimal),
    Whole(i16),
    Flag(bool),
    Month(Date),
    Date(Date),
    Time(Timestamp),
    Empty,
}

fn key(prefix: &str, code: &str) -> Value {
    Value::Key(format!("{prefix}.{code}"))
}

fn or_empty<T>(value: Option<T>, make: impl FnOnce(T) -> Value) -> Value {
    value.map_or(Value::Empty, make)
}

/// Content of a table: names of the columns (`export.column.<name>`), then the rows.
pub struct Table {
    pub columns: &'static [&'static str],
    pub rows: Vec<Vec<Value>>,
}

impl Table {
    fn new<const N: usize>(
        columns: &'static [&'static str; N],
        rows: impl Iterator<Item = [Value; N]>,
    ) -> Self {
        Self {
            columns,
            rows: rows.map(Vec::from).collect(),
        }
    }
}

/// One table of the export: name of its file (`export.file.<code>`) and content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sheet {
    BudgetEntries,
    Categories,
    Subscriptions,
    Accounts,
    Holdings,
    Contributions,
    Prices,
    DailyPrices,
    Snapshots,
    RentalScenarios,
    IncomeTaxScenarios,
    LoanScenarios,
}

impl Sheet {
    pub const ALL: [Self; 12] = [
        Self::BudgetEntries,
        Self::Categories,
        Self::Subscriptions,
        Self::Accounts,
        Self::Holdings,
        Self::Contributions,
        Self::Prices,
        Self::DailyPrices,
        Self::Snapshots,
        Self::RentalScenarios,
        Self::IncomeTaxScenarios,
        Self::LoanScenarios,
    ];

    pub const fn code(self) -> &'static str {
        match self {
            Self::BudgetEntries => "budget_entries",
            Self::Categories => "categories",
            Self::Subscriptions => "subscriptions",
            Self::Accounts => "accounts",
            Self::Holdings => "holdings",
            Self::Contributions => "contributions",
            Self::Prices => "prices",
            Self::DailyPrices => "daily_prices",
            Self::Snapshots => "snapshots",
            Self::RentalScenarios => "rental_scenarios",
            Self::IncomeTaxScenarios => "income_tax_scenarios",
            Self::LoanScenarios => "loan_scenarios",
        }
    }

    pub async fn read(self, db: &mut PgConnection) -> sqlx::Result<Table> {
        match self {
            Self::BudgetEntries => budget_entries(db).await,
            Self::Categories => categories(db).await,
            Self::Subscriptions => subscriptions(db).await,
            Self::Accounts => accounts(db).await,
            Self::Holdings => holdings(db).await,
            Self::Contributions => contributions(db).await,
            Self::Prices => prices(db).await,
            Self::DailyPrices => daily_prices(db).await,
            Self::Snapshots => snapshots(db).await,
            Self::RentalScenarios => rental_scenarios(db).await,
            Self::IncomeTaxScenarios => income_tax_scenarios(db).await,
            Self::LoanScenarios => loan_scenarios(db).await,
        }
    }
}

async fn budget_entries(db: &mut PgConnection) -> sqlx::Result<Table> {
    let rows = sqlx::query!(
        r#"SELECT e.month AS "month: SqlDate", c.name AS category, m.name AS "member?", e.amount,
                  e.status, e.source, e.note, e.created_at AS "created_at: SqlTimestamp"
           FROM budget_entries e
           JOIN categories c ON c.id = e.category_id JOIN members m ON m.id = e.member_id
           ORDER BY e.month, e.id"#
    )
    .fetch_all(db)
    .await?;
    let columns = &[
        "month",
        "category",
        "member",
        "amount",
        "status",
        "source",
        "note",
        "created_at",
    ];
    let rows = rows.into_iter().map(|row| {
        [
            Value::Month(row.month.to_jiff()),
            Value::Text(row.category),
            Value::Member(row.member),
            Value::Number(row.amount),
            key("budget.status", &row.status),
            key("budget.source", &row.source),
            Value::Text(row.note),
            Value::Time(row.created_at.to_jiff()),
        ]
    });
    Ok(Table::new(columns, rows))
}

async fn categories(db: &mut PgConnection) -> sqlx::Result<Table> {
    let rows = sqlx::query!(
        "SELECT g.name AS group_name, c.name, c.direction, c.kind, c.is_fixed_cost,
                c.is_off_account, c.is_active
         FROM categories c JOIN category_groups g ON g.id = c.group_id
         ORDER BY g.sort_order, c.sort_order, c.id"
    )
    .fetch_all(db)
    .await?;
    let columns = &[
        "group",
        "category",
        "direction",
        "kind",
        "is_fixed_cost",
        "is_off_account",
        "is_active",
    ];
    let rows = rows.into_iter().map(|row| {
        [
            Value::Text(row.group_name),
            Value::Text(row.name),
            key("budget.direction", &row.direction),
            key("budget.kind", &row.kind),
            Value::Flag(row.is_fixed_cost),
            Value::Flag(row.is_off_account),
            Value::Flag(row.is_active),
        ]
    });
    Ok(Table::new(columns, rows))
}

async fn subscriptions(db: &mut PgConnection) -> sqlx::Result<Table> {
    let rows = sqlx::query!(
        r#"SELECT s.name, c.name AS category, m.name AS "member?", r.amount, r.frequency,
                  s.day_of_month, r.start_month AS "start_month: SqlDate",
                  r.end_month AS "end_month: SqlDate", r.is_active,
                  s.decision_deadline AS "decision_deadline: SqlDate", s.reminder_days, s.note,
                  s.icon_choice, s.pictogram
           FROM subscriptions s
           JOIN recurring_entries r ON r.id = s.recurring_entry_id
           JOIN categories c ON c.id = r.category_id JOIN members m ON m.id = r.member_id
           ORDER BY s.name, s.id"#
    )
    .fetch_all(db)
    .await?;
    let columns = &[
        "name",
        "category",
        "member",
        "amount",
        "frequency",
        "day_of_month",
        "start_month",
        "end_month",
        "is_active",
        "decision_deadline",
        "reminder_days",
        "note",
        "icon_choice",
        "pictogram",
    ];
    let rows = rows.into_iter().map(|row| {
        [
            Value::Text(row.name),
            Value::Text(row.category),
            Value::Member(row.member),
            Value::Number(row.amount),
            key("budget.frequency", &row.frequency),
            Value::Whole(row.day_of_month),
            Value::Month(row.start_month.to_jiff()),
            or_empty(row.end_month, |month| Value::Month(month.to_jiff())),
            Value::Flag(row.is_active),
            or_empty(row.decision_deadline, |date| Value::Date(date.to_jiff())),
            Value::Whole(row.reminder_days),
            Value::Text(row.note),
            key("icon_choice", &row.icon_choice),
            or_empty(row.pictogram, |code| key("pictogram", &code)),
        ]
    });
    Ok(Table::new(columns, rows))
}

async fn accounts(db: &mut PgConnection) -> sqlx::Result<Table> {
    let rows = sqlx::query!(
        r#"SELECT a.name, a.kind, a.institution, m.name AS "owner?", a.currency, a.tracking_mode,
                  a.is_active, a.icon_choice, a.pictogram
           FROM accounts a JOIN members m ON m.id = a.owner_id ORDER BY a.sort_order, a.name, a.id"#
    )
    .fetch_all(db)
    .await?;
    let columns = &[
        "account",
        "kind",
        "institution",
        "owner",
        "currency",
        "tracking_mode",
        "is_active",
        "icon_choice",
        "pictogram",
    ];
    let rows = rows.into_iter().map(|row| {
        [
            Value::Text(row.name),
            key("wealth.account_kind", &row.kind),
            Value::Text(row.institution),
            Value::Member(row.owner),
            Value::Text(row.currency),
            key("wealth.tracking_mode", &row.tracking_mode),
            Value::Flag(row.is_active),
            key("icon_choice", &row.icon_choice),
            or_empty(row.pictogram, |code| key("pictogram", &code)),
        ]
    });
    Ok(Table::new(columns, rows))
}

async fn holdings(db: &mut PgConnection) -> sqlx::Result<Table> {
    let rows = sqlx::query!(
        r#"SELECT a.name AS account, s.name AS asset, s.isin, s.symbol, h.quantity, h.average_cost,
                  s.currency, s.last_price, s.last_price_at AS "last_price_at: SqlTimestamp",
                  s.icon_choice, s.pictogram
           FROM holdings h JOIN accounts a ON a.id = h.account_id JOIN assets s ON s.id = h.asset_id
           ORDER BY a.name, s.name, h.id"#
    )
    .fetch_all(db)
    .await?;
    let columns = &[
        "account",
        "asset",
        "isin",
        "symbol",
        "quantity",
        "average_cost",
        "currency",
        "last_price",
        "priced_at",
        "icon_choice",
        "pictogram",
    ];
    let rows = rows.into_iter().map(|row| {
        [
            Value::Text(row.account),
            Value::Text(row.asset),
            Value::Text(row.isin),
            Value::Text(row.symbol),
            Value::Number(row.quantity),
            Value::Number(row.average_cost),
            Value::Text(row.currency),
            or_empty(row.last_price, Value::Number),
            or_empty(row.last_price_at, |time| Value::Time(time.to_jiff())),
            key("icon_choice", &row.icon_choice),
            or_empty(row.pictogram, |code| key("pictogram", &code)),
        ]
    });
    Ok(Table::new(columns, rows))
}

async fn contributions(db: &mut PgConnection) -> sqlx::Result<Table> {
    let rows = sqlx::query!(
        r#"SELECT a.name AS account, c.date AS "date: SqlDate", c.kind, c.amount, a.currency, c.label
           FROM contributions c JOIN accounts a ON a.id = c.account_id
           ORDER BY a.name, c.date, c.id"#
    )
    .fetch_all(db)
    .await?;
    let columns = &["account", "date", "kind", "amount", "currency", "label"];
    let rows = rows.into_iter().map(|row| {
        [
            Value::Text(row.account),
            Value::Date(row.date.to_jiff()),
            key("wealth.contribution_kind", &row.kind),
            Value::Number(row.amount),
            Value::Text(row.currency),
            Value::Text(row.label),
        ]
    });
    Ok(Table::new(columns, rows))
}

async fn prices(db: &mut PgConnection) -> sqlx::Result<Table> {
    let rows = sqlx::query!(
        r#"SELECT s.name AS asset, p.priced_at AS "priced_at: SqlTimestamp", p.price, s.currency,
                  p.source
           FROM prices p JOIN assets s ON s.id = p.asset_id ORDER BY s.name, p.priced_at, p.id"#
    )
    .fetch_all(db)
    .await?;
    let columns = &["asset", "price_time", "price", "currency", "source"];
    let rows = rows.into_iter().map(|row| {
        [
            Value::Text(row.asset),
            Value::Time(row.priced_at.to_jiff()),
            Value::Number(row.price),
            Value::Text(row.currency),
            key("wealth.price_origin", &row.source),
        ]
    });
    Ok(Table::new(columns, rows))
}

async fn daily_prices(db: &mut PgConnection) -> sqlx::Result<Table> {
    let rows = sqlx::query!(
        r#"SELECT s.name AS asset, p.date AS "date: SqlDate", p.price, p.currency, p.quantity,
                  p.value_eur, p.source, p.priced_at AS "priced_at: SqlTimestamp"
           FROM daily_prices p JOIN assets s ON s.id = p.asset_id ORDER BY s.name, s.id, p.date"#
    )
    .fetch_all(db)
    .await?;
    let columns = &[
        "asset",
        "date",
        "price",
        "currency",
        "quantity",
        "value_eur",
        "source",
        "priced_at",
    ];
    let rows = rows.into_iter().map(|row| {
        [
            Value::Text(row.asset),
            Value::Date(row.date.to_jiff()),
            Value::Number(row.price),
            Value::Text(row.currency),
            or_empty(row.quantity, Value::Number),
            or_empty(row.value_eur, Value::Number),
            key("wealth.price_origin", &row.source),
            or_empty(row.priced_at, |time| Value::Time(time.to_jiff())),
        ]
    });
    Ok(Table::new(columns, rows))
}

async fn snapshots(db: &mut PgConnection) -> sqlx::Result<Table> {
    let rows = sqlx::query!(
        r#"SELECT s.date AS "date: SqlDate", a.name AS account, s.value_eur, s.unrealised_gain_eur,
                  s.is_complete
           FROM snapshots s JOIN accounts a ON a.id = s.account_id ORDER BY s.date, a.name, a.id"#
    )
    .fetch_all(db)
    .await?;
    let columns = &["date", "account", "value_eur", "gain_eur", "is_complete"];
    let rows = rows.into_iter().map(|row| {
        [
            Value::Date(row.date.to_jiff()),
            Value::Text(row.account),
            Value::Number(row.value_eur),
            or_empty(row.unrealised_gain_eur, Value::Number),
            Value::Flag(row.is_complete),
        ]
    });
    Ok(Table::new(columns, rows))
}

struct ScenarioRow {
    name: String,
    /// Of the rent or of the income, when the module has one.
    year: String,
    notes: String,
    inputs: String,
    created_at: Timestamp,
    updated_at: Timestamp,
}

async fn scenarios(db: &mut PgConnection, module: &str) -> sqlx::Result<Vec<ScenarioRow>> {
    let rows = sqlx::query!(
        r#"SELECT name, COALESCE(inputs ->> 'year', '') AS "year!", notes, inputs::text AS "inputs!",
                  created_at AS "created_at: SqlTimestamp", updated_at AS "updated_at: SqlTimestamp"
           FROM scenarios WHERE module = $1 ORDER BY name, id"#,
        module
    )
    .fetch_all(db)
    .await?;
    let rows = rows.into_iter().map(|row| ScenarioRow {
        name: row.name,
        year: row.year,
        notes: row.notes,
        inputs: row.inputs,
        created_at: row.created_at.to_jiff(),
        updated_at: row.updated_at.to_jiff(),
    });
    Ok(rows.collect())
}

async fn rental_scenarios(db: &mut PgConnection) -> sqlx::Result<Table> {
    let rows = scenarios(db, "rental").await?.into_iter();
    let columns = &[
        "name",
        "tax_year",
        "notes",
        "inputs",
        "created_at",
        "updated_at",
    ];
    let rows = rows.map(|row| {
        [
            Value::Text(row.name),
            Value::Text(row.year),
            Value::Text(row.notes),
            Value::Text(row.inputs),
            Value::Time(row.created_at),
            Value::Time(row.updated_at),
        ]
    });
    Ok(Table::new(columns, rows))
}

async fn income_tax_scenarios(db: &mut PgConnection) -> sqlx::Result<Table> {
    let rows = scenarios(db, "income_tax").await?.into_iter();
    let columns = &["name", "income_year", "inputs", "created_at", "updated_at"];
    let rows = rows.map(|row| {
        [
            Value::Text(row.name),
            Value::Text(row.year),
            Value::Text(row.inputs),
            Value::Time(row.created_at),
            Value::Time(row.updated_at),
        ]
    });
    Ok(Table::new(columns, rows))
}

async fn loan_scenarios(db: &mut PgConnection) -> sqlx::Result<Table> {
    let rows = scenarios(db, "loan").await?.into_iter();
    let columns = &["name", "inputs", "created_at", "updated_at"];
    let rows = rows.map(|row| {
        [
            Value::Text(row.name),
            Value::Text(row.inputs),
            Value::Time(row.created_at),
            Value::Time(row.updated_at),
        ]
    });
    Ok(Table::new(columns, rows))
}
