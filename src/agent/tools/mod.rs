//! What an agent can ask. Every tool reads, with the functions of the pages, so it gives the same
//! figures; only `propose` writes, and what it writes is a proposal.

mod administration;
mod budget;
mod json;
mod params;
mod proposals;
mod simulators;
mod wealth;

use serde_json::{Map, Value, json};
use sqlx::PgPool;

pub use params::Arguments;

use super::tokens::Caller;
use crate::{
    db::members,
    domain::coded::coded,
    modules::Module,
    web::{error::AppError, page::Page},
};
use params::{ALL, member_code};

pub enum ToolError {
    /// For the agent: what to change in its request.
    Refused(String),
    /// For the log of the server only.
    Internal(AppError),
}

impl<E: Into<AppError>> From<E> for ToolError {
    fn from(error: E) -> Self {
        Self::Internal(error.into())
    }
}

fn refuse<T>(message: impl Into<String>) -> Result<T, ToolError> {
    Err(ToolError::Refused(message.into()))
}

/// Who asks, and with what.
pub struct Call<'a> {
    pub caller: &'a Caller,
    pub page: &'a Page,
    pub db: &'a PgPool,
    pub arguments: &'a Arguments,
}

impl Call<'_> {
    fn enabled_simulators(&self) -> Vec<Module> {
        let switches = self.page.modules.fields().into_iter();
        switches
            .filter(|(_, _, is_on)| *is_on)
            .map(|(_, module, _)| module)
            .collect()
    }

    fn time(&self, time: jiff::Timestamp) -> String {
        json::minute(time, self.page.now.time_zone())
    }
}

coded!(Tool {
    Household = "household",
    BudgetMonth = "budget_month",
    BudgetYear = "budget_year",
    Subscriptions = "subscriptions",
    Wealth = "wealth",
    WealthHistory = "wealth_history",
    Asset = "asset",
    Scenarios = "scenarios",
    Scenario = "scenario",
    Administration = "administration",
    Forms = "forms",
    Propose = "propose",
    MyProposals = "my_proposals",
});

/// (name, JSON type, description)
type Parameter = (&'static str, ParameterType, &'static str);

#[derive(Clone, Copy)]
enum ParameterType {
    Text,
    /// Also accepted as a text.
    Number,
    Flag,
    Object,
}

const MEMBER: Parameter = (
    "member",
    ParameterType::Text,
    "Member of the household as given by the tool household, or all (default).",
);
const PERIOD: Parameter = (
    "period",
    ParameterType::Text,
    "7d, 1m (default), 3m, 1y, ytd (since 1 January) or all.",
);
const MODULE: Parameter = (
    "module",
    ParameterType::Text,
    "rental, income_tax or loan. Empty: the list of the modules.",
);

impl Tool {
    /// The only one that adds something to the database.
    pub const fn is_read_only(self) -> bool {
        !matches!(self, Self::Propose)
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::Household => {
                "To call first: members of the household, date of the day, modules in use and \
                 rights of this token."
            }
            Self::BudgetMonth => {
                "Budget of a month: entries, totals, balance, savings rate and what is left to \
                 live on. \"actual\" counts the confirmed entries; \"expected\" adds the expected \
                 ones. effect: signed amount, positive when money comes in. savings_rate in %. \
                 null: does not apply."
            }
            Self::BudgetYear => {
                "Budget of a year: categories by month, totals and averages, confirmed entries \
                 only. \"months\": 12 values from January to December, null without any entry. \
                 The average is over the months that started (month_count)."
            }
            Self::Subscriptions => {
                "Subscriptions: list, average cost per month and per year, to pay within 30 days. \
                 The totals per month and per year count the active ones; within_30_days adds \
                 those to come."
            }
            Self::Wealth => {
                "Wealth of the day: total, changes, gain, accounts, holdings, allocation. The \
                 changes of the accounts and of the holdings are over 1 month and include \
                 contributions and withdrawals. is_complete false: amounts without a price or \
                 without an exchange rate are not in the total."
            }
            Self::WealthHistory => {
                "The wealth over time, in euros: points of the curve and change. It includes \
                 contributions and withdrawals: a rise is not always a gain. At most 400 points; \
                 one_point_per tells whether they are by day, week, month or year."
            }
            Self::Asset => {
                "One asset: details, price, quantity held by the household, gain and curve of the \
                 price. Price, average cost, value and gain are in the currency of the asset."
            }
            Self::Scenarios => {
                "Saved scenarios of a simulator, with their main figures calculated again. \
                 Amounts in EUR, rates in %. state: calculated, missing_tax_parameters or \
                 inputs_to_correct. Rental: year 1, best regime. Income tax: a positive balance \
                 is left to pay, a negative one is a refund. The simulators follow French law."
            }
            Self::Scenario => {
                "One scenario: its inputs, then its results calculated again as on its page. \
                 Amounts in EUR, rates in %. Schedules and projection by year. results is null \
                 when nothing can be calculated: state tells why. Indicative simulation, which \
                 follows French law."
            }
            Self::Administration => {
                "Lists of the administration: members, categories, recurring entries, assets, tax \
                 parameters, accounts. 50 rows a page. is_active is false for what is archived, \
                 stopped or closed."
            }
            Self::Forms => {
                "Forms to propose an addition or a change. To call before propose. Without a \
                 parameter: the list. With form: its fields, their type and the possible choices."
            }
            Self::Propose => {
                "Proposes an addition or a change. Nothing changes until an administrator has \
                 approved the proposal."
            }
            Self::MyProposals => {
                "What became of the proposals sent with this token: waiting or approved. A \
                 refused proposal is deleted by the administrator: it is not listed any more, and \
                 its changes were not made."
            }
        }
    }

    const fn parameters(self) -> &'static [Parameter] {
        use ParameterType::{Flag, Number, Object, Text};

        match self {
            Self::Household => &[],
            Self::BudgetMonth => &[
                ("month", Text, "YYYY-MM. Empty: the current month."),
                MEMBER,
            ],
            Self::BudgetYear => &[("year", Number, "YYYY. Empty: the current year."), MEMBER],
            Self::Subscriptions | Self::Wealth => &[MEMBER],
            Self::WealthHistory => &[PERIOD, MEMBER],
            Self::Asset => &[
                (
                    "id",
                    Number,
                    "Number of the asset: asset_id in the holdings of the tool wealth.",
                ),
                PERIOD,
            ],
            Self::Scenarios => &[MODULE],
            Self::Scenario => &[
                MODULE,
                ("id", Number, "Number given by the tool scenarios."),
            ],
            Self::Administration => &[
                (
                    "section",
                    Text,
                    "members, categories, recurring_entries, assets, tax_parameters or accounts. \
                     Empty: the list of the sections.",
                ),
                (
                    "search",
                    Text,
                    "A part of the name, in capital letters or not, but with its accents. For \
                     tax_parameters, a year such as 2026 or a word.",
                ),
                ("page", Number, "From 1 (default)."),
            ],
            Self::Forms => &[
                ("form", Text, "Name of the form. Empty: the list."),
                (
                    "object_id",
                    Text,
                    "The object to change, to see its present values too. Empty: an addition.",
                ),
            ],
            Self::Propose => &[
                ("form", Text, "Name of the form, given by the tool forms."),
                (
                    "values",
                    Object,
                    "{field: value}, as described by the tool forms. For a change, send only the \
                     fields to change.",
                ),
                (
                    "object_id",
                    Text,
                    "The object to change. Empty: an addition.",
                ),
                (
                    "reason",
                    Text,
                    "Why, in one sentence, for the administrator.",
                ),
                (
                    "confirm_duplicate",
                    Flag,
                    "true to send the same proposal twice on purpose.",
                ),
            ],
            Self::MyProposals => &[(
                "proposal",
                Number,
                "Number of one proposal. Empty: the 50 latest.",
            )],
        }
    }

    /// JSON schema of the parameters. None is required: a missing one is explained by the tool.
    pub fn schema(self) -> Map<String, Value> {
        let properties = self.parameters().iter().map(|(name, kind, description)| {
            let types = match kind {
                ParameterType::Text => json!(["string", "null"]),
                ParameterType::Number => json!(["integer", "string", "null"]),
                ParameterType::Flag => json!(["boolean", "null"]),
                ParameterType::Object => json!(["object", "null"]),
            };
            let schema = json!({"type": types, "description": description});
            ((*name).to_owned(), schema)
        });
        let mut schema = Map::new();
        schema.insert("type".to_owned(), "object".into());
        schema.insert("properties".to_owned(), Value::Object(properties.collect()));
        schema.insert("additionalProperties".to_owned(), false.into());
        schema
    }

    fn check_names(self, arguments: &Arguments) -> Result<(), ToolError> {
        let known: Vec<_> = self.parameters().iter().map(|(name, ..)| *name).collect();
        let unknown = arguments.0.keys();
        let unknown: Vec<_> = unknown
            .filter(|name| !known.contains(&name.as_str()))
            .collect();
        let Some(first) = unknown.first() else {
            return Ok(());
        };
        let first: String = first.chars().take(100).collect();
        let expected = if known.is_empty() {
            "None is expected".to_owned()
        } else {
            format!("Possible: {}", known.join(", "))
        };
        refuse(format!("Unknown parameter: {first}. {expected}."))
    }

    pub async fn run(self, call: &Call<'_>) -> Result<Value, ToolError> {
        self.check_names(call.arguments)?;
        match self {
            Self::Household => household(call).await,
            Self::BudgetMonth => budget::month(call).await,
            Self::BudgetYear => budget::year(call).await,
            Self::Subscriptions => budget::subscriptions(call).await,
            Self::Wealth => wealth::overview(call).await,
            Self::WealthHistory => wealth::history(call).await,
            Self::Asset => wealth::asset(call).await,
            Self::Scenarios => simulators::list(call).await,
            Self::Scenario => simulators::one(call).await,
            Self::Administration => administration::list(call).await,
            Self::Forms => proposals::forms(call).await,
            Self::Propose => proposals::propose(call).await,
            Self::MyProposals => proposals::mine(call).await,
        }
    }
}

/// Where an agent starts. A module that is off is not there.
async fn household(call: &Call<'_>) -> Result<Value, ToolError> {
    let page = call.page;
    let members = members::all(call.db).await?;
    let mut members: Vec<_> = members
        .iter()
        .map(|member| member_code(member.name.as_deref()))
        .collect();
    members.push(ALL.to_owned());
    let simulators = call.enabled_simulators();
    let simulators: Vec<_> = simulators.into_iter().map(Module::code).collect();
    let mut modules = json!({
        "budget": [Tool::BudgetMonth, Tool::BudgetYear, Tool::Subscriptions],
        "wealth": [Tool::Wealth, Tool::WealthHistory, Tool::Asset],
        "administration": [Tool::Administration],
    });
    if !simulators.is_empty() {
        modules["simulators"] = json!([Tool::Scenarios, Tool::Scenario]);
    }
    Ok(json!({
        "today": page.now.date(),
        "time_zone": page.now.time_zone().iana_name(),
        "currency": "EUR",
        "language": page.lang.code(),
        "members": members,
        "modules": modules,
        "simulators": simulators,
        // Nothing changes there: an administrator approves each proposal.
        "proposals": [Tool::Forms, Tool::Propose, Tool::MyProposals],
        "rights": {
            "agent": call.caller.name,
            "read_the_data": true,
            "read_the_administration": call.caller.can_read_admin,
            "propose_changes": call.caller.can_propose,
        },
    }))
}
