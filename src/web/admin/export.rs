//! Page of the complete export, and its file.

use askama::Template;
use axum::{
    extract::State,
    http::header,
    response::{IntoResponse, Response},
};

use crate::{
    db::admin::{
        changes::{self, Action, NewChange},
        export::Sheet,
    },
    export,
    state::AppState,
    web::{
        error::AppError,
        page::{Page, render},
    },
};

#[derive(Template)]
#[template(path = "admin/export.html")]
struct ExportPage {
    page: Page,
    archive: String,
    json: &'static str,
    read_me: String,
    sheets: Vec<String>,
}

pub async fn show(State(state): State<AppState>, page: Page) -> Result<Response, AppError> {
    render(&ExportPage {
        archive: export::file_name(state.today()),
        json: export::json_file(),
        read_me: export::read_me_file(page.lang),
        sheets: Sheet::ALL
            .iter()
            .map(|sheet| export::sheet_file(page.lang, *sheet))
            .collect(),
        page,
    })
}

pub async fn download(State(state): State<AppState>, page: Page) -> Result<Response, AppError> {
    let archive = export::build(&state.db, page.lang, &state.now()).await?;
    let mut db = state.db.acquire().await?;
    let change = NewChange::new(Action::Exported, "export", "");
    changes::record(&mut db, page.user_id()?, &change).await?;
    let name = export::file_name(state.today());
    let headers = [
        (header::CONTENT_TYPE, "application/zip".to_owned()),
        (
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{name}\""),
        ),
        (header::CACHE_CONTROL, "no-store".to_owned()),
    ];
    Ok((headers, archive).into_response())
}
