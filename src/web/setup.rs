//! First start: household, language, modules. Closed for good once done.

use askama::Template;
use axum::{
    Form,
    extract::{Query, State},
    http::{HeaderMap, header},
    response::{IntoResponse, Redirect, Response},
};
use serde::Deserialize;
use subtle::ConstantTimeEq;

use super::{
    error::AppError,
    page::{Page, render},
};
use crate::{
    auth,
    config::Config,
    db::{self, setup::NewPartner},
    i18n::Lang,
    modules::{Module, ModuleSwitches},
    state::AppState,
};

const MAX_NAME_CHARS: usize = 50;

/// Code shown in the logs until the setup is done: only someone who can read them can create
/// the first accounts. It comes from the secret key, so it stays the same after a restart.
pub fn setup_code(config: &Config) -> String {
    let code = config.secret_key.sign("setup-code", &[]);
    format!(
        "{}-{}-{}-{}",
        &code[..4],
        &code[4..8],
        &code[8..12],
        &code[12..16]
    )
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct SetupForm {
    setup_code: String,
    language: String,
    partner1_name: String,
    partner1_username: String,
    partner1_password: String,
    partner1_password_again: String,
    partner2_name: String,
    partner2_username: String,
    partner2_password: String,
    partner2_password_again: String,
    partner2_is_admin: Option<String>,
    rental: Option<String>,
    income_tax: Option<String>,
    loan: Option<String>,
}

impl SetupForm {
    fn modules(&self) -> ModuleSwitches {
        ModuleSwitches {
            rental: self.rental.is_some(),
            income_tax: self.income_tax.is_some(),
            loan: self.loan.is_some(),
        }
    }
}

#[derive(Template)]
#[template(path = "setup.html")]
struct SetupPage {
    switches: [(&'static str, Module, bool); 3],
    partners: [PartnerFields; 2],
    page: Page,
    form: SetupForm,
    problems: Vec<String>,
}

/// What the page shows again for one partner. Never a password.
struct PartnerFields {
    title: String,
    prefix: &'static str,
    name: String,
    username: String,
    always_admin: bool,
    is_admin: bool,
}

impl SetupPage {
    fn new(page: Page, form: SetupForm, problems: Vec<String>) -> Self {
        let title = |number| page.lang.text_with("setup.partner", &[("number", number)]);
        Self {
            switches: form.modules().fields(),
            partners: [
                PartnerFields {
                    title: title("1"),
                    prefix: "partner1",
                    name: form.partner1_name.clone(),
                    username: form.partner1_username.clone(),
                    always_admin: true,
                    is_admin: true,
                },
                PartnerFields {
                    title: title("2"),
                    prefix: "partner2",
                    name: form.partner2_name.clone(),
                    username: form.partner2_username.clone(),
                    always_admin: false,
                    is_admin: form.partner2_is_admin.is_some(),
                },
            ],
            page,
            form,
            problems,
        }
    }
}

#[derive(Deserialize)]
pub struct ChosenLanguage {
    lang: Option<String>,
}

pub async fn show(
    mut page: Page,
    Query(chosen): Query<ChosenLanguage>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    let accepted = headers
        .get(header::ACCEPT_LANGUAGE)
        .and_then(|value| value.to_str().ok());
    page.lang = chosen
        .lang
        .as_deref()
        .and_then(Lang::from_code)
        .or_else(|| accepted.and_then(Lang::from_accept_language))
        .unwrap_or(page.lang);
    let on = || Some("on".to_owned());
    let form = SetupForm {
        language: page.lang.code().to_owned(),
        partner1_name: "Partner1".to_owned(),
        partner2_name: "Partner2".to_owned(),
        rental: on(),
        income_tax: on(),
        loan: on(),
        ..SetupForm::default()
    };
    render(&SetupPage::new(page, form, Vec::new()))
}

pub async fn submit(
    State(state): State<AppState>,
    mut page: Page,
    Form(form): Form<SetupForm>,
) -> Result<Response, AppError> {
    let chosen = Lang::from_code(&form.language);
    page.lang = chosen.unwrap_or(page.lang);
    let mut problems = check(&state.config, page.lang, &form);
    let Some(lang) = chosen.filter(|_| problems.is_empty()) else {
        if chosen.is_none() {
            problems.push(page.t("setup.problem.language"));
        }
        return render(&SetupPage::new(page, form, problems));
    };
    let modules = form.modules();
    let partners = [
        NewPartner {
            name: form.partner1_name.trim().to_owned(),
            username: form.partner1_username.trim().to_owned(),
            password_hash: state.passwords.hash(form.partner1_password).await?,
            is_admin: true,
        },
        NewPartner {
            name: form.partner2_name.trim().to_owned(),
            username: form.partner2_username.trim().to_owned(),
            password_hash: state.passwords.hash(form.partner2_password).await?,
            is_admin: form.partner2_is_admin.is_some(),
        },
    ];
    if !db::setup::create_household(&state.db, lang, modules, &partners).await? {
        return Err(AppError::NotFound);
    }
    tracing::info!("first setup done");
    Ok(Redirect::to("/login").into_response())
}

fn check(config: &Config, lang: Lang, form: &SetupForm) -> Vec<String> {
    let expected = setup_code(config);
    let typed = form.setup_code.trim().to_lowercase();
    if !bool::from(typed.as_bytes().ct_eq(expected.as_bytes())) {
        // Nothing else is checked for someone who does not have the code.
        return vec![lang.text("setup.problem.code")];
    }
    let mut problems = Vec::new();
    let partners = [
        (
            &form.partner1_name,
            &form.partner1_username,
            &form.partner1_password,
            &form.partner1_password_again,
        ),
        (
            &form.partner2_name,
            &form.partner2_username,
            &form.partner2_password,
            &form.partner2_password_again,
        ),
    ];
    for (number, (name, username, password, again)) in (1..).zip(partners) {
        let mut add = |key: &str| {
            let text = lang.text(key);
            let number = number.to_string();
            let values = [("number", number.as_str()), ("problem", text.as_str())];
            problems.push(lang.text_with("setup.problem.partner", &values));
        };
        if !(1..=MAX_NAME_CHARS).contains(&name.trim().chars().count()) {
            add("setup.problem.name");
        }
        if !auth::is_valid_username(username.trim()) {
            add("setup.problem.username");
        }
        if let Some(problem) = auth::password_problem(password, username.trim()) {
            add(problem);
        } else if password != again {
            add("setup.problem.password_again");
        }
    }
    let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
    if same(&form.partner1_name, &form.partner2_name) {
        problems.push(lang.text("setup.problem.same_name"));
    }
    if same(&form.partner1_username, &form.partner2_username) {
        problems.push(lang.text("setup.problem.same_username"));
    }
    problems
}
