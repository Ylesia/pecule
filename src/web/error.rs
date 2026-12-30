//! Errors, and the pages that show them. The visitor never sees the technical detail.

use askama::Template;
use axum::{
    extract::{Request, State},
    http::{HeaderValue, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};

use super::page::{Page, render};
use crate::{i18n::Lang, state::AppState};

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("not found")]
    NotFound,
    #[error("administrators only")]
    Forbidden,
    #[error("expired form")]
    ExpiredForm,
    #[error("{0}")]
    Status(StatusCode),
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

impl From<sqlx::Error> for AppError {
    fn from(error: sqlx::Error) -> Self {
        Self::Internal(error.into())
    }
}

impl From<tower_sessions::session::Error> for AppError {
    fn from(error: tower_sessions::session::Error) -> Self {
        Self::Internal(error.into())
    }
}

impl From<askama::Error> for AppError {
    fn from(error: askama::Error) -> Self {
        Self::Internal(error.into())
    }
}

/// Marks the answer to a forged or expired form, which has its own page.
#[derive(Clone)]
struct ExpiredForm;

impl IntoResponse for AppError {
    /// Only the status: the page is drawn by `with_page` or `plain_errors`.
    fn into_response(self) -> Response {
        match self {
            Self::NotFound => StatusCode::NOT_FOUND.into_response(),
            Self::Forbidden => StatusCode::FORBIDDEN.into_response(),
            Self::ExpiredForm => {
                let mut response = StatusCode::FORBIDDEN.into_response();
                response.extensions_mut().insert(ExpiredForm);
                response
            }
            Self::Status(status) => status.into_response(),
            Self::Internal(error) => {
                tracing::error!(error = format!("{error:#}"), "request failed");
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            }
        }
    }
}

/// Part of the language keys of the error: `error.<name>.title` and `error.<name>.text`.
fn error_name(status: StatusCode, expired_form: bool) -> &'static str {
    match status {
        _ if expired_form => "expired_form",
        StatusCode::FORBIDDEN => "forbidden",
        StatusCode::NOT_FOUND => "not_found",
        StatusCode::METHOD_NOT_ALLOWED => "method_not_allowed",
        StatusCode::PAYLOAD_TOO_LARGE => "too_large",
        status if status.is_server_error() => "internal",
        _ => "bad_request",
    }
}

#[derive(Template)]
#[template(path = "error.html")]
struct ErrorPage {
    page: Page,
    title: String,
    text: String,
}

/// Same information without menu nor settings, for when the rest does not work.
#[derive(Template)]
#[template(path = "error_plain.html")]
struct PlainErrorPage {
    lang: Lang,
    title: String,
    text: String,
}

fn needs_a_page(response: &Response) -> bool {
    let status = response.status();
    let is_page = response
        .headers()
        .get(header::CONTENT_TYPE)
        .is_some_and(|kind| kind.as_bytes().starts_with(b"text/html"));
    (status.is_client_error() || status.is_server_error()) && !is_page
}

/// Draws the error of a request that reached the pages, menu included.
pub fn with_page(page: &Page, response: Response) -> Response {
    // A server error may come from what the menu needs: leave it to the plain page.
    if !needs_a_page(&response) || response.status().is_server_error() {
        return response;
    }
    let name = error_name(
        response.status(),
        response.extensions().get::<ExpiredForm>().is_some(),
    );
    let error_page = ErrorPage {
        title: page.t(&format!("error.{name}.title")),
        text: page.t(&format!("error.{name}.text")),
        page: page.clone(),
    };
    replace_body(response, &error_page)
}

/// Last resort, outside everything that can fail.
pub async fn plain_errors(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let wants_page = !request.uri().path().starts_with("/health");
    let response = next.run(request).await;
    if !wants_page || !needs_a_page(&response) {
        return response;
    }
    let lang = state.last_lang();
    let name = error_name(response.status(), false);
    let error_page = PlainErrorPage {
        lang,
        title: lang.text(&format!("error.{name}.title")),
        text: lang.text(&format!("error.{name}.text")),
    };
    replace_body(response, &error_page)
}

/// Keeps the status and the headers of the first answer, such as `Allow`.
fn replace_body(response: Response, template: &impl Template) -> Response {
    let Ok(html) = render(template) else {
        return response;
    };
    let (mut parts, _) = response.into_parts();
    parts.headers.remove(header::CONTENT_LENGTH);
    parts.headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    Response::from_parts(parts, html.into_body())
}
