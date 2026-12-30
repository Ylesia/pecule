use std::collections::HashMap;

use sqlx::{PgConnection, PgPool};

use crate::{
    domain::budget::{GridCategory, GridGroup, Kind, Section, group_color},
    i18n::Lang,
};

/// A category that a form proposes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CategoryChoice {
    pub id: i64,
    pub name: String,
    pub group_name: String,
    pub is_active: bool,
}

/// Active categories, in display order. `keep` is the one of the item being edited: it stays
/// proposed even when it was archived since.
pub async fn choices(
    db: impl sqlx::PgExecutor<'_>,
    keep: Option<i64>,
    only_debits: bool,
) -> sqlx::Result<Vec<CategoryChoice>> {
    sqlx::query_as!(
        CategoryChoice,
        "SELECT c.id, c.name, g.name AS group_name, c.is_active \
         FROM categories c JOIN category_groups g ON g.id = c.group_id \
         WHERE (c.is_active OR c.id = $1) AND (NOT $2 OR c.direction = 'debit') \
         ORDER BY g.sort_order, g.name, c.sort_order, c.name",
        keep,
        only_debits,
    )
    .fetch_all(db)
    .await
}

/// Colour number of each group, 1 to 5.
#[derive(Debug, Default)]
pub struct GroupColors(HashMap<i64, u8>);

impl GroupColors {
    pub fn of(&self, group_id: &i64) -> u8 {
        self.0.get(group_id).copied().unwrap_or(1)
    }
}

pub async fn group_colors(db: &PgPool) -> sqlx::Result<GroupColors> {
    // Without any category, a group is not "entirely off account".
    let groups = sqlx::query!(
        r#"SELECT g.id, g.section AS "section: Section",
                  COALESCE(bool_and(c.is_off_account), FALSE) AS "is_off_account!"
           FROM category_groups g LEFT JOIN categories c ON c.group_id = g.id
           GROUP BY g.id"#
    )
    .fetch_all(db)
    .await?;
    Ok(GroupColors(
        groups
            .into_iter()
            .map(|group| (group.id, group_color(group.section, group.is_off_account)))
            .collect(),
    ))
}

/// Rows of the year page, in display order.
pub async fn grid(db: &PgPool) -> sqlx::Result<(Vec<GridGroup>, Vec<GridCategory>)> {
    let groups = sqlx::query_as!(
        GridGroup,
        r#"SELECT id, name, color, section AS "section: Section"
           FROM category_groups ORDER BY sort_order, name"#
    )
    .fetch_all(db)
    .await?;
    let categories = sqlx::query_as!(
        GridCategory,
        r#"SELECT id, name, direction = 'credit' AS "is_credit!", group_id, is_active
           FROM categories ORDER BY sort_order, name"#
    )
    .fetch_all(db)
    .await?;
    Ok((groups, categories))
}

struct StarterGroup {
    name_key: &'static str,
    color: &'static str,
    section: Section,
    categories: &'static [StarterCategory],
}

struct StarterCategory {
    name_key: &'static str,
    is_credit: bool,
    kind: Kind,
    is_fixed_cost: bool,
    is_off_account: bool,
}

const fn starter(name_key: &'static str, is_credit: bool, kind: Kind) -> StarterCategory {
    StarterCategory {
        name_key,
        is_credit,
        kind,
        is_fixed_cost: false,
        is_off_account: false,
    }
}

const fn income(name_key: &'static str) -> StarterCategory {
    starter(name_key, true, Kind::Income)
}

const fn expense(name_key: &'static str) -> StarterCategory {
    starter(name_key, false, Kind::Expense)
}

const fn fixed_cost(name_key: &'static str) -> StarterCategory {
    StarterCategory {
        is_fixed_cost: true,
        ..expense(name_key)
    }
}

const fn tax(name_key: &'static str) -> StarterCategory {
    starter(name_key, false, Kind::Tax)
}

const fn savings(name_key: &'static str) -> StarterCategory {
    starter(name_key, false, Kind::Savings)
}

/// General categories to start with. Everything can be changed in the admin.
const STARTER_GROUPS: &[StarterGroup] = &[
    StarterGroup {
        name_key: "starter.group.work",
        color: "#3d7cc9",
        section: Section::Income,
        categories: &[
            income("starter.category.salary"),
            income("starter.category.bonus"),
            income("starter.category.other_income"),
        ],
    },
    StarterGroup {
        name_key: "starter.group.employer",
        color: "#e0b020",
        section: Section::Income,
        categories: &[StarterCategory {
            is_off_account: true,
            ..income("starter.category.top_up")
        }],
    },
    StarterGroup {
        name_key: "starter.group.home",
        color: "#e8833a",
        section: Section::RealEstate,
        categories: &[
            fixed_cost("starter.category.rent"),
            fixed_cost("starter.category.home_insurance"),
            expense("starter.category.home_repairs"),
        ],
    },
    StarterGroup {
        name_key: "starter.group.loans",
        color: "#3a9b5c",
        section: Section::RealEstate,
        categories: &[
            starter("starter.category.loan_received", true, Kind::Financing),
            fixed_cost("starter.category.loan_payment"),
        ],
    },
    StarterGroup {
        name_key: "starter.group.everyday",
        color: "#7cb342",
        section: Section::Everyday,
        categories: &[
            expense("starter.category.groceries"),
            expense("starter.category.restaurants"),
            expense("starter.category.clothes"),
            expense("starter.category.other"),
        ],
    },
    StarterGroup {
        name_key: "starter.group.bills",
        color: "#6f42c1",
        section: Section::Everyday,
        categories: &[
            expense("starter.category.energy"),
            expense("starter.category.phone"),
            expense("starter.category.subscriptions"),
        ],
    },
    StarterGroup {
        name_key: "starter.group.transport",
        color: "#17a2b8",
        section: Section::Everyday,
        categories: &[
            expense("starter.category.fuel"),
            expense("starter.category.public_transport"),
            expense("starter.category.car"),
        ],
    },
    StarterGroup {
        name_key: "starter.group.health_leisure",
        color: "#e83e8c",
        section: Section::Everyday,
        categories: &[
            expense("starter.category.health"),
            expense("starter.category.leisure"),
            expense("starter.category.holidays"),
            expense("starter.category.gifts"),
        ],
    },
    StarterGroup {
        name_key: "starter.group.taxes",
        color: "#d9534f",
        section: Section::Taxes,
        categories: &[
            tax("starter.category.income_tax"),
            tax("starter.category.other_taxes"),
        ],
    },
    StarterGroup {
        name_key: "starter.group.savings",
        color: "#c9a227",
        section: Section::Savings,
        categories: &[
            savings("starter.category.savings_book"),
            savings("starter.category.investments"),
            savings("starter.category.retirement"),
        ],
    },
];

/// Creates the starting categories, named in `lang`. Does nothing when a category exists.
pub async fn add_starters(db: &mut PgConnection, lang: Lang) -> sqlx::Result<()> {
    let exists =
        sqlx::query_scalar!(r#"SELECT EXISTS (SELECT 1 FROM category_groups) AS "exists!""#)
            .fetch_one(&mut *db)
            .await?;
    if exists {
        return Ok(());
    }
    let mut category_order = 0;
    for (group_order, group) in (1_i32..).zip(STARTER_GROUPS) {
        let group_id = sqlx::query_scalar!(
            "INSERT INTO category_groups (name, color, section, sort_order) \
             VALUES ($1, $2, $3, $4) RETURNING id",
            lang.text(group.name_key),
            group.color,
            group.section as Section,
            group_order,
        )
        .fetch_one(&mut *db)
        .await?;
        for category in group.categories {
            category_order += 1;
            sqlx::query!(
                "INSERT INTO categories (name, direction, kind, is_fixed_cost, is_off_account, \
                 group_id, sort_order) VALUES ($1, $2, $3, $4, $5, $6, $7)",
                lang.text(category.name_key),
                if category.is_credit {
                    "credit"
                } else {
                    "debit"
                },
                category.kind as Kind,
                category.is_fixed_cost,
                category.is_off_account,
                group_id,
                category_order,
            )
            .execute(&mut *db)
            .await?;
        }
    }
    Ok(())
}
