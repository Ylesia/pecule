//! First page of the administration: language, modules, then the links to the other pages.

use askama::Template;
use axum::{Form, extract::State, http::StatusCode, response::Response};
use tower_sessions::Session;

use super::{Part, parts};
use crate::{
    db::{
        self,
        admin::changes::{self, Action, NewChange},
    },
    i18n::Lang,
    modules::{Module, ModuleSwitches},
    state::AppState,
    web::{
        error::AppError,
        flash::{self, Message},
        form::Fields,
        page::{Page, go_to, render},
    },
};

pub const SUBJECT: &str = "settings";

#[derive(Template)]
#[template(path = "admin/settings.html")]
struct SettingsPage {
    switches: [(&'static str, Module, bool); 3],
    parts: Vec<Part>,
    page: Page,
}

pub async fn show(page: Page) -> Result<Response, AppError> {
    render(&SettingsPage {
        switches: page.modules.fields(),
        parts: parts(&page),
        page,
    })
}

pub async fn submit(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Form(form): Form<Fields>,
) -> Result<Response, AppError> {
    let lang = Lang::from_code(form.get("language"));
    let lang = lang.ok_or(AppError::Status(StatusCode::BAD_REQUEST))?;
    // A browser sends nothing for an unchecked box.
    let is_on = |module: Module| !form.get(module.code()).is_empty();
    let modules = ModuleSwitches {
        rental: is_on(Module::Rental),
        income_tax: is_on(Module::IncomeTax),
        loan: is_on(Module::Loan),
    };
    let mut fields = Vec::new();
    if lang != page.lang {
        fields.push("language".to_owned());
    }
    for ((name, _, before), (_, _, after)) in
        page.modules.fields().into_iter().zip(modules.fields())
    {
        if before != after {
            fields.push(name.to_owned());
        }
    }
    let mut tx = state.db.begin().await?;
    db::settings::save(&mut *tx, lang, modules).await?;
    if !fields.is_empty() {
        let change = NewChange {
            fields,
            ..NewChange::new(Action::Changed, SUBJECT, "")
        };
        changes::record(&mut tx, page.user_id()?, &change).await?;
    }
    tx.commit().await?;
    // In the language just chosen.
    flash::add(&session, Message::success(lang.text("admin.saved"))).await?;
    Ok(go_to("/admin"))
}
