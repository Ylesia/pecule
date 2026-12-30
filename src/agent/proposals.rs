//! Life of a proposal: it is described in words, checked again, changed, then approved. What is
//! stored was written by an agent: it is never trusted.

use sha2::{Digest, Sha256};
use sqlx::PgConnection;

use super::forms::{self, FormKind, Outcome, Refusal, Review, readable, similar_entries};
use crate::{
    config::hex,
    db::{
        admin::changes::{self, Action, NewChange},
        agent::{self, Proposal, SUMMARY_CHARS, Values},
        budget::{entries::BudgetEntry, subscriptions::Answer},
    },
    web::{
        admin::editor::{Context, is_violation},
        budget::subscriptions::Question,
        error::AppError,
        form::Fields,
        page::Page,
    },
};

/// Page of the administration, for the log of the changes.
pub const SUBJECT: &str = "agent_proposals";

/// The values stored with a proposal. None when they are damaged.
pub fn stored(values: &serde_json::Value) -> Option<Values> {
    let values = values.as_object()?.iter();
    values
        .map(|(name, value)| Some((name.clone(), value.as_str()?.to_owned())))
        .collect()
}

/// The action in words: "Change the budget entry no. 12 (Groceries, 45, December 2026): Amount:
/// 45 → 50".
pub fn summary(page: &Page, kind: FormKind, key: Option<&str>, review: &Review) -> String {
    let text = |part: &str| page.t(&format!("agent.form.{}.{part}", kind.code()));
    let mut summary = if let Some(key) = key {
        let values = [
            ("form", text("the")),
            ("key", key.to_owned()),
            ("title", review.title.clone()),
        ];
        let values = values
            .each_ref()
            .map(|(name, value)| (*name, value.as_str()));
        page.lang.text_with("agent.summary.change", &values)
    } else {
        let values = [("form", text("one")), ("title", review.title.clone())];
        let values = values
            .each_ref()
            .map(|(name, value)| (*name, value.as_str()));
        page.lang.text_with("agent.summary.add", &values)
    };
    if key.is_some() {
        let changes = review.inputs.iter().filter_map(|input| {
            let (new, old) = (
                review.proposed.get(input.name)?,
                review.before.get(input.name)?,
            );
            let [old, new] = [old, new].map(|value| readable(page, input, value));
            Some(format!("{}: {old} \u{2192} {new}", input.label))
        });
        let changes: Vec<_> = changes.collect();
        if !changes.is_empty() {
            summary.push_str(&format!(" ({})", changes.join("; ")));
        }
    }
    if let Some(remark) = &review.remark {
        summary.push_str(&format!("; {remark}"));
    }
    shorten(&summary, SUMMARY_CHARS)
}

/// On one line, with at most `max` characters.
pub fn shorten(text: &str, max: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= max {
        return text;
    }
    let kept: String = text.chars().take(max - 1).collect();
    kept + "\u{2026}"
}

/// What the administrator must have seen before approving.
#[derive(Default)]
pub struct Warnings {
    /// Values that are not any more those that the agent saw.
    pub changes: Vec<String>,
    /// Budget entries that are perhaps the same payment.
    pub similar: Vec<BudgetEntry>,
}

impl Warnings {
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty() && self.similar.is_empty()
    }

    pub fn texts(&self, page: &Page) -> Vec<String> {
        let mut texts = self.changes.clone();
        if !self.similar.is_empty() {
            texts.push(page.t("agent.warning.similar"));
        }
        texts
    }

    /// Sent back by the page: only what was seen can be confirmed.
    pub fn fingerprint(&self) -> String {
        let mut hash = Sha256::new();
        let similar = self.similar.iter().map(|entry| {
            let (key, status) = (entry.reference(), entry.status.code());
            format!("{key} {} {status}", entry.amount)
        });
        for text in self.changes.iter().cloned().chain(similar) {
            hash.update(text);
            hash.update([0]);
        }
        hex(&hash.finalize())
    }
}

/// A proposal that can be approved.
pub struct Checked {
    pub kind: FormKind,
    pub review: Review,
    pub warnings: Warnings,
}

/// Every check, with the data of the moment. The refusal is one sentence per problem.
pub async fn check(
    page: &Page,
    db: &mut PgConnection,
    proposal: &Proposal,
) -> Result<Result<Checked, Vec<String>>, AppError> {
    let Some(kind) = FormKind::from_code(&proposal.form) else {
        return Ok(Err(vec![page.t("agent.refusal.unknown_form")]));
    };
    let Some(proposed) = stored(&proposal.proposed) else {
        return Ok(Err(vec![page.t("agent.refusal.damaged")]));
    };
    let key = proposal.object_key.as_deref();
    let review = match forms::review(kind, page, db, key, &proposed, true).await? {
        Ok(review) => review,
        Err(refusal) => return Ok(Err(refused(page, db, kind, key, refusal).await?)),
    };
    let seen = stored(&proposal.before).unwrap_or_default();
    let changes = review.inputs.iter().filter_map(|input| {
        let (seen, now) = (seen.get(input.name), review.now.get(input.name));
        if seen == now {
            return None;
        }
        let [seen, now] =
            [seen, now].map(|value| readable(page, input, value.map_or("", String::as_str)));
        let values = [("field", &input.label), ("before", &seen), ("now", &now)];
        let values = values.map(|(name, value)| (name, value.as_str()));
        Some(page.lang.text_with("agent.warning.changed", &values))
    });
    let warnings = Warnings {
        changes: changes.collect(),
        similar: if kind == FormKind::Entry && key.is_none() {
            similar_entries(page, db, &review.fields).await?
        } else {
            Vec::new()
        },
    };
    Ok(Ok(Checked {
        kind,
        review,
        warnings,
    }))
}

async fn refused(
    page: &Page,
    db: &mut PgConnection,
    kind: FormKind,
    key: Option<&str>,
    refusal: Refusal,
) -> Result<Vec<String>, AppError> {
    let mistakes = match refusal {
        Refusal::Gone if !kind.is_available(page) => {
            return Ok(vec![page.t("agent.refusal.module_off")]);
        }
        Refusal::Gone => return Ok(vec![page.t("agent.refusal.object_gone")]),
        Refusal::Nothing => return Ok(vec![page.t("agent.refusal.nothing")]),
        Refusal::Mistakes(mistakes) => mistakes,
    };
    let inputs = forms::describe(kind, page, db, key).await?;
    let inputs = inputs.map(|form| form.inputs).unwrap_or_default();
    let sentence = |(name, message): (String, String)| {
        let label = inputs.iter().find(|input| input.name == name);
        match label.map_or(name.as_str(), |input| input.label.as_str()) {
            "" => message,
            label => format!("{}: {message}", shorten(label, 100)),
        }
    };
    Ok(mistakes.into_iter().map(sentence).collect())
}

pub enum Approval {
    Done(Proposal),
    /// The proposal is not there any more.
    Gone,
    /// Nothing changed, for these reasons.
    Refused(Vec<String>),
    /// These warnings were not confirmed.
    ToConfirm(Warnings),
    Question(Question),
}

/// Waits for its turn, then reads the proposal. The transaction sees the database as it is now
/// until its end: a change made elsewhere meanwhile makes it fail instead of being lost.
async fn lock_waiting(
    page: &Page,
    db: &mut PgConnection,
    id: i64,
) -> Result<Result<Proposal, Approval>, AppError> {
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *db)
        .await?;
    Ok(match agent::lock_proposal(db, id).await? {
        None => Err(Approval::Gone),
        Some(proposal) if proposal.is_waiting() => Ok(proposal),
        Some(_) => Err(Approval::Refused(vec![
            page.t("agent.refusal.already_approved"),
        ])),
    })
}

/// Someone else changed the same thing at the same moment.
fn is_simultaneous(error: &AppError) -> bool {
    const SERIALIZATION_FAILURE: &str = "40001";
    let AppError::Internal(error) = error else {
        return false;
    };
    let error = error.downcast_ref::<sqlx::Error>();
    let code = error
        .and_then(sqlx::Error::as_database_error)
        .and_then(sqlx::error::DatabaseError::code);
    code.is_some_and(|code| code == SERIALIZATION_FAILURE)
}

/// Applies a proposal, once, or changes nothing at all. `confirmed` is the fingerprint of the
/// warnings that were accepted.
pub async fn approve(
    context: &Context<'_>,
    id: i64,
    confirmed: &str,
    answer: &Answer,
) -> Result<Approval, AppError> {
    let page = context.page;
    let refused = |key: &str| Ok(Approval::Refused(vec![page.t(key)]));
    let mut tx = context.state.db.begin().await?;
    match apply(context, &mut tx, id, confirmed, answer).await {
        Ok(Approval::Done(proposal)) => match tx.commit().await.map_err(AppError::from) {
            Ok(()) => Ok(Approval::Done(proposal)),
            Err(error) if is_simultaneous(&error) => refused("agent.refusal.simultaneous"),
            Err(error) => Err(error),
        },
        // The transaction is dropped: whatever was written is undone.
        Ok(other) => Ok(other),
        Err(error) if is_simultaneous(&error) => refused("agent.refusal.simultaneous"),
        Err(error) if is_violation(&error, sqlx::error::ErrorKind::UniqueViolation) => {
            refused("agent.refusal.duplicate")
        }
        Err(error) if is_violation(&error, sqlx::error::ErrorKind::ForeignKeyViolation) => {
            refused("agent.refusal.simultaneous")
        }
        Err(error) => Err(error),
    }
}

async fn apply(
    context: &Context<'_>,
    db: &mut PgConnection,
    id: i64,
    confirmed: &str,
    answer: &Answer,
) -> Result<Approval, AppError> {
    let (page, user_id) = (context.page, context.user_id()?);
    let proposal = match lock_waiting(page, db, id).await? {
        Ok(proposal) => proposal,
        Err(refusal) => return Ok(refusal),
    };
    let checked = match check(page, db, &proposal).await? {
        Ok(checked) => checked,
        Err(problems) => return Ok(Approval::Refused(problems)),
    };
    let (kind, review, warnings) = (checked.kind, checked.review, checked.warnings);
    if !warnings.is_empty() && confirmed != warnings.fingerprint() {
        return Ok(Approval::ToConfirm(warnings));
    }
    let key = proposal.object_key.as_deref();
    let refused = |key: &str| Ok(Approval::Refused(vec![page.t(key)]));
    let result = match forms::save(kind, context, db, key, &review.fields, answer).await? {
        Outcome::Done(key) => key,
        Outcome::Question(question) => return Ok(Approval::Question(question)),
        Outcome::Duplicate => return refused("agent.refusal.duplicate"),
        Outcome::Gone => return refused("agent.refusal.object_gone"),
    };
    agent::mark_approved(db, id, user_id, &result).await?;
    let object_name = forms::log_name(kind, page, db, &result).await?;
    if let Some((subject, object_name)) = kind.subject().zip(object_name) {
        let action = if key.is_some() {
            Action::Changed
        } else {
            Action::Created
        };
        let change = NewChange {
            fields: review.proposed.keys().cloned().collect(),
            ..NewChange::new(action, subject, &object_name)
        };
        changes::record(db, user_id, &change).await?;
    }
    let name = name(page, &proposal);
    let change = NewChange::new(Action::Approved, SUBJECT, &name);
    changes::record(db, user_id, &change).await?;
    Ok(Approval::Done(proposal))
}

/// "No. 12 · agent".
pub fn name(page: &Page, proposal: &Proposal) -> String {
    let number = page.with("agent.number", "number", proposal.id.to_string());
    format!("{number} \u{b7} {}", proposal.agent_name)
}

/// Replaces the proposed values. The proposal still waits. Returns what prevents it.
pub async fn change(
    context: &Context<'_>,
    id: i64,
    values: &Values,
) -> Result<Result<(), Vec<String>>, AppError> {
    let page = context.page;
    let mut tx = context.state.db.begin().await?;
    match change_in(context, &mut tx, id, values).await {
        Ok(Ok(())) => {
            tx.commit().await?;
            Ok(Ok(()))
        }
        Err(error) if is_simultaneous(&error) => {
            Ok(Err(vec![page.t("agent.refusal.simultaneous")]))
        }
        other => other,
    }
}

async fn change_in(
    context: &Context<'_>,
    db: &mut PgConnection,
    id: i64,
    values: &Values,
) -> Result<Result<(), Vec<String>>, AppError> {
    let page = context.page;
    let proposal = match lock_waiting(page, db, id).await? {
        Ok(proposal) => proposal,
        Err(Approval::Refused(problems)) => return Ok(Err(problems)),
        Err(_) => return Err(AppError::NotFound),
    };
    let Some(kind) = FormKind::from_code(&proposal.form) else {
        return Ok(Err(vec![page.t("agent.refusal.unknown_form")]));
    };
    let key = proposal.object_key.as_deref();
    // A field without effect is left out, as on its page.
    let review = match forms::review(kind, page, db, key, values, false).await? {
        Ok(review) => review,
        Err(refusal) => return Ok(Err(refused(page, db, kind, key, refusal).await?)),
    };
    // What the agent saw is kept: a change made meanwhile must still be told.
    let seen = stored(&proposal.before).unwrap_or_default();
    let old = stored(&proposal.proposed).unwrap_or_default();
    let is_moved = |name: &str| old.get(name) != review.proposed.get(name);
    let before = if key.is_some() {
        let kept = review.before.iter();
        kept.map(|(name, now)| (name.clone(), seen.get(name).unwrap_or(now).clone()))
            .collect()
    } else if is_moved("account") || is_moved("date") {
        Values::new()
    } else {
        seen
    };
    let summary = summary(page, kind, key, &review);
    agent::change_proposal(db, id, &review.proposed, &before, &summary).await?;
    let name = name(page, &proposal);
    let change = NewChange::new(Action::Changed, SUBJECT, &name);
    changes::record(db, context.user_id()?, &change).await?;
    Ok(Ok(()))
}

/// Proposed values of a form sent back by its page. A field that the agent did not propose is
/// taken only when the administrator changed it: otherwise a correction made elsewhere in the
/// meantime would be undone without a word.
pub fn read_edited(
    page: &Page,
    inputs: &[crate::web::admin::editor::Input],
    fields: &Fields,
    shown: &Values,
    proposed: &Values,
) -> Values {
    let mut values = Values::new();
    for input in inputs {
        if forms::is_fixed(input) {
            continue;
        }
        let typed = fields.get(input.name);
        // The complete check tells what is wrong with it.
        let value = forms::read_typed(input, typed, page.lang).unwrap_or_else(|_| typed.to_owned());
        if proposed.contains_key(input.name) || shown.get(input.name) != Some(&value) {
            values.insert(input.name.to_owned(), value);
        }
    }
    values
}
