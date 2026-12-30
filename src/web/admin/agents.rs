//! Access of the AI agents: their tokens, the log of their calls, and what they propose.

use std::collections::BTreeMap;

use askama::Template;
use axum::{
    extract::{Path, Query, State},
    response::Response,
};
use sqlx::PgConnection;
use tower_sessions::Session;

use super::{
    budget::{Categories, RecurringEntries},
    editor::{Context, Control, Deletion, Editor, Input, Object, Paths, Saved, Section, paths},
    list::{self, Cell, Choice, Filter, List, Paging, Row, Selection},
    tax_parameters::TaxParameters,
    wealth::{Accounts, Assets},
};
use crate::{
    agent::{
        forms::{self, FormKind, readable, to_page},
        proposals::{self, Approval, Warnings, shorten, stored},
        tokens::NewToken,
    },
    db::{
        admin::changes::{self, Action, NewChange},
        agent::{self, NAME_CHARS, Proposal, Status, Token, TokenInput, Values, Wanted},
        budget::{entries::BudgetEntry, subscriptions::Answer},
    },
    modules::Module,
    state::AppState,
    web::{
        budget::subscriptions::Question,
        error::AppError,
        flash::{self, Message},
        form::{Fields, FormReader, FormState, checkbox_value},
        page::{Page, go_to, read_id, render},
    },
};

pub const CALLS: &str = "/admin/agent-calls";
pub const PROPOSALS: &str = "/admin/agent-proposals";
pub const APPROVE_SEVERAL: &str = "/admin/agent-proposals/approve";
pub const PROPOSAL: &str = "/admin/agent-proposals/{id}";
pub const APPROVE: &str = "/admin/agent-proposals/{id}/approve";
pub const EDIT: &str = "/admin/agent-proposals/{id}/edit";
pub const DELETE: &str = "/admin/agent-proposals/{id}/delete";

/// Characters shown for the parameters of a call, and for a value of a proposal.
const SHOWN_PARAMETERS: usize = 80;
const SHOWN_VALUE: usize = 500;

// ----- Tokens -----

pub struct AgentTokens;

fn token_form(token: &TokenInput) -> FormState {
    FormState::new([
        ("name", token.name.clone()),
        ("is_active", checkbox_value(token.is_active)),
        (
            "expires_on",
            token
                .expires_on
                .map(|date| date.to_string())
                .unwrap_or_default(),
        ),
        ("can_read_admin", checkbox_value(token.can_read_admin)),
        ("can_propose", checkbox_value(token.can_propose)),
    ])
}

fn last_call(page: &Page, token: &Token) -> String {
    match &token.last_call_at {
        Some(time) => page.date_time(time),
        None => page.t("agent.token.no_call"),
    }
}

impl Editor for AgentTokens {
    const PATHS: Paths = paths!("/admin/agent-tokens");
    const SUBJECT: &'static str = "agent_tokens";

    async fn list(
        context: &Context<'_>,
        db: &mut PgConnection,
        _query: &Fields,
    ) -> Result<List, AppError> {
        let page = context.page;
        let tokens = agent::tokens(db, None).await?.into_iter();
        let rows = tokens.map(|token| {
            let expires_on = token.expires_on.map(|date| page.date(date));
            let last_call = last_call(page, &token);
            Row::linked(
                Self::PATHS.object(token.id),
                vec![
                    Cell::Text(token.name),
                    Cell::Text(token.prefix),
                    Cell::Flag(token.is_active),
                    Cell::Text(expires_on.unwrap_or_default()),
                    Cell::Text(last_call),
                    Cell::Text(page.date_time(&token.created_at)),
                ],
            )
        });
        let columns = [
            "name",
            "token_prefix",
            "is_active",
            "expires_on",
            "last_call_at",
            "created_at",
        ];
        Ok(List::new(Self::SUBJECT, &columns, rows.collect()))
    }

    async fn load(
        _page: &Page,
        db: &mut PgConnection,
        key: &str,
    ) -> Result<Option<Object>, AppError> {
        let token = agent::tokens(db, Some(read_id(key)?)).await?.pop();
        Ok(token.map(|token| Object {
            form: token_form(&TokenInput {
                name: token.name.clone(),
                is_active: token.is_active,
                expires_on: token.expires_on,
                can_read_admin: token.can_read_admin,
                can_propose: token.can_propose,
            }),
            name: token.name,
        }))
    }

    fn blank(_page: &Page, _query: &Fields) -> FormState {
        token_form(&TokenInput {
            name: String::new(),
            is_active: true,
            expires_on: None,
            can_read_admin: true,
            can_propose: true,
        })
    }

    async fn sections(
        page: &Page,
        db: &mut PgConnection,
        key: Option<&str>,
    ) -> Result<Vec<Section>, AppError> {
        let input = |name, control| {
            Input::new(page, name, control).help(page.t(&format!("agent.token.help.{name}")))
        };
        let mut form = Section::new(vec![
            input("name", Control::Text { max: NAME_CHARS }),
            input("is_active", Control::Checkbox),
            input("expires_on", Control::Date),
            input("can_read_admin", Control::Checkbox),
            input("can_propose", Control::Checkbox),
        ]);
        let Some(key) = key else {
            let texts = ["agent.token.where_figures_go", "agent.token.shown_once"];
            form.text = texts.map(|key| page.t(key)).join(" ");
            return Ok(vec![form]);
        };
        let token = agent::tokens(db, Some(read_id(key)?)).await?.pop();
        let token = token.ok_or(AppError::NotFound)?;
        let fixed = |name, text| Input::new(page, name, Control::Fixed(text));
        let created_by = token.created_by.clone();
        let facts = vec![
            fixed("token_prefix", token.prefix.clone()),
            fixed("last_call_at", last_call(page, &token)),
            fixed("created_by", page.person(&created_by)),
            fixed("created_at", page.date_time(&token.created_at)),
        ];
        Ok(vec![form, Section::new(facts)])
    }

    async fn save(
        context: &Context<'_>,
        db: &mut PgConnection,
        key: Option<&str>,
        form: &mut FormReader<'_>,
        _file: Option<Vec<u8>>,
    ) -> Result<Option<Saved>, AppError> {
        let input = TokenInput {
            name: form.required_text("name", NAME_CHARS),
            is_active: form.checkbox("is_active"),
            expires_on: form.optional_date("expires_on"),
            can_read_admin: form.checkbox("can_read_admin"),
            can_propose: form.checkbox("can_propose"),
        };
        if !form.state.is_valid() {
            return Ok(None);
        }
        if let Some(key) = key {
            agent::update_token(db, read_id(key)?, &input).await?;
            return Ok(Some(Saved::new(key)));
        }
        let new = NewToken::generate();
        let secret = (new.hash.as_str(), new.prefix.as_str());
        let id = agent::add_token(db, &input, secret, context.user_id()?).await?;
        Ok(Some(Saved {
            shown_once: Some(new.token),
            ..Saved::new(id)
        }))
    }

    async fn delete(
        _context: &Context<'_>,
        db: &mut PgConnection,
        key: &str,
    ) -> Result<Deletion, AppError> {
        agent::delete_token(db, read_id(key)?).await?;
        Ok(Deletion::Done)
    }
}

// ----- Calls -----

pub async fn calls(
    State(state): State<AppState>,
    page: Page,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let paging = Paging::read(&query);
    let succeeded = match query.get("outcome") {
        "yes" => Some(true),
        "no" => Some(false),
        _ => None,
    };
    let (agent, tool) = (query.get("agent"), query.get("tool"));
    let rows = agent::calls(&state.db, agent, tool, succeeded, paging.part()).await?;
    let outcome = |succeeded: bool| {
        page.t(if succeeded {
            "agent.call.succeeded"
        } else {
            "agent.call.failed"
        })
    };
    let rows = rows.into_iter().map(|call| {
        let duration = page.with("agent.call.duration", "count", call.duration_ms.to_string());
        Row::new(vec![
            Cell::Text(page.date_time(&call.called_at)),
            Cell::Text(call.agent_name),
            Cell::Text(call.tool),
            Cell::Text(shorten(&call.parameters, SHOWN_PARAMETERS)),
            Cell::Number(duration),
            Cell::Text(outcome(call.succeeded)),
        ])
    });
    let (agents, tools) = agent::call_names(&state.db).await?;
    let same = |name: String| (name.clone(), name);
    let outcomes = [("yes", true), ("no", false)];
    let outcomes = outcomes.map(|(code, succeeded)| (code.to_owned(), outcome(succeeded)));
    let filters = vec![
        Filter::select(&page, &query, "agent", agents.into_iter().map(same)),
        Filter::select(&page, &query, "tool", tools.into_iter().map(same)),
        Filter::select(&page, &query, "outcome", outcomes),
    ];
    let columns = [
        "called_at",
        "agent",
        "tool",
        "parameters",
        "duration",
        "outcome",
    ];
    let list = List::new("agent_calls", &columns, rows.collect())
        .with_filters(filters)
        .with_paging(&page, &query, paging);
    list::show(page, list)
}

// ----- Proposals -----

fn proposal_address(id: i64) -> String {
    format!("{PROPOSALS}/{id}")
}

fn status_name(page: &Page, status: Status) -> String {
    page.t(&format!("agent.status.{}", status.code()))
}

/// Without a choice, what is left to do.
fn status_filter(page: &Page, query: &Fields) -> (Filter, Option<Status>) {
    const ALL: &str = "all";
    let chosen = query.get("status");
    let status = match chosen {
        ALL => None,
        "" => Some(Status::Waiting),
        code => Some(Status::from_code(code).unwrap_or(Status::Waiting)),
    };
    let choice = |value: &str, label| Choice {
        value: value.to_owned(),
        label,
        is_chosen: value == chosen,
    };
    let filter = Filter::Select {
        name: "status",
        label: page.field_name("status"),
        choices: vec![
            choice("", status_name(page, Status::Waiting)),
            choice(Status::Approved.code(), status_name(page, Status::Approved)),
            choice(ALL, page.t("admin.list.all")),
        ],
    };
    (filter, status)
}

pub async fn list_proposals(
    State(state): State<AppState>,
    page: Page,
    Query(query): Query<Fields>,
) -> Result<Response, AppError> {
    let paging = Paging::read(&query);
    let (status_filter, status) = status_filter(&page, &query);
    let wanted = Wanted {
        status,
        agent: query.get("agent"),
        ..Wanted::default()
    };
    let rows = agent::proposals(&state.db, wanted, paging.part()).await?;
    let has_waiting = rows.iter().any(Proposal::is_waiting);
    let rows = rows.into_iter().map(|proposal| Row {
        choice: proposal.is_waiting().then(|| proposal.id.to_string()),
        ..Row::linked(
            proposal_address(proposal.id),
            vec![
                Cell::Text(page.with("agent.number", "number", proposal.id.to_string())),
                Cell::Text(page.date_time(&proposal.created_at)),
                Cell::Text(proposal.agent_name),
                Cell::Text(proposal.summary),
                Cell::Text(status_name(&page, proposal.status)),
            ],
        )
    });
    let agents = agent::proposal_agents(&state.db).await?.into_iter();
    let agents = agents.map(|name| (name.clone(), name));
    let filters = vec![
        status_filter,
        Filter::select(&page, &query, "agent", agents),
    ];
    let columns = ["number", "created_at", "agent", "summary", "status"];
    let mut list = List::new(proposals::SUBJECT, &columns, rows.collect())
        .with_filters(filters)
        .with_paging(&page, &query, paging);
    list.selection = has_waiting.then(|| Selection {
        address: APPROVE_SEVERAL,
        text: page.t("agent.action.approve_selected"),
    });
    list::show(page, list)
}

/// A value of the table: field, value of Pécule, proposed value.
struct Line {
    label: String,
    present: String,
    proposed: String,
}

#[derive(Template)]
#[template(path = "admin/agent_proposal.html")]
struct ProposalPage {
    page: Page,
    proposal: Proposal,
    approver: Option<String>,
    /// Page of what was added or is to change, if it is still there.
    object_address: Option<String>,
    lines: Vec<Line>,
    /// Filled by the form itself: (label, value).
    defaults: Vec<(String, String)>,
    /// Why it cannot be approved as it is.
    problems: Vec<String>,
    remark: Option<String>,
    warnings: Warnings,
    is_confirmed: bool,
    question: Option<Question>,
}

impl ProposalPage {
    fn number(&self) -> String {
        let number = self.proposal.id.to_string();
        self.page.with("agent.number", "number", number)
    }

    /// "Groceries, 45.90 €, Partner1, "Market": expected entry".
    fn similar_entry(&self, entry: &BudgetEntry) -> String {
        let page = &self.page;
        let mut parts = vec![
            entry.category_name.clone(),
            page.money(entry.amount),
            page.member(&entry.member_name),
        ];
        if !entry.note.is_empty() {
            parts.push(page.with("budget.duplicate.note", "note", &entry.note));
        }
        let status = if entry.is_expected() {
            "agent.warning.expected_entry"
        } else {
            "agent.warning.actual_entry"
        };
        page.with(status, "entry", parts.join(", "))
    }
}

/// Where a person sees and changes such an object.
fn object_address(kind: FormKind, key: &str) -> String {
    let scenario = |module: Module| format!("{}/scenarios/{key}", module.path());
    match kind {
        FormKind::Entry => format!("/budget/entries/{key}/edit"),
        FormKind::Subscription => format!("/budget/subscriptions/{key}"),
        FormKind::Holding => format!("/wealth/holdings/{key}/edit"),
        FormKind::Balance => "/admin/balances".to_owned(),
        FormKind::RentalScenario => scenario(Module::Rental),
        FormKind::IncomeTaxScenario => scenario(Module::IncomeTax),
        FormKind::LoanScenario => scenario(Module::Loan),
        FormKind::RecurringEntry => RecurringEntries::PATHS.object(key),
        FormKind::Category => Categories::PATHS.object(key),
        FormKind::Account => Accounts::PATHS.object(key),
        FormKind::Asset => Assets::PATHS.object(key),
        FormKind::TaxParameter => TaxParameters::PATHS.object(key),
    }
}

async fn find(state: &AppState, id: &str) -> Result<Proposal, AppError> {
    let found = agent::find_proposal(&state.db, read_id(id)?).await?;
    found.ok_or(AppError::NotFound)
}

/// A damaged proposal is shown too, so that it can be deleted: nothing here believes that its
/// values are right.
async fn show_proposal(
    state: &AppState,
    page: Page,
    proposal: Proposal,
    confirmed: &str,
    question: Option<Question>,
) -> Result<Response, AppError> {
    let mut db = state.db.acquire().await?;
    let kind = FormKind::from_code(&proposal.form).filter(|kind| kind.is_available(&page));
    let mut problems = Vec::new();
    let mut checked = None;
    if proposal.is_waiting() {
        match proposals::check(&page, &mut db, &proposal).await? {
            Ok(found) => checked = Some(found),
            Err(found) => problems = found,
        }
    }
    let key = proposal
        .result_key
        .as_deref()
        .or(proposal.object_key.as_deref());
    let mut address = None;
    let mut inputs = Vec::new();
    if let Some(kind) = kind {
        let mut described = match key {
            Some(key) => forms::describe(kind, &page, &mut db, Some(key)).await?,
            None => None,
        };
        address = key
            .filter(|_| described.is_some())
            .map(|key| object_address(kind, key));
        if described.is_none() || proposal.object_key.is_none() {
            described = forms::describe(kind, &page, &mut db, None).await?;
        }
        inputs = described.map(|form| form.inputs).unwrap_or_default();
    }
    drop(db);

    let any = |values: &serde_json::Value| -> BTreeMap<String, String> {
        let text = |value: &serde_json::Value| {
            let text = value.as_str().map(str::to_owned);
            text.unwrap_or_else(|| value.to_string())
        };
        let values = values.as_object().into_iter().flatten();
        values
            .map(|(name, value)| (name.clone(), text(value)))
            .collect()
    };
    let proposed = any(&proposal.proposed);
    let before = match &checked {
        Some(checked) => checked.review.now.clone(),
        None => any(&proposal.before),
    };
    let show = |name: &str, value: &String| {
        let input = inputs.iter().find(|input| input.name == name);
        let text = input.map_or_else(|| value.clone(), |input| readable(&page, input, value));
        shorten_value(&text)
    };
    // PostgreSQL does not keep the order of the fields: that of the form, then the unknown ones.
    let known = inputs
        .iter()
        .map(|input| (input.name.to_owned(), input.label.clone()));
    let is_known = |name: &str| inputs.iter().any(|input| input.name == name);
    let unknown = proposed.keys().filter(|name| !is_known(name));
    let unknown = unknown.map(|name| {
        let label = page.with("agent.unknown_field", "name", shorten(name, 60));
        (name.clone(), label)
    });
    let lines = known.chain(unknown).filter_map(|(name, label)| {
        let present = before.get(&name).map(|value| show(&name, value));
        Some(Line {
            proposed: show(&name, proposed.get(&name)?),
            present: present.unwrap_or_else(|| "\u{2014}".to_owned()),
            label,
        })
    });
    let lines = lines.collect();
    let (defaults, remark, warnings) = match checked {
        Some(checked) => {
            let defaults = checked.review.inputs.iter().filter_map(|input| {
                let value = checked.review.defaults.get(input.name)?;
                Some((input.label.clone(), readable(&page, input, value)))
            });
            (defaults.collect(), checked.review.remark, checked.warnings)
        }
        None => (Vec::new(), None, Warnings::default()),
    };
    render(&ProposalPage {
        approver: agent::approver(&state.db, proposal.id).await?,
        object_address: address,
        lines,
        defaults,
        problems,
        remark,
        is_confirmed: !warnings.is_empty() && confirmed == warnings.fingerprint(),
        warnings,
        question,
        proposal,
        page,
    })
}

/// Keeps the lines of a long text.
fn shorten_value(text: &str) -> String {
    if text.chars().count() <= SHOWN_VALUE {
        return text.to_owned();
    }
    let kept: String = text.chars().take(SHOWN_VALUE).collect();
    kept + "\u{2026}"
}

pub async fn proposal(
    State(state): State<AppState>,
    page: Page,
    Path(id): Path<String>,
) -> Result<Response, AppError> {
    let proposal = find(&state, &id).await?;
    show_proposal(&state, page, proposal, "", None).await
}

pub async fn approve(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Path(id): Path<String>,
    axum::Form(fields): axum::Form<Fields>,
) -> Result<Response, AppError> {
    let answer = Answer {
        same_entry: fields.get("same_entry").to_owned(),
        proposed: fields.get("proposed_entries").to_owned(),
    };
    let id = read_id(&id)?;
    approve_one(&state, page, &session, id, fields.get("confirmed"), &answer).await
}

async fn approve_one(
    state: &AppState,
    page: Page,
    session: &Session,
    id: i64,
    confirmed: &str,
    answer: &Answer,
) -> Result<Response, AppError> {
    let context = Context { state, page: &page };
    let messages = match proposals::approve(&context, id, confirmed, answer).await? {
        Approval::Done(proposal) => {
            let number = id.to_string();
            let values = [("number", number.as_str()), ("summary", &proposal.summary)];
            let text = page.lang.text_with("agent.approved", &values);
            flash::add(session, Message::success(text)).await?;
            return Ok(go_to(PROPOSALS));
        }
        Approval::Gone => {
            let text = page.t("agent.refusal.proposal_gone");
            flash::add(session, Message::error(text)).await?;
            return Ok(go_to(PROPOSALS));
        }
        Approval::Question(question) => {
            let proposal = find(state, &id.to_string()).await?;
            return show_proposal(state, page, proposal, confirmed, Some(question)).await;
        }
        Approval::ToConfirm(_) => vec![page.t("agent.confirm_first")],
        Approval::Refused(problems) => {
            let problems = problems.into_iter();
            let sentence = |problem| page.with("agent.nothing_changed", "reason", problem);
            problems.map(sentence).collect()
        }
    };
    for message in messages {
        flash::add(session, Message::error(message)).await?;
    }
    Ok(go_to(&proposal_address(id)))
}

/// Each one alone, all or nothing. What needs a decision is left for its page.
pub async fn approve_several(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    axum::Form(fields): axum::Form<Fields>,
) -> Result<Response, AppError> {
    let context = Context {
        state: &state,
        page: &page,
    };
    let mut ids: Vec<i64> = fields
        .all("choice")
        .filter_map(|id| read_id(id).ok())
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let mut done = Vec::new();
    for id in &ids {
        let approval = proposals::approve(&context, *id, "", &Answer::default()).await?;
        let (key, reason) = match approval {
            Approval::Done(_) => {
                done.push(id.to_string());
                continue;
            }
            Approval::ToConfirm(warnings) => ("agent.left_aside", warnings.texts(&page).join(" ")),
            Approval::Question(_) => ("agent.left_aside", page.t("agent.warning.question")),
            Approval::Refused(problems) => ("agent.not_approved", problems.join(" ")),
            Approval::Gone => ("agent.not_approved", page.t("agent.refusal.proposal_gone")),
        };
        let values = [("number", &id.to_string()), ("reason", &reason)];
        let values = values.map(|(name, value)| (name, value.as_str()));
        let text = page.lang.text_with(key, &values);
        flash::add(&session, Message::error(text)).await?;
    }
    if ids.is_empty() {
        let text = page.t("agent.none_selected");
        flash::add(&session, Message::error(text)).await?;
    }
    if !done.is_empty() {
        let text = page.lang.count("agent.several_approved", done.len());
        let text = format!("{text} {}", done.join(", "));
        flash::add(&session, Message::success(text)).await?;
    }
    Ok(go_to(PROPOSALS))
}

// ----- Change -----

#[derive(Template)]
#[template(path = "admin/agent_proposal_edit.html")]
struct EditPage {
    page: Page,
    proposal: Proposal,
    inputs: Vec<Input>,
    form: FormState,
    /// JSON of the values shown when the page was opened.
    shown: String,
    problems: Vec<String>,
}

impl EditPage {
    fn number(&self) -> String {
        let number = self.proposal.id.to_string();
        self.page.with("agent.number", "number", number)
    }
}

/// The form of a proposal: its fields, their values when nothing is proposed, and the proposal.
struct Editable {
    proposal: Proposal,
    inputs: Vec<Input>,
    base: Values,
    proposed: Values,
}

/// None when it cannot be changed: the reason is told on its page.
async fn editable(
    state: &AppState,
    page: &Page,
    session: &Session,
    id: &str,
) -> Result<Option<Editable>, AppError> {
    let proposal = find(state, id).await?;
    let kind = FormKind::from_code(&proposal.form).filter(|kind| kind.is_available(page));
    let problem = if proposal.is_waiting() {
        "agent.refusal.unknown_form"
    } else {
        "agent.refusal.approved_cannot_change"
    };
    let kind = kind.filter(|_| proposal.is_waiting());
    let proposed = stored(&proposal.proposed).unwrap_or_default();
    let mut problem = Some(problem);
    let mut form = None;
    if let Some(kind) = kind {
        let mut db = state.db.acquire().await?;
        let key = proposal.object_key.as_deref();
        form = forms::describe_for(kind, page, &mut db, key, &proposed).await?;
        problem = form.is_none().then_some("agent.refusal.object_gone");
    }
    if let Some(problem) = problem {
        flash::add(session, Message::error(page.t(problem))).await?;
    }
    Ok(form.map(|form| Editable {
        inputs: form.inputs,
        base: form.values,
        proposed,
        proposal,
    }))
}

fn show_edit(
    page: Page,
    editable: Editable,
    shown: Option<String>,
    typed: &Values,
    problems: Vec<String>,
) -> Result<Response, AppError> {
    let mut values = editable.base;
    values.extend(editable.proposed.clone());
    let shown = match shown {
        Some(shown) => shown,
        None => serde_json::to_string(&values).map_err(anyhow::Error::from)?,
    };
    values.extend(typed.clone());
    let mut inputs = editable.inputs;
    for input in &mut inputs {
        input.is_marked = editable.proposed.contains_key(input.name);
    }
    let fields = inputs.iter().map(|input| {
        let value = values.get(input.name).map_or("", String::as_str);
        (input.name, to_page(input, value, page.lang))
    });
    render(&EditPage {
        form: FormState::new(fields),
        proposal: editable.proposal,
        shown,
        problems,
        inputs,
        page,
    })
}

pub async fn ask_edit(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Path(id): Path<String>,
) -> Result<Response, AppError> {
    match editable(&state, &page, &session, &id).await? {
        Some(editable) => show_edit(page, editable, None, &Values::new(), Vec::new()),
        None => Ok(go_to(&proposal_address(read_id(&id)?))),
    }
}

pub async fn edit(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Path(id): Path<String>,
    axum::Form(fields): axum::Form<Fields>,
) -> Result<Response, AppError> {
    let number = read_id(&id)?;
    let Some(editable) = editable(&state, &page, &session, &id).await? else {
        return Ok(go_to(&proposal_address(number)));
    };
    let sent = fields.get("shown_values").to_owned();
    let shown: Values = serde_json::from_str(&sent).unwrap_or_default();
    let (inputs, proposed) = (&editable.inputs, &editable.proposed);
    let values = proposals::read_edited(&page, inputs, &fields, &shown, proposed);
    let context = Context {
        state: &state,
        page: &page,
    };
    if let Err(problems) = proposals::change(&context, number, &values).await? {
        return show_edit(page, editable, Some(sent), &values, problems);
    }
    if !fields.get("approve").is_empty() {
        return approve_one(&state, page, &session, number, "", &Answer::default()).await;
    }
    let text = page.with("agent.changed", "number", number.to_string());
    flash::add(&session, Message::success(text)).await?;
    Ok(go_to(&proposal_address(number)))
}

// ----- Delete -----

#[derive(Template)]
#[template(path = "admin/agent_proposal_delete.html")]
struct DeletePage {
    page: Page,
    proposal: Proposal,
}

pub async fn ask_delete(
    State(state): State<AppState>,
    page: Page,
    Path(id): Path<String>,
) -> Result<Response, AppError> {
    let proposal = find(&state, &id).await?;
    render(&DeletePage { page, proposal })
}

pub async fn delete(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Path(id): Path<String>,
) -> Result<Response, AppError> {
    let mut tx = state.db.begin().await?;
    let proposal = agent::lock_proposal(&mut tx, read_id(&id)?).await?;
    let proposal = proposal.ok_or(AppError::NotFound)?;
    agent::delete_proposal(&mut tx, proposal.id).await?;
    let name = proposals::name(&page, &proposal);
    let change = NewChange::new(Action::Deleted, proposals::SUBJECT, &name);
    changes::record(&mut tx, page.user_id()?, &change).await?;
    tx.commit().await?;
    let text = page.with("admin.deleted_object", "name", &name);
    flash::add(&session, Message::success(text)).await?;
    Ok(go_to(PROPOSALS))
}
