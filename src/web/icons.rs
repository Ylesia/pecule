//! Small drawings of the buttons, whose text carries the name of the action, and icons of the
//! accounts, assets and subscriptions.

use askama::filters::{Html, Safe, escape};
use axum::{
    extract::{Path, State},
    http::header,
    response::{IntoResponse, Response},
};

use super::{
    error::AppError,
    page::{Page, Plain},
};
use crate::{
    db,
    domain::icons::{Drawing, Icon, Pictogram},
    state::AppState,
};

fn path(name: &str) -> &'static str {
    match name {
        "edit" => {
            r#"<path d="M4 20l1-4.5L16.5 4a2.1 2.1 0 0 1 3 0l.5.5a2.1 2.1 0 0 1 0 3L8.5 19z"/>"#
        }
        "delete" => r#"<path d="M4 7h16M9 7V4h6v3M6.5 7l1 13h9l1-13M10 11v5M14 11v5"/>"#,
        "back" => r#"<path d="M15 5l-7 7 7 7"/>"#,
        "next" => r#"<path d="M9 5l7 7-7 7"/>"#,
        "shown" => {
            r#"<path d="M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7S2 12 2 12z"/><circle cx="12" cy="12" r="3"/>"#
        }
        "hidden" => {
            r#"<path d="M4 4l16 16M10 5.2A10 10 0 0 1 12 5c6.4 0 10 7 10 7a18 18 0 0 1-3 3.7M6.5 6.6A17 17 0 0 0 2 12s3.6 7 10 7a9.7 9.7 0 0 0 4.5-1.1M10 10a3 3 0 0 0 4.1 4.1"/>"#
        }
        "refresh" => r#"<path d="M20 11a8 8 0 1 0-.7 4.5M20 4v7h-7"/>"#,
        "plus" => r#"<path d="M12 5v14M5 12h14"/>"#,
        "close" => r#"<path d="M6 6l12 12M18 6L6 18"/>"#,
        "info" => r#"<circle cx="12" cy="12" r="10"/><path d="M12 16v-4"/><path d="M12 8h.01"/>"#,
        // A chevron, for what opens and closes.
        _ => r#"<path d="M6 9l6 6 6-6"/>"#,
    }
}

pub fn icon(name: &str) -> Safe<String> {
    Safe(format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false">{}</svg>"#,
        path(name)
    ))
}

const fn pictogram_file(pictogram: Pictogram) -> &'static str {
    match pictogram {
        Pictogram::Stock => include_str!("../../static/pictograms/stock.svg"),
        Pictogram::Etf => include_str!("../../static/pictograms/etf.svg"),
        Pictogram::Crypto => include_str!("../../static/pictograms/crypto.svg"),
        Pictogram::Fund => include_str!("../../static/pictograms/fund.svg"),
        Pictogram::Bond => include_str!("../../static/pictograms/bond.svg"),
        Pictogram::SavingsBook => include_str!("../../static/pictograms/savings_book.svg"),
        Pictogram::EuroFund => include_str!("../../static/pictograms/euro_fund.svg"),
        Pictogram::RealEstate => include_str!("../../static/pictograms/real_estate.svg"),
        Pictogram::EmployeeSavings => {
            include_str!("../../static/pictograms/employee_savings.svg")
        }
        Pictogram::Other => include_str!("../../static/pictograms/other.svg"),
    }
}

/// One of our own files, not something typed.
pub fn pictogram(pictogram: Pictogram) -> Safe<&'static str> {
    Safe(pictogram_file(pictogram))
}

impl Page {
    /// Icon of an account, an asset or a subscription, in a square of `size` pixels. The name
    /// next to it says what it is.
    pub fn item_icon(&self, icon: &Icon, name: &str, size: impl Plain<usize>) -> Safe<String> {
        let drawing = match icon.drawing(name) {
            Drawing::Pictogram(pictogram) => pictogram_file(pictogram).to_owned(),
            // The hash has hexadecimal digits only.
            Drawing::Logo(hash) => format!(r#"<img src="/icons/{hash}" alt="">"#),
            Drawing::Letter(letter) => {
                escape(&letter, Html).map_or_else(|_| String::new(), |letter| letter.to_string())
            }
        };
        Safe(format!(
            r#"<span class="item-icon icon-{}" aria-hidden="true">{drawing}</span>"#,
            size.plain()
        ))
    }
}

/// A logo sent by an administrator. Its address is the hash of its content: it never changes.
pub async fn logo(
    State(state): State<AppState>,
    Path(hash): Path<String>,
) -> Result<Response, AppError> {
    let content = db::admin::icons::logo(&state.db, &hash).await?;
    let content = content.ok_or(AppError::NotFound)?;
    let headers = [
        (header::CONTENT_TYPE, "image/png"),
        // For the browser of this person only: the page needs a login.
        (
            header::CACHE_CONTROL,
            "private, max-age=31536000, immutable",
        ),
    ];
    Ok((headers, content).into_response())
}
