//! Budget entries and subscriptions.

use sqlx::PgConnection;

use super::{Effect, Outcome, Proposable, Verdict};
use crate::{
    db::{
        agent::Values,
        budget::{
            categories::{self, CategoryChoice},
            entries::{self, BudgetEntry, EntryRef},
            subscriptions::{self, Answer, Saved, Subscription},
        },
        members::{self, Member},
    },
    domain::subscriptions::Frequency,
    web::{
        admin::{
            budget::frequency_name,
            editor::{Choice, Context, Control, Input, choices},
        },
        budget::{
            entries::{NOTE_LENGTH, locked_month, read_form, values},
            subscriptions::{self as page_form, NAME_LENGTH, Question, REMINDER_DAYS},
        },
        error::AppError,
        form::{Fields, FormState},
        page::{Page, month_code, read_id},
    },
};

pub(super) struct Entry;

fn input(page: &Page, name: &'static str, label: &str, control: Control) -> Input {
    Input::labelled(name, page.t(label), control)
}

fn category_input(page: &Page, label: &str, categories: Vec<CategoryChoice>) -> Input {
    let categories = categories.into_iter().map(|category| {
        let name = format!("{} \u{b7} {}", category.group_name, category.name);
        Choice::new(category.id, name)
    });
    input(
        page,
        "category",
        label,
        Control::Select(categories.collect()),
    )
}

fn member_input(page: &Page, members: &[Member]) -> Input {
    let members = members.iter();
    let members = members.map(|member| Choice::new(member.id, page.member(&member.name)));
    input(
        page,
        "member",
        "budget.field.member",
        Control::Select(members.collect()),
    )
}

fn read_ref(key: &str) -> Result<EntryRef, AppError> {
    key.parse().map_err(|_| AppError::NotFound)
}

async fn find_entry(
    page: &Page,
    db: &mut PgConnection,
    key: Option<&str>,
) -> Result<Option<BudgetEntry>, AppError> {
    match key {
        Some(key) => Ok(entries::find(db, read_ref(key)?, page.now.date()).await?),
        None => Ok(None),
    }
}

impl Proposable for Entry {
    const TITLE: &'static [&'static str] = &["category", "amount", "month", "member"];

    async fn inputs(
        page: &Page,
        db: &mut PgConnection,
        key: Option<&str>,
    ) -> Result<Vec<Input>, AppError> {
        let known = find_entry(page, db, key).await?;
        let keep = known.as_ref().map(|known| known.category_id);
        let categories = categories::choices(&mut *db, keep, false).await?;
        let members = members::all(db).await?;
        let locked = known.as_ref().and_then(locked_month);
        let month = match locked {
            Some(month) => Control::Fixed(page.month_year(month)),
            None => Control::Month,
        };
        Ok(vec![
            input(page, "amount", "budget.field.amount_euro", Control::Decimal)
                .help(page.t("budget.field.amount_help")),
            category_input(page, "budget.field.category", categories),
            member_input(page, &members),
            input(page, "month", "budget.field.month", month),
            input(
                page,
                "note",
                "budget.field.note",
                Control::Text { max: NOTE_LENGTH },
            ),
        ])
    }

    async fn find(
        page: &Page,
        db: &mut PgConnection,
        key: &str,
    ) -> Result<Option<FormState>, AppError> {
        let entry = find_entry(page, db, Some(key)).await?;
        Ok(entry.map(|entry| values(page.lang, &entry)))
    }

    fn blank(page: &Page, _proposed: &Values) -> FormState {
        FormState::new([("month", month_code(page.now.date()))])
    }

    async fn check(
        page: &Page,
        db: &mut PgConnection,
        key: Option<&str>,
        fields: &Fields,
    ) -> Result<Verdict, AppError> {
        let known = find_entry(page, db, key).await?;
        let keep = known.as_ref().map(|known| known.category_id);
        let categories = categories::choices(&mut *db, keep, false).await?;
        let members = members::all(db).await?;
        let locked = known.as_ref().and_then(locked_month);
        let (state, _) = read_form(page.lang, fields, &categories, &members, locked);
        Ok(Verdict {
            state,
            ..Verdict::default()
        })
    }

    async fn effect(
        page: &Page,
        db: &mut PgConnection,
        key: Option<&str>,
        _fields: &Fields,
    ) -> Result<Effect, AppError> {
        let known = find_entry(page, db, key).await?;
        let is_expected = known.is_some_and(|known| known.is_expected());
        Ok(Effect {
            remark: is_expected.then(|| page.t("agent.remark.becomes_actual")),
            acts_unchanged: is_expected,
            replaced: None,
        })
    }

    async fn save(
        context: &Context<'_>,
        db: &mut PgConnection,
        key: Option<&str>,
        fields: &Fields,
        _answer: &Answer,
    ) -> Result<Outcome, AppError> {
        let (page, user_id) = (context.page, context.user_id()?);
        let known = match key {
            None => None,
            Some(key) => match entries::lock(db, read_ref(key)?, page.now.date()).await? {
                None => return Ok(Outcome::Gone),
                known => known,
            },
        };
        let entry = known.as_ref().map(|(_, entry)| entry);
        let keep = entry.map(|entry| entry.category_id);
        let categories = categories::choices(&mut *db, keep, false).await?;
        let members = members::all(&mut *db).await?;
        let locked = entry.and_then(locked_month);
        let (_, input) = read_form(page.lang, fields, &categories, &members, locked);
        // It was right a moment ago: what it names was just deleted.
        let Some(input) = input else {
            return Ok(Outcome::Gone);
        };
        let id = match known {
            Some((id, _)) => {
                entries::update(db, id, &input, user_id).await?;
                id
            }
            None => entries::add(db, &input, user_id).await?,
        };
        Ok(Outcome::Done(id.to_string()))
    }
}

/// Entries of the same month, category and member: the same payment, perhaps.
pub async fn similar_entries(
    page: &Page,
    db: &mut PgConnection,
    fields: &Fields,
) -> Result<Vec<BudgetEntry>, AppError> {
    let ids = (fields.number("category"), fields.number("member"));
    let (Some(month), (Some(category), Some(member))) = (fields.month("month"), ids) else {
        return Ok(Vec::new());
    };
    let mut found = entries::of_month(db, month, page.now.date()).await?;
    found.retain(|entry| entry.category_id == category && entry.member_id == member);
    Ok(found)
}

pub(super) struct SubscriptionForm;

async fn find_subscription(
    db: &mut PgConnection,
    key: Option<&str>,
) -> Result<Option<Subscription>, AppError> {
    match key {
        Some(key) => Ok(subscriptions::find(db, read_id(key)?).await?),
        None => Ok(None),
    }
}

impl Proposable for SubscriptionForm {
    const TITLE: &'static [&'static str] = &["name", "amount", "frequency", "member"];

    async fn inputs(
        page: &Page,
        db: &mut PgConnection,
        key: Option<&str>,
    ) -> Result<Vec<Input>, AppError> {
        let known = find_subscription(db, key).await?;
        let keep = known.map(|known| known.recurring.category_id);
        let categories = categories::choices(&mut *db, keep, true).await?;
        let members = members::all(db).await?;
        let frequencies = choices(&Frequency::ALL, Frequency::code, |frequency| {
            frequency_name(page, frequency)
        });
        let reminders = REMINDER_DAYS.map(|days| Choice::new(days, page.reminder(&days)));
        let field = |name, label: &str, control| {
            input(page, name, &format!("budget.field.{label}"), control)
        };
        Ok(vec![
            field("name", "name", Control::Text { max: NAME_LENGTH }),
            field("amount", "amount_euro", Control::Decimal),
            field("frequency", "frequency", Control::Select(frequencies)),
            category_input(page, "budget.field.budget_category", categories),
            member_input(page, &members),
            field("first_payment_on", "first_payment", Control::Date),
            field("decision_deadline", "deadline", Control::Date)
                .help(page.t("budget.field.deadline_help")),
            field(
                "reminder_days",
                "reminder",
                Control::Select(reminders.into()),
            )
            .help(page.t("budget.field.reminder_help")),
            field("note", "note", Control::Text { max: NOTE_LENGTH }),
        ])
    }

    async fn find(
        page: &Page,
        db: &mut PgConnection,
        key: &str,
    ) -> Result<Option<FormState>, AppError> {
        let known = find_subscription(db, Some(key)).await?;
        Ok(known.map(|known| page_form::values(page.lang, &known)))
    }

    fn blank(_page: &Page, proposed: &Values) -> FormState {
        let frequency = proposed.get("frequency");
        let frequency = frequency.and_then(|code| Frequency::from_code(code));
        let frequency = frequency.unwrap_or(Frequency::Monthly);
        FormState::new([
            ("frequency", frequency.code().to_owned()),
            (
                "reminder_days",
                frequency.suggested_reminder_days().to_string(),
            ),
        ])
    }

    async fn check(
        page: &Page,
        db: &mut PgConnection,
        key: Option<&str>,
        fields: &Fields,
    ) -> Result<Verdict, AppError> {
        let known = find_subscription(db, key).await?;
        let (state, _) = page_form::read_form(db, page, fields, known.as_ref()).await?;
        Ok(Verdict {
            state,
            ..Verdict::default()
        })
    }

    async fn save(
        context: &Context<'_>,
        db: &mut PgConnection,
        key: Option<&str>,
        fields: &Fields,
        answer: &Answer,
    ) -> Result<Outcome, AppError> {
        let page = context.page;
        let known = find_subscription(db, key).await?;
        if key.is_some() && known.is_none() {
            return Ok(Outcome::Gone);
        }
        let (_, input) = page_form::read_form(db, page, fields, known.as_ref()).await?;
        let Some(input) = input else {
            return Ok(Outcome::Gone);
        };
        let id = known.map(|known| known.id);
        let saved = subscriptions::save(db, id, &input, answer, page.now.date()).await?;
        Ok(match saved {
            Saved::Done(saved) => Outcome::Done(saved.id.to_string()),
            Saved::Question(entries) => {
                Outcome::Question(Question::new(entries, input.amount, answer))
            }
            Saved::Gone => Outcome::Gone,
        })
    }
}
