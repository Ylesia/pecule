//! Button that asks the sources for new prices at once.

use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use tower_sessions::Session;

use crate::{
    domain::wealth::kinds::StartedBy,
    i18n::Lang,
    prices::{
        Problem,
        update::{self, BUTTON_CATEGORIES, Outcome, Report},
    },
    state::AppState,
    web::{
        error::AppError,
        flash::{self, Message},
        page::{Page, go_to, is_htmx},
    },
};

/// Failures written in the message. The log of the updates has all of them.
const SHOWN_FAILURES: usize = 3;

pub async fn submit(
    State(state): State<AppState>,
    page: Page,
    headers: HeaderMap,
    session: Session,
) -> Result<Response, AppError> {
    let wait = update::button_wait(&state).await?;
    let message = if wait > 0 {
        Message::error(page.with("wealth.refresh.wait", "seconds", wait.to_string()))
    } else {
        // Apart: when the browser gives up, the update still ends and is logged.
        let work = tokio::spawn(async move {
            let mut reports = Vec::new();
            for category in BUTTON_CATEGORIES {
                reports.push(update::update(&state, category, StartedBy::Button, false).await);
            }
            reports
        });
        summary(page.lang, &work.await.map_err(anyhow::Error::from)?)
    };
    flash::add(&session, message).await?;
    Ok(if is_htmx(&headers) {
        // The whole page again: every total can have changed.
        (StatusCode::NO_CONTENT, [("hx-refresh", "true")]).into_response()
    } else {
        go_to("/wealth")
    })
}

fn summary(lang: Lang, reports: &[Report]) -> Message {
    let updated: i32 = reports.iter().map(|report| report.counts().updated).sum();
    let lines = || reports.iter().flat_map(|report| &report.lines);
    let failures: Vec<_> = lines()
        .filter_map(|line| match &line.outcome {
            Outcome::Failed(problem) => Some((line.name.as_str(), problem.text(lang))),
            _ => None,
        })
        .collect();
    let count = updated.to_string();
    let mut text = if failures.is_empty() {
        lang.text_with("wealth.refresh.done", &[("count", &count)])
    } else {
        let mut shown: Vec<_> = failures
            .iter()
            .take(SHOWN_FAILURES)
            .map(|(name, reason)| match *name {
                "" => reason.clone(),
                name => lang.text_with(
                    "wealth.refresh.failed",
                    &[("name", name), ("reason", reason)],
                ),
            })
            .collect();
        if failures.len() > SHOWN_FAILURES {
            shown.push("\u{2026}".to_owned());
        }
        let errors = failures.len().to_string();
        let done = lang.text_with(
            "wealth.refresh.done_with_errors",
            &[("count", &count), ("errors", &errors)],
        );
        let separator = lang.text("wealth.refresh.separator");
        format!("{done} {}", shown.join(&separator))
    };
    for (off, key) in [
        (Problem::MissingKey, "wealth.refresh.crypto_off"),
        (Problem::YahooOff, "wealth.refresh.stocks_off"),
    ] {
        if lines().any(|line| line.outcome == Outcome::Skipped(off.clone())) {
            text.push(' ');
            text.push_str(&lang.text_with(key, &[("reason", &off.text(lang))]));
        }
    }
    if failures.is_empty() {
        Message::success(text)
    } else {
        Message::error(text)
    }
}
