//! Second step of the login, for the accounts with a second factor: the code of the phone, or a
//! recovery code. Until it is right, the session gives access to nothing.

use std::net::SocketAddr;

use askama::Template;
use axum::{
    Form,
    extract::{ConnectInfo, Query, State},
    http::HeaderMap,
    response::{IntoResponse, Redirect, Response},
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use super::{
    error::AppError,
    login::{self, LOGIN, NextPage, SessionLogin, account_key, blocked, client_address, safe_next},
    page::{Page, render},
};
use crate::{
    db::{
        self,
        admin::logins::{self, LoginOutcome},
        login_attempts::{Attempt, Step},
        two_factor::Proof,
    },
    state::AppState,
    two_factor::{TotpSecret, clean, looks_like_totp, recovery_hash},
};

pub const LOGIN_CODE: &str = "/login/code";
const SESSION_KEY: &str = "login_waiting";
/// Then the password is asked again.
const LONGEST_WAIT_SECONDS: i64 = 600;

/// Whose password was right.
#[derive(Serialize, Deserialize)]
pub struct Waiting {
    pub login: SessionLogin,
    pub remember_me: bool,
    pub since: i64,
}

#[derive(Template)]
#[template(path = "login_code.html")]
struct CodePage {
    page: Page,
    next: String,
    /// Key of its text.
    problem: Option<&'static str>,
}

/// After a right password: another session, which only remembers whose it was.
pub async fn ask(
    session: &Session,
    login: SessionLogin,
    remember_me: bool,
    next: &str,
) -> Result<Response, AppError> {
    session.clear().await;
    session.cycle_id().await?;
    let waiting = Waiting {
        login,
        remember_me,
        since: Timestamp::now().as_second(),
    };
    session.insert(SESSION_KEY, waiting).await?;
    Ok(Redirect::to(&login::with_next(LOGIN_CODE, next)).into_response())
}

/// None when the password must be typed (again).
async fn waiting(state: &AppState, session: &Session) -> Result<Option<Waiting>, AppError> {
    let Some(waiting) = session.get::<Waiting>(SESSION_KEY).await? else {
        return Ok(None);
    };
    let age = Timestamp::now().as_second() - waiting.since;
    if !(0..=LONGEST_WAIT_SECONDS).contains(&age) {
        return Ok(None);
    }
    let login = &waiting.login;
    // Closed, or with another password since: the first step counts no longer.
    let user = db::users::for_session(&state.db, login.user_id, login.version).await?;
    Ok(user.map(|_| waiting))
}

pub async fn show(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Query(query): Query<NextPage>,
) -> Result<Response, AppError> {
    if waiting(&state, &session).await?.is_none() {
        return Ok(Redirect::to(LOGIN).into_response());
    }
    render(&CodePage {
        page,
        next: safe_next(&query.next).unwrap_or_default().to_owned(),
        problem: None,
    })
}

#[derive(Deserialize)]
pub struct CodeForm {
    #[serde(default)]
    code: String,
    #[serde(default)]
    next: String,
}

pub async fn submit(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Form(form): Form<CodeForm>,
) -> Result<Response, AppError> {
    let Some(waiting) = waiting(&state, &session).await? else {
        return Ok(Redirect::to(LOGIN).into_response());
    };
    let user_id = waiting.login.user_id;
    let username = db::users::username(&state.db, user_id).await?;
    let address = client_address(&state.config, peer.ip(), &headers).to_string();
    let next = safe_next(&form.next).unwrap_or_default().to_owned();
    let account = account_key(&state.config.secret_key, &username);
    let log = |outcome| logins::record(&state.db, &username, &address, outcome);

    let attempt = db::login_attempts::begin(&state.db, &account, &address, Step::Code).await?;
    if attempt == Attempt::Allowed && is_right(&state, user_id, &form.code).await? {
        db::login_attempts::forgive(&state.db, &account, &address).await?;
        log(LoginOutcome::Accepted).await?;
        tracing::info!(address, "login with a code");
        return login::open_session(&state, &session, waiting.login, waiting.remember_me, &next)
            .await;
    }
    let is_blocked = attempt == Attempt::Blocked;
    log(if is_blocked {
        LoginOutcome::Blocked
    } else {
        LoginOutcome::WrongCode
    })
    .await?;
    // Somebody knows the password: worth more attention than a wrong password.
    tracing::warn!(
        address,
        blocked = is_blocked,
        "code refused after a right password"
    );
    let response = render(&CodePage {
        page,
        next,
        problem: Some(if is_blocked {
            "login.blocked"
        } else {
            "login.wrong_code"
        }),
    })?;
    Ok(if is_blocked {
        blocked(response)
    } else {
        response
    })
}

/// A right code is spent: it does not work a second time.
async fn is_right(state: &AppState, user_id: i64, typed: &str) -> Result<bool, AppError> {
    let typed = clean(typed);
    let proof = if looks_like_totp(&typed) {
        let Some(salt) = db::two_factor::salt(&state.db, user_id).await? else {
            return Ok(false);
        };
        let secret = TotpSecret::new(&state.config.secret_key, user_id, &salt);
        let Some(step) = secret.matching_step(&typed, Timestamp::now()) else {
            return Ok(false);
        };
        Proof::Step(step)
    } else {
        Proof::Recovery(recovery_hash(&typed))
    };
    Ok(db::two_factor::spend(&state.db, user_id, proof).await?)
}
