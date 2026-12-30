//! Groups, categories and recurring entries.

use sqlx::PgConnection;

use super::{
    editor::{
        Checked, Choice, Context, Control, Deletion, Editor, Input, Object, Paths, Saved, Section,
        choices, paths,
    },
    list::{Cell, Filter, List, Row, is_found, is_kept},
    people::{LAST_ORDER, sort_order_input},
};
use crate::{
    db::{
        admin::budget::{self, Category, Group, Recurring},
        budget::entries::sync_month,
        members,
    },
    domain::{
        budget::{Kind, Section as YearSection},
        subscriptions::Frequency,
    },
    web::{
        error::AppError,
        form::{Fields, FormReader, FormState, checkbox_value},
        page::{Page, month_code, read_id},
    },
};

const NOTE_CHARS: usize = 200;

fn section_name(page: &Page, section: YearSection) -> String {
    page.t(&format!("budget.section.{}", section.code()))
}

fn kind_name(page: &Page, kind: Kind) -> String {
    page.t(&format!("budget.kind.{}", kind.code()))
}

pub fn frequency_name(page: &Page, frequency: Frequency) -> String {
    page.t(&format!("budget.frequency.{}", frequency.code()))
}

fn is_hex_color(text: &str) -> bool {
    text.strip_prefix('#')
        .is_some_and(|digits| digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub struct Groups;

impl Editor for Groups {
    const PATHS: Paths = paths!("/admin/category-groups");
    const SUBJECT: &'static str = "category_groups";

    async fn list(
        context: &Context<'_>,
        db: &mut PgConnection,
        _query: &Fields,
    ) -> Result<List, AppError> {
        let rows = budget::groups(db, None).await?.into_iter().map(|group| {
            Row::linked(
                Self::PATHS.object(group.id),
                vec![
                    Cell::Text(group.name),
                    Cell::Color(group.color),
                    Cell::Text(section_name(context.page, group.section)),
                    Cell::Number(group.sort_order.to_string()),
                ],
            )
        });
        let columns = ["name", "color", "section", "sort_order"];
        Ok(List::new(Self::SUBJECT, &columns, rows.collect()))
    }

    async fn load(
        _page: &Page,
        db: &mut PgConnection,
        key: &str,
    ) -> Result<Option<Object>, AppError> {
        let group = budget::groups(db, Some(read_id(key)?)).await?.pop();
        Ok(group.map(|group| Object {
            form: FormState::new([
                ("name", group.name.clone()),
                ("color", group.color),
                ("section", group.section.code().to_owned()),
                ("sort_order", group.sort_order.to_string()),
            ]),
            name: group.name,
        }))
    }

    fn blank(_page: &Page, _query: &Fields) -> FormState {
        FormState::new([
            ("color", "#3d7cc9".to_owned()),
            ("section", YearSection::Everyday.code().to_owned()),
            ("sort_order", "0".to_owned()),
        ])
    }

    async fn sections(
        page: &Page,
        _db: &mut PgConnection,
        _key: Option<&str>,
    ) -> Result<Vec<Section>, AppError> {
        let sections = choices(YearSection::ALL, YearSection::code, |section| {
            section_name(page, section)
        });
        Ok(vec![Section::new(vec![
            Input::new(page, "name", Control::Text { max: 60 }),
            Input::new(page, "color", Control::Color),
            Input::new(page, "section", Control::Select(sections))
                .help(page.t("admin.help.section")),
            sort_order_input(page),
        ])])
    }

    async fn save(
        context: &Context<'_>,
        db: &mut PgConnection,
        key: Option<&str>,
        form: &mut FormReader<'_>,
        _file: Option<Vec<u8>>,
    ) -> Result<Option<Saved>, AppError> {
        let name = form.required_text("name", 60);
        let color = form.required_text("color", 7);
        if !color.is_empty() && !is_hex_color(&color) {
            form.refuse("color", context.page.t("admin.problem.color"));
        }
        let section = form.choice("section", YearSection::from_code);
        let order = form.whole_number("sort_order", 0, LAST_ORDER);
        let (true, Some(section), Some(sort_order)) = (form.state.is_valid(), section, order)
        else {
            return Ok(None);
        };
        let group = Group {
            id: 0,
            name,
            color,
            section,
            sort_order,
        };
        let id = key.map(read_id).transpose()?;
        Ok(Some(Saved::new(budget::save_group(db, id, &group).await?)))
    }

    async fn delete(
        _context: &Context<'_>,
        db: &mut PgConnection,
        key: &str,
    ) -> Result<Deletion, AppError> {
        budget::delete_group(db, read_id(key)?).await?;
        Ok(Deletion::Done)
    }
}

pub struct Categories;

fn direction_name(page: &Page, is_credit: bool) -> String {
    page.t(if is_credit {
        "budget.direction.credit"
    } else {
        "budget.direction.debit"
    })
}

const fn direction_code(is_credit: bool) -> &'static str {
    if is_credit { "credit" } else { "debit" }
}

impl Editor for Categories {
    const PATHS: Paths = paths!("/admin/categories");
    const SUBJECT: &'static str = "categories";

    async fn list(
        context: &Context<'_>,
        db: &mut PgConnection,
        query: &Fields,
    ) -> Result<List, AppError> {
        let page = context.page;
        let groups = budget::groups(db, None).await?;
        let groups = groups
            .into_iter()
            .map(|group| (group.id.to_string(), group.name));
        let filters = vec![
            Filter::search(query),
            Filter::select(page, query, "group", groups),
            Filter::select(
                page,
                query,
                "kind",
                Kind::ALL
                    .iter()
                    .map(|kind| (kind.code().to_owned(), kind_name(page, *kind))),
            ),
        ];
        let rows = budget::categories(db, None)
            .await?
            .into_iter()
            .filter(|category| {
                is_found(query, &[&category.name])
                    && is_kept(query, "group", &category.group_id.to_string())
                    && is_kept(query, "kind", category.kind.code())
            })
            .map(|category| {
                Row::linked(
                    Self::PATHS.object(category.id),
                    vec![
                        Cell::Text(category.name),
                        Cell::Text(category.group_name),
                        Cell::Text(direction_name(page, category.is_credit)),
                        Cell::Text(kind_name(page, category.kind)),
                        Cell::Flag(category.is_fixed_cost),
                        Cell::Flag(category.is_off_account),
                        Cell::Number(category.sort_order.to_string()),
                        Cell::Flag(category.is_active),
                    ],
                )
            });
        let columns = [
            "name",
            "group",
            "direction",
            "kind",
            "is_fixed_cost",
            "is_off_account",
            "sort_order",
            "is_active",
        ];
        Ok(List::new(Self::SUBJECT, &columns, rows.collect()).with_filters(filters))
    }

    async fn load(
        _page: &Page,
        db: &mut PgConnection,
        key: &str,
    ) -> Result<Option<Object>, AppError> {
        let category = budget::categories(db, Some(read_id(key)?)).await?.pop();
        Ok(category.map(|category| Object {
            form: FormState::new([
                ("name", category.name.clone()),
                ("group", category.group_id.to_string()),
                ("direction", direction_code(category.is_credit).to_owned()),
                ("kind", category.kind.code().to_owned()),
                ("is_fixed_cost", checkbox_value(category.is_fixed_cost)),
                ("is_off_account", checkbox_value(category.is_off_account)),
                ("sort_order", category.sort_order.to_string()),
                ("is_active", checkbox_value(category.is_active)),
            ]),
            name: category.name,
        }))
    }

    fn blank(_page: &Page, _query: &Fields) -> FormState {
        FormState::new([
            ("is_active", checkbox_value(true)),
            ("sort_order", "0".to_owned()),
        ])
    }

    async fn sections(
        page: &Page,
        db: &mut PgConnection,
        _key: Option<&str>,
    ) -> Result<Vec<Section>, AppError> {
        let groups = budget::groups(db, None).await?;
        let groups = groups
            .into_iter()
            .map(|group| Choice::new(group.id, group.name));
        let directions = [true, false].map(|is_credit| {
            Choice::new(direction_code(is_credit), direction_name(page, is_credit))
        });
        let kinds = choices(Kind::ALL, Kind::code, |kind| kind_name(page, kind));
        Ok(vec![Section::new(vec![
            Input::new(page, "name", Control::Text { max: 80 }),
            Input::new(page, "group", Control::Select(with_blank(page, groups))),
            Input::new(
                page,
                "direction",
                Control::Select(with_blank(page, directions)),
            ),
            Input::new(page, "kind", Control::Select(with_blank(page, kinds))),
            Input::new(page, "is_fixed_cost", Control::Checkbox)
                .help(page.t("admin.help.is_fixed_cost")),
            Input::new(page, "is_off_account", Control::Checkbox)
                .help(page.t("admin.help.is_off_account")),
            sort_order_input(page),
            Input::new(page, "is_active", Control::Checkbox)
                .help(page.t("admin.help.category_active")),
        ])])
    }

    async fn save(
        context: &Context<'_>,
        db: &mut PgConnection,
        key: Option<&str>,
        form: &mut FormReader<'_>,
        _file: Option<Vec<u8>>,
    ) -> Result<Option<Saved>, AppError> {
        let Some(category) = Self::read(context.page, db, key, form).await? else {
            return Ok(None);
        };
        let id = key.map(read_id).transpose()?;
        let id = budget::save_category(db, id, &category).await?;
        Ok(Some(Saved::new(id)))
    }

    async fn delete(
        _context: &Context<'_>,
        db: &mut PgConnection,
        key: &str,
    ) -> Result<Deletion, AppError> {
        budget::delete_category(db, read_id(key)?).await?;
        Ok(Deletion::Done)
    }
}

impl Checked for Categories {
    type Input = Category;

    async fn read(
        _page: &Page,
        db: &mut PgConnection,
        _key: Option<&str>,
        form: &mut FormReader<'_>,
    ) -> Result<Option<Category>, AppError> {
        let groups = budget::groups(db, None).await?;
        let name = form.required_text("name", 80);
        let group = form.choice("group", |typed| {
            groups.iter().find(|group| group.id.to_string() == typed)
        });
        let is_credit = form.choice("direction", |typed| {
            [true, false]
                .into_iter()
                .find(|is_credit| direction_code(*is_credit) == typed)
        });
        let kind = form.choice("kind", Kind::from_code);
        let is_fixed_cost = form.checkbox("is_fixed_cost");
        let is_off_account = form.checkbox("is_off_account");
        let order = form.whole_number("sort_order", 0, LAST_ORDER);
        let is_active = form.checkbox("is_active");
        let (true, Some(group), Some(is_credit), Some(kind), Some(sort_order)) =
            (form.state.is_valid(), group, is_credit, kind, order)
        else {
            return Ok(None);
        };
        Ok(Some(Category {
            id: 0,
            name,
            is_credit,
            kind,
            is_fixed_cost,
            is_off_account,
            group_id: group.id,
            group_name: String::new(),
            sort_order,
            is_active,
        }))
    }
}

/// A list where nothing is chosen at first.
pub fn with_blank(page: &Page, choices: impl IntoIterator<Item = Choice>) -> Vec<Choice> {
    let blank = Choice::new("", page.t("wealth.field.choose"));
    std::iter::once(blank).chain(choices).collect()
}

/// The members of the household, to choose from.
pub async fn member_choices(page: &Page, db: &mut PgConnection) -> Result<Vec<Choice>, AppError> {
    let members = members::all(&mut *db).await?.into_iter();
    let members = members.map(|member| Choice::new(member.id, page.member(&member.name)));
    Ok(with_blank(page, members))
}

pub struct RecurringEntries;

fn recurring_name(page: &Page, entry: &Recurring) -> String {
    format!(
        "{} \u{b7} {} \u{b7} {}",
        entry.category_name,
        page.money(entry.amount),
        frequency_name(page, entry.frequency).to_lowercase()
    )
}

impl Editor for RecurringEntries {
    const PATHS: Paths = paths!("/admin/recurring-entries");
    const SUBJECT: &'static str = "recurring_entries";
    const UNIQUE_FIELD: &'static str = "category";

    async fn list(
        context: &Context<'_>,
        db: &mut PgConnection,
        query: &Fields,
    ) -> Result<List, AppError> {
        let page = context.page;
        let members = members::all(&mut *db).await?;
        let members = members
            .into_iter()
            .map(|member| (member.id.to_string(), page.member(&member.name)));
        let frequencies = Frequency::ALL
            .into_iter()
            .map(|frequency| (frequency.code().to_owned(), frequency_name(page, frequency)));
        let filters = vec![
            Filter::search(query),
            Filter::select(page, query, "member", members),
            Filter::select(page, query, "frequency", frequencies),
        ];
        let rows = budget::recurring(db, None)
            .await?
            .into_iter()
            .filter(|entry| {
                is_found(query, &[&entry.category_name, &entry.note])
                    && is_kept(query, "member", &entry.member_id.to_string())
                    && is_kept(query, "frequency", entry.frequency.code())
            })
            .map(|entry| {
                let end = entry.end_month.map(|month| page.month_year(month));
                Row::linked(
                    Self::PATHS.object(entry.id),
                    vec![
                        Cell::Text(entry.category_name),
                        Cell::Number(page.money(entry.amount)),
                        Cell::Text(page.member(&entry.member_name)),
                        Cell::Text(frequency_name(page, entry.frequency)),
                        Cell::Text(page.month_year(entry.start_month)),
                        Cell::Text(end.unwrap_or_default()),
                        Cell::Text(entry.note),
                        Cell::Text(entry.subscription_name.unwrap_or_default()),
                        Cell::Flag(entry.is_active),
                    ],
                )
            });
        let columns = [
            "category",
            "amount",
            "member",
            "frequency",
            "start_month",
            "end_month",
            "note",
            "subscription",
            "is_active",
        ];
        Ok(List::new(Self::SUBJECT, &columns, rows.collect()).with_filters(filters))
    }

    async fn load(
        page: &Page,
        db: &mut PgConnection,
        key: &str,
    ) -> Result<Option<Object>, AppError> {
        let entry = budget::recurring(db, Some(read_id(key)?)).await?.pop();
        Ok(entry.map(|entry| Object {
            name: recurring_name(page, &entry),
            form: FormState::new([
                ("category", entry.category_id.to_string()),
                ("amount", page.typed_amount(entry.amount)),
                ("member", entry.member_id.to_string()),
                ("note", entry.note),
                ("frequency", entry.frequency.code().to_owned()),
                ("start_month", month_code(entry.start_month)),
                (
                    "end_month",
                    entry.end_month.map(month_code).unwrap_or_default(),
                ),
                ("is_active", checkbox_value(entry.is_active)),
            ]),
        }))
    }

    fn blank(page: &Page, _query: &Fields) -> FormState {
        FormState::new([
            ("frequency", Frequency::Monthly.code().to_owned()),
            ("start_month", month_code(page.now.date())),
            ("is_active", checkbox_value(true)),
        ])
    }

    async fn sections(
        page: &Page,
        db: &mut PgConnection,
        _key: Option<&str>,
    ) -> Result<Vec<Section>, AppError> {
        let categories = budget::categories(db, None).await?.into_iter();
        let categories = categories.map(|category| {
            let label = format!("{} \u{b7} {}", category.group_name, category.name);
            Choice::new(category.id, label)
        });
        let categories = with_blank(page, categories);
        let members = member_choices(page, db).await?;
        let frequencies = choices(&Frequency::ALL, Frequency::code, |frequency| {
            frequency_name(page, frequency)
        });
        Ok(vec![Section::new(vec![
            Input::new(page, "category", Control::Select(categories)),
            Input::new(page, "amount", Control::Decimal)
                .help(page.t("admin.help.recurring_amount")),
            Input::new(page, "member", Control::Select(members)),
            Input::new(page, "note", Control::Text { max: NOTE_CHARS }),
            Input::new(page, "frequency", Control::Select(frequencies)),
            Input::new(page, "start_month", Control::Month),
            Input::new(page, "end_month", Control::Month).help(page.t("admin.help.end_month")),
            Input::new(page, "is_active", Control::Checkbox)
                .help(page.t("admin.help.recurring_active")),
        ])])
    }

    async fn save(
        context: &Context<'_>,
        db: &mut PgConnection,
        key: Option<&str>,
        form: &mut FormReader<'_>,
        _file: Option<Vec<u8>>,
    ) -> Result<Option<Saved>, AppError> {
        let Some(entry) = Self::read(context.page, db, key, form).await? else {
            return Ok(None);
        };
        let id = key.map(read_id).transpose()?;
        let id = budget::save_recurring(db, id, &entry).await?;
        // The expected entries of the month follow at once, as after a change of subscription.
        sync_month(db, context.state.today().first_of_month()).await?;
        Ok(Some(Saved::new(id)))
    }

    async fn delete(
        _context: &Context<'_>,
        db: &mut PgConnection,
        key: &str,
    ) -> Result<Deletion, AppError> {
        budget::delete_recurring(db, read_id(key)?).await?;
        Ok(Deletion::Done)
    }
}

impl Checked for RecurringEntries {
    type Input = Recurring;

    async fn read(
        page: &Page,
        db: &mut PgConnection,
        _key: Option<&str>,
        form: &mut FormReader<'_>,
    ) -> Result<Option<Recurring>, AppError> {
        let categories = budget::categories(db, None).await?;
        let category = form.choice("category", |typed| {
            categories
                .iter()
                .find(|known| known.id.to_string() == typed)
        });
        let amount = form.amount("amount");
        if amount.is_some_and(|amount| amount.is_zero()) {
            form.refuse("amount", page.t("form.amount_is_zero"));
        }
        let members = members::all(&mut *db).await?;
        let member = form.choice("member", |typed| {
            members.iter().find(|known| known.id.to_string() == typed)
        });
        let note = form.text("note", NOTE_CHARS);
        let frequency = form.choice("frequency", Frequency::from_code);
        let start = form.month("start_month");
        let end_month = form.optional_month("end_month");
        if let (Some(start), Some(end)) = (start, end_month)
            && end < start
        {
            form.refuse("end_month", page.t("admin.problem.end_before_start"));
        }
        let is_active = form.checkbox("is_active");
        let (true, Some(category), Some(amount), Some(member), Some(frequency), Some(start)) = (
            form.state.is_valid(),
            category,
            amount,
            member,
            frequency,
            start,
        ) else {
            return Ok(None);
        };
        Ok(Some(Recurring {
            id: 0,
            category_id: category.id,
            category_name: String::new(),
            amount,
            member_id: member.id,
            member_name: None,
            note,
            frequency,
            start_month: start,
            end_month,
            is_active,
            subscription_name: None,
        }))
    }
}
