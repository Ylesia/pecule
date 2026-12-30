//! Forms, proposals, and what became of them. `propose` adds a proposal and nothing else: the
//! database role of the agents cannot write in the data of the household.

use std::fmt::Write;

use serde_json::{Map, Value, json};
use sqlx::PgConnection;

use super::{
    Call, ToolError,
    json::{exact, filled, sentence},
    params::one_of,
    refuse,
};
use crate::{
    agent::{
        forms::{
            self, Description, FormKind, Refusal, Review, is_fixed, normalise, options, readable,
            similar_entries,
        },
        proposals::summary,
    },
    db::{
        admin::Part,
        agent::{self, NewProposal, Proposal, REASON_CHARS, Status, Values, Wanted},
        budget::entries::BudgetEntry,
    },
    web::{
        admin::editor::{Control, Input},
        page::Page,
    },
};

/// Waiting proposals of a token.
const MAX_WAITING: i64 = 100;
const SHOWN_PROPOSALS: i64 = 50;
const VALUES_CHARS: usize = 15_000;
const KEY_CHARS: usize = 100;

fn check_right(call: &Call<'_>) -> Result<(), ToolError> {
    if call.caller.can_propose {
        return Ok(());
    }
    refuse(
        "This token may not propose changes. An administrator gives this right in P\u{e9}cule, on \
         the page of the token.",
    )
}

/// Forms of the modules in use that this token can fill.
fn allowed(call: &Call<'_>) -> Vec<FormKind> {
    let forms = FormKind::ALL.iter().copied();
    forms
        .filter(|form| form.is_available(call.page))
        .filter(|form| call.caller.can_read_admin || !form.is_admin())
        .collect()
}

fn read_form(call: &Call<'_>) -> Result<Option<FormKind>, ToolError> {
    let asked = call.arguments.search("form")?.to_lowercase();
    let is_kept = FormKind::from_code(&asked)
        .is_some_and(|form| form.is_admin() && !call.caller.can_read_admin);
    if is_kept {
        return refuse(format!(
            "The form {asked} also needs the right to read the administration, which this token \
             does not have."
        ));
    }
    call.arguments.code("form", &allowed(call), FormKind::code)
}

fn read_key(call: &Call<'_>) -> Result<Option<String>, ToolError> {
    let key = call.arguments.search("object_id")?;
    if key.chars().count() > KEY_CHARS {
        return refuse("object_id is too long.");
    }
    Ok(filled(&key).map(ToOwned::to_owned))
}

fn unknown_object<T>(kind: FormKind, key: Option<&str>) -> Result<T, ToolError> {
    let key = key.unwrap_or_default();
    refuse(format!(
        "There is no object no. {key} for the form {}.",
        kind.code()
    ))
}

const fn type_name(input: &Input) -> &'static str {
    match input.control {
        Control::Checkbox => "true or false",
        Control::Select(_) | Control::Radio(_) => "choice (value, or exact name)",
        Control::Decimal => "number",
        Control::Whole => "whole number",
        Control::Date => "date YYYY-MM-DD",
        Control::Month => "month YYYY-MM",
        _ => "text",
    }
}

fn describe(input: &Input, form: &Description, is_change: bool) -> Value {
    let mut field = Map::new();
    let mut add = |name: &str, value: Value| field.insert(name.to_owned(), value);
    add("field", input.name.into());
    add("label", sentence(&input.label).into());
    add("type", type_name(input).into());
    let present = form
        .values
        .get(input.name)
        .filter(|value| !value.is_empty());
    let value = match (&input.control, present) {
        (Control::Fixed(text), _) => sentence(text).into(),
        (Control::Checkbox, Some(value)) => (value == "true").into(),
        (_, value) => json!(value),
    };
    add(
        if is_change {
            "present_value"
        } else {
            "default_value"
        },
        value,
    );
    let is_required = form.required.contains(input.name);
    add("is_required", is_required.into());
    if let Control::Text { max } = input.control {
        add("max_characters", max.into());
    }
    if !input.help.is_empty() {
        add("help", sentence(&input.help).into());
    }
    if let Some(options) = options(input) {
        let option = |option: &crate::web::admin::editor::Choice| json!({"value": option.value, "name": sentence(&option.label)});
        add("choices", options.map(option).collect());
    }
    if is_fixed(input) {
        add("can_change", false.into());
    }
    Value::Object(field)
}

pub async fn forms(call: &Call<'_>) -> Result<Value, ToolError> {
    check_right(call)?;
    let page = call.page;
    let Some(kind) = read_form(call)? else {
        let forms = allowed(call).into_iter().map(|form| {
            let use_for = page.t(&format!("agent.form.{}.one", form.code()));
            json!({"form": form, "for": use_for})
        });
        return Ok(json!({
            "forms": forms.collect::<Vec<_>>(),
            "help": "Call this tool again with a form. A deletion cannot be proposed.",
        }));
    };
    let key = read_key(call)?;
    let mut db = call.db.acquire().await?;
    let form = forms::describe(kind, page, &mut db, key.as_deref()).await?;
    let Some(form) = form else {
        return unknown_object(kind, key.as_deref());
    };
    let fields = form.inputs.iter();
    let fields = fields.map(|input| describe(input, &form, key.is_some()));
    Ok(json!({
        "form": kind,
        "object_id": key,
        "action": if key.is_some() { "change" } else { "addition" },
        "object": filled(&sentence(&form.title)),
        "fields": fields.collect::<Vec<_>>(),
    }))
}

/// The values in their only way to be written. Every mistake at once.
fn read_values(sent: &Map<String, Value>, inputs: &[Input]) -> Result<Values, ToolError> {
    let (mut values, mut mistakes) = (Values::new(), Vec::new());
    for (name, value) in sent {
        let Some(input) = inputs.iter().find(|input| input.name == name) else {
            let name: String = name.chars().take(60).collect();
            let known: Vec<_> = inputs.iter().map(|input| input.name).collect();
            mistakes.push(format!(
                "{name}: unknown field, expected {}.",
                one_of(&known)
            ));
            continue;
        };
        if is_fixed(input) {
            mistakes.push(format!("{name}: this field cannot be changed."));
            continue;
        }
        match normalise(input, value) {
            Ok(value) => {
                values.insert(name.clone(), value);
            }
            Err(message) => mistakes.push(format!("{name}: {message}")),
        }
    }
    if mistakes.is_empty() {
        Ok(values)
    } else {
        not_created(&mistakes.join(" "))
    }
}

fn not_created<T>(reason: &str) -> Result<T, ToolError> {
    refuse(format!("No proposal created. {}", sentence(reason)))
}

fn explain<T>(kind: FormKind, key: Option<&str>, refusal: Refusal) -> Result<T, ToolError> {
    match refusal {
        Refusal::Gone => unknown_object(kind, key),
        Refusal::Nothing => not_created("These values are already those of P\u{e9}cule."),
        Refusal::Mistakes(mistakes) => {
            let mut text = String::new();
            for (field, message) in mistakes {
                let separator = if field.is_empty() { "" } else { ": " };
                // Writing in a text never fails.
                let _ = write!(text, "{field}{separator}{message} ");
            }
            not_created(text.trim_end())
        }
    }
}

fn similar(entry: &BudgetEntry) -> Value {
    json!({
        "number": entry.id,
        "amount": exact(entry.amount),
        "status": entry.status,
        "note": entry.note,
    })
}

/// What the page fills by itself, in words.
fn defaults(page: &Page, review: &Review) -> Map<String, Value> {
    let defaults = review.defaults.iter().filter_map(|(name, value)| {
        let input = review.input(name)?;
        let value = sentence(&readable(page, input, value));
        Some((sentence(&input.label), value.into()))
    });
    defaults.collect()
}

pub async fn propose(call: &Call<'_>) -> Result<Value, ToolError> {
    check_right(call)?;
    let (page, arguments) = (call.page, call.arguments);
    let is_confirmed = arguments.flag("confirm_duplicate")?;
    let Some(kind) = read_form(call)? else {
        return refuse("form is missing. The tool forms lists them.");
    };
    let key = read_key(call)?;
    let key = key.as_deref();
    let reason = arguments.long_text("reason", REASON_CHARS)?;
    let sent = arguments.object("values")?;
    if Value::Object(sent.clone()).to_string().chars().count() > VALUES_CHARS {
        return not_created(&format!(
            "values is too long: {VALUES_CHARS} characters at most."
        ));
    }

    let mut tx = call.db.begin().await?;
    let Some(form) = forms::describe(kind, page, &mut tx, key).await? else {
        return unknown_object(kind, key);
    };
    let proposed = read_values(&sent, &form.inputs)?;
    let review = match forms::review(kind, page, &mut tx, key, &proposed, true).await? {
        Ok(review) => review,
        Err(refusal) => return explain(kind, key, refusal),
    };
    let summary = summary(page, kind, key, &review);
    let similar_entries = if kind == FormKind::Entry && key.is_none() {
        similar_entries(page, &mut tx, &review.fields).await?
    } else {
        Vec::new()
    };
    let proposal = NewProposal {
        token_id: call.caller.token_id,
        agent_name: &call.caller.name,
        form: kind.code(),
        object_key: key,
        proposed: &review.proposed,
        before: &review.before,
        reason: &reason,
        summary: &summary,
    };
    let id = match add(&mut tx, &proposal, is_confirmed).await? {
        Added::New(id) => id,
        Added::Already(id) => {
            return Ok(json!({
                "proposal": id,
                "state": Status::Waiting,
                "already_proposed": true,
                "message": format!(
                    "The same proposal already waits: no. {id}. Nothing was created. For a second \
                     identical one on purpose: confirm_duplicate = true."
                ),
            }));
        }
    };
    tx.commit().await?;

    let mut answer = json!({
        "proposal": id,
        "state": Status::Waiting,
        "action": sentence(&summary),
        "message": format!(
            "Proposal no. {id} is saved. It waits for the approval of an administrator. The data \
             of P\u{e9}cule has not changed yet."
        ),
    });
    let defaults = defaults(page, &review);
    if !defaults.is_empty() {
        answer["default_values"] = Value::Object(defaults);
    }
    if !similar_entries.is_empty() {
        answer["warning"] =
            "For this month, this category and this member, the budget already has \
             the entries below. If it is the same payment, tell the person: the proposal would \
             count it twice. To confirm an expected entry, propose its change with object_id \
             instead. The administrator is warned too."
                .into();
        answer["similar_entries"] = similar_entries.iter().map(similar).collect();
    }
    Ok(answer)
}

enum Added {
    New(i64),
    Already(i64),
}

async fn add(
    db: &mut PgConnection,
    proposal: &NewProposal<'_>,
    is_confirmed: bool,
) -> Result<Added, ToolError> {
    agent::lock_token(db, proposal.token_id).await?;
    if !is_confirmed && let Some(id) = agent::identical_proposal(db, proposal).await? {
        return Ok(Added::Already(id));
    }
    let (_, waiting) = agent::count_of_token(&mut *db, proposal.token_id).await?;
    if waiting >= MAX_WAITING {
        return refuse(format!(
            "{MAX_WAITING} proposals of this token already wait. An administrator must look at \
             them first."
        ));
    }
    Ok(Added::New(agent::add_proposal(db, proposal).await?))
}

fn state(call: &Call<'_>, proposal: &Proposal) -> Value {
    let key = proposal
        .result_key
        .as_ref()
        .or(proposal.object_key.as_ref());
    json!({
        "proposal": proposal.id,
        "form": proposal.form,
        "action": sentence(&proposal.summary),
        "state": proposal.status,
        "created_at": call.time(proposal.created_at),
        "approved_at": proposal.processed_at.map(|time| call.time(time)),
        "object_id": key,
    })
}

pub async fn mine(call: &Call<'_>) -> Result<Value, ToolError> {
    let token_id = call.caller.token_id;
    let number = call.arguments.optional_number("proposal")?;
    let wanted = Wanted {
        id: number,
        token_id: Some(token_id),
        ..Wanted::default()
    };
    let part = Part {
        limit: SHOWN_PROPOSALS,
        offset: 0,
    };
    let found = agent::proposals(call.db, wanted, part).await?;
    if let Some(number) = number {
        return match found.first() {
            Some(proposal) => Ok(state(call, proposal)),
            None => refuse(format!(
                "This token has no proposal no. {number}: it never existed, or an administrator \
                 deleted it."
            )),
        };
    }
    let (total, waiting) = agent::count_of_token(call.db, token_id).await?;
    let found: Vec<_> = found.iter().map(|proposal| state(call, proposal)).collect();
    Ok(json!({"total": total, "waiting": waiting, "proposals": found}))
}
