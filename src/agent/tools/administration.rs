//! The lists of the administration that help an agent. The fields of each are written here: one
//! added later to a table is never shown by itself. No user name, no mail address, no logo.

use serde_json::{Value, json};
use sqlx::PgConnection;

use super::{
    Call, ToolError,
    json::{exact, filled, sentence},
    params::{as_year, member_code},
    refuse,
};
use crate::{
    db::{
        admin::{budget, tax_parameters, wealth},
        members,
    },
    domain::coded::coded,
    web::{admin::tax_parameters::shown_parameters, error::AppError, page::month_code},
};

const ROWS_PER_PAGE: usize = 50;

coded!(Section {
    Members = "members",
    Categories = "categories",
    RecurringEntries = "recurring_entries",
    Assets = "assets",
    TaxParameters = "tax_parameters",
    Accounts = "accounts",
});

impl Section {
    const fn content(self) -> &'static str {
        match self {
            Self::Members => "members of the household",
            Self::Categories => "categories of the budget, archived ones included",
            Self::RecurringEntries => "what comes back in the budget, stopped ones included",
            Self::Assets => "assets, and where their prices come from",
            Self::TaxParameters => {
                "tax brackets and limits by year; search: a year (2026) or a word"
            }
            Self::Accounts => "accounts and investments, closed ones included",
        }
    }
}

/// A row, and the texts where a search looks.
struct Row {
    searched: Vec<String>,
    shown: Value,
}

async fn categories(db: &mut PgConnection) -> Result<Vec<Row>, AppError> {
    let groups = budget::groups(&mut *db, None).await?;
    let section_of = |id| {
        groups
            .iter()
            .find(|group| group.id == id)
            .map(|group| group.section)
    };
    let categories = budget::categories(db, None).await?.into_iter();
    let row = |category: budget::Category| Row {
        shown: json!({
            "number": category.id,
            "name": category.name,
            "direction": if category.is_credit { "credit" } else { "debit" },
            "kind": category.kind,
            "is_fixed_cost": category.is_fixed_cost,
            "is_off_account": category.is_off_account,
            "group": category.group_name,
            "section": section_of(category.group_id),
            "sort_order": category.sort_order,
            "is_active": category.is_active,
        }),
        searched: vec![category.name],
    };
    Ok(categories.map(row).collect())
}

async fn recurring_entries(db: &mut PgConnection) -> Result<Vec<Row>, AppError> {
    let entries = budget::recurring(db, None).await?.into_iter();
    let row = |entry: budget::Recurring| Row {
        shown: json!({
            "number": entry.id,
            "category": entry.category_name,
            "amount": exact(entry.amount),
            "currency": "EUR",
            "member": member_code(entry.member_name.as_deref()),
            "frequency": entry.frequency.code(),
            "start_month": month_code(entry.start_month),
            "end_month": entry.end_month.map(month_code),
            "note": entry.note,
            "is_active": entry.is_active,
        }),
        searched: vec![entry.note, entry.category_name],
    };
    Ok(entries.map(row).collect())
}

async fn assets(call: &Call<'_>, db: &mut PgConnection) -> Result<Vec<Row>, AppError> {
    let assets = wealth::assets(db, None).await?.into_iter();
    let row = |asset: wealth::AssetRow| {
        let fields = asset.fields;
        Row {
            shown: json!({
                "number": asset.id,
                "name": fields.name,
                "isin": filled(&fields.isin),
                "symbol": filled(&fields.symbol),
                "kind": fields.kind,
                "currency": fields.currency,
                "price_source": fields.price_source,
                "asset_class": fields.asset_class,
                "region": fields.region,
                "sector": filled(&fields.sector),
                "last_price": exact(asset.last_price),
                "priced_at": asset.last_price_at.map(|time| call.time(time)),
                "source_of_the_last_price": asset.last_price_source,
            }),
            searched: vec![fields.name, fields.isin, fields.symbol],
        }
    };
    Ok(assets.map(row).collect())
}

async fn accounts(db: &mut PgConnection) -> Result<Vec<Row>, AppError> {
    let accounts = wealth::accounts(db, None).await?.into_iter();
    let row = |account: wealth::AccountRow| {
        let fields = account.fields;
        Row {
            shown: json!({
                "number": account.id,
                "name": fields.name,
                "kind": fields.kind,
                "institution": filled(&fields.institution),
                "owner": member_code(account.owner_name.as_deref()),
                "currency": fields.currency,
                "tracking_mode": fields.tracking_mode,
                "is_active": fields.is_active,
                "sort_order": fields.sort_order,
            }),
            searched: vec![fields.name, fields.institution],
        }
    };
    Ok(accounts.map(row).collect())
}

/// Those of the modules in use.
async fn parameters(
    call: &Call<'_>,
    db: &mut PgConnection,
    year: Option<i16>,
) -> Result<Vec<Row>, AppError> {
    let shown = shown_parameters(call.page.modules)?;
    let rows = match year {
        Some(year) => tax_parameters::of_year(db, year, None).await?,
        None => tax_parameters::all(db).await?,
    };
    let row = |row: tax_parameters::ParameterRow| {
        let key = row.parameter.key();
        let label = sentence(&call.page.t(&format!("tax_parameter.{key}")));
        Row {
            shown: json!({
                "object_id": format!("{}-{key}", row.year),
                "year": row.year,
                "key": key,
                "label": label,
                "value": exact(row.value),
                "source": filled(&row.source),
                "is_estimate": row.is_estimate,
            }),
            searched: vec![key.to_owned(), label, row.source],
        }
    };
    let rows = rows
        .into_iter()
        .filter(|row| shown.contains(&row.parameter));
    Ok(rows.map(row).collect())
}

async fn members(call: &Call<'_>) -> Result<Vec<Row>, AppError> {
    let members = members::listed(call.db).await?.into_iter();
    let row = |member: members::ListedMember| {
        let code = member_code(member.name.as_deref());
        Row {
            shown: json!({
                "number": member.id,
                "name": code,
                "sort_order": member.sort_order,
                "has_a_user_account": member.has_account,
            }),
            searched: vec![code],
        }
    };
    Ok(members.map(row).collect())
}

pub async fn list(call: &Call<'_>) -> Result<Value, ToolError> {
    if !call.caller.can_read_admin {
        return refuse(
            "This token may not read the administration. An administrator gives this right in \
             P\u{e9}cule, on the page of the token.",
        );
    }
    // Nothing to show there when the three simulators are off.
    let has_simulator = !call.enabled_simulators().is_empty();
    let sections: Vec<_> = Section::ALL
        .iter()
        .copied()
        .filter(|section| has_simulator || *section != Section::TaxParameters)
        .collect();
    let Some(section) = call.arguments.code("section", &sections, Section::code)? else {
        let sections = sections.into_iter();
        let sections =
            sections.map(|section| json!({"section": section, "content": section.content()}));
        return Ok(json!({
            "sections": sections.collect::<Vec<_>>(),
            "help": "Call this tool again with a section.",
        }));
    };
    let search = call.arguments.search("search")?;
    let page = call.arguments.page()?;
    let year = as_year(&search).filter(|_| section == Section::TaxParameters);
    let mut db = call.db.acquire().await?;
    let mut rows = match section {
        Section::Members => members(call).await?,
        Section::Categories => categories(&mut db).await?,
        Section::RecurringEntries => recurring_entries(&mut db).await?,
        Section::Assets => assets(call, &mut db).await?,
        Section::TaxParameters => parameters(call, &mut db, year).await?,
        Section::Accounts => accounts(&mut db).await?,
    };
    if year.is_none() {
        let wanted = search.to_lowercase();
        let is_found = |text: &String| text.to_lowercase().contains(&wanted);
        rows.retain(|row| row.searched.iter().any(is_found));
    }
    let total = rows.len();
    let pages = total.div_ceil(ROWS_PER_PAGE).max(1);
    let number = usize::try_from(page).unwrap_or(usize::MAX);
    if number > pages {
        return refuse(format!("There is no page {page}. The last one is {pages}."));
    }
    let rows = rows.into_iter().skip((number - 1) * ROWS_PER_PAGE);
    let rows: Vec<_> = rows.take(ROWS_PER_PAGE).map(|row| row.shown).collect();
    Ok(json!({
        "section": section,
        "search": filled(&search),
        "total": total,
        "page": page,
        "pages": pages,
        "rows": rows,
    }))
}
