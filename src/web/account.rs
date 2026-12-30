//! "Login security": each user switches the second factor of their own account on and off.

use std::net::SocketAddr;

use askama::Template;
use axum::{
    Form,
    extract::{ConnectInfo, State},
    http::HeaderMap,
    response::Response,
};
use jiff::Timestamp;
use serde::Deserialize;
use tower_sessions::Session;

use super::{
    error::AppError,
    flash::{self, Message},
    login::{self, SESSION_KEY, SessionLogin, account_key, client_address},
    page::{Page, go_to, render},
};
use crate::{
    db::{
        self,
        login_attempts::{Attempt, Step},
        two_factor::Enabled,
    },
    state::AppState,
    two_factor::{self, Qr, TotpSecret, clean, new_recovery_codes, recovery_hash},
};

pub const ACCOUNT: &str = "/account";
pub const START: &str = "/account/two-factor/start";
pub const CONFIRM: &str = "/account/two-factor/confirm";
pub const RECOVERY_CODES: &str = "/account/two-factor/recovery-codes";
pub const STOP: &str = "/account/two-factor/stop";

/// What the phone must know, until a first code proves that it does.
struct Setup {
    qr: Qr,
    /// In groups of four characters, to type by hand.
    secret: String,
    address: String,
}

#[derive(Template)]
#[template(path = "account.html")]
struct AccountPage {
    page: Page,
    username: String,
    enabled: Option<Enabled>,
    setup: Option<Setup>,
}

#[derive(Template)]
#[template(path = "recovery_codes.html")]
struct CodesPage {
    page: Page,
    codes: Vec<String>,
    is_new_factor: bool,
}

pub async fn show(State(state): State<AppState>, page: Page) -> Result<Response, AppError> {
    let user_id = page.user_id()?;
    let username = db::users::username(&state.db, user_id).await?;
    let enabled = db::two_factor::enabled(&state.db, user_id).await?;
    let salt = db::two_factor::waiting_salt(&state.db, user_id).await?;
    let setup = salt
        .map(|salt| {
            let secret = TotpSecret::new(&state.config.secret_key, user_id, &salt);
            let address = secret.address(&username);
            let letters: Vec<char> = secret.to_base32().chars().collect();
            let groups: Vec<String> = letters
                .chunks(4)
                .map(|four| four.iter().collect())
                .collect();
            anyhow::Ok(Setup {
                qr: two_factor::qr(&address)?,
                secret: groups.join(" "),
                address,
            })
        })
        .transpose()?;
    render(&AccountPage {
        page,
        username,
        enabled,
        setup,
    })
}

#[derive(Deserialize)]
pub struct PasswordForm {
    #[serde(default)]
    password: String,
}

/// The password again: a screen left open must not be enough to change how the account is
/// protected. Counted like a login. False when a message says why.
async fn password_is_right(
    state: &AppState,
    session: &Session,
    page: &Page,
    (peer, headers): (SocketAddr, &HeaderMap),
    password: String,
) -> Result<bool, AppError> {
    let username = db::users::username(&state.db, page.user_id()?).await?;
    let account = account_key(&state.config.secret_key, &username);
    let address = client_address(&state.config, peer.ip(), headers).to_string();
    let attempt = db::login_attempts::begin(&state.db, &account, &address, Step::Password).await?;
    let problem = if attempt == Attempt::Blocked {
        "login.blocked"
    } else if login::check_password(state, &username, password)
        .await?
        .is_some()
    {
        db::login_attempts::forgive(&state.db, &account, &address).await?;
        return Ok(true);
    } else {
        "login_security.wrong_password"
    };
    tracing::warn!(address, "password refused on the page of the account");
    flash::add(session, Message::error(page.t(problem))).await?;
    Ok(false)
}

pub async fn start(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Form(form): Form<PasswordForm>,
) -> Result<Response, AppError> {
    if password_is_right(&state, &session, &page, (peer, &headers), form.password).await? {
        let salt = rand::random::<[u8; 16]>();
        db::two_factor::start(&state.db, page.user_id()?, &salt).await?;
    }
    Ok(go_to(ACCOUNT))
}

#[derive(Deserialize)]
pub struct CodeForm {
    #[serde(default)]
    code: String,
}

pub async fn confirm(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    Form(form): Form<CodeForm>,
) -> Result<Response, AppError> {
    let user_id = page.user_id()?;
    let Some(salt) = db::two_factor::waiting_salt(&state.db, user_id).await? else {
        flash::add(&session, Message::error(page.t("login_security.too_late"))).await?;
        return Ok(go_to(ACCOUNT));
    };
    let secret = TotpSecret::new(&state.config.secret_key, user_id, &salt);
    let Some(step) = secret.matching_step(&clean(&form.code), Timestamp::now()) else {
        flash::add(
            &session,
            Message::error(page.t("login_security.wrong_code")),
        )
        .await?;
        return Ok(go_to(ACCOUNT));
    };
    let (codes, hashes) = new_codes();
    let version = db::two_factor::confirm(&state.db, user_id, &salt, step, &hashes).await?;
    let Some(version) = version else {
        return Ok(go_to(ACCOUNT));
    };
    // The other sessions of the account end; this one goes on.
    session
        .insert(SESSION_KEY, SessionLogin { user_id, version })
        .await?;
    tracing::info!("second factor switched on");
    render(&CodesPage {
        page,
        codes,
        is_new_factor: true,
    })
}

fn new_codes() -> (Vec<String>, Vec<Vec<u8>>) {
    let codes = new_recovery_codes();
    let hashes = codes.iter().map(|code| recovery_hash(code)).collect();
    (codes, hashes)
}

pub async fn renew_codes(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Form(form): Form<PasswordForm>,
) -> Result<Response, AppError> {
    if password_is_right(&state, &session, &page, (peer, &headers), form.password).await? {
        let (codes, hashes) = new_codes();
        if db::two_factor::renew_recovery_codes(&state.db, page.user_id()?, &hashes).await? {
            return render(&CodesPage {
                page,
                codes,
                is_new_factor: false,
            });
        }
    }
    Ok(go_to(ACCOUNT))
}

pub async fn stop(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Form(form): Form<PasswordForm>,
) -> Result<Response, AppError> {
    if password_is_right(&state, &session, &page, (peer, &headers), form.password).await? {
        let mut db = state.db.acquire().await?;
        if db::two_factor::remove(&mut db, page.user_id()?).await? {
            tracing::info!("second factor switched off");
            flash::add(&session, Message::success(page.t("login_security.stopped"))).await?;
        }
    }
    Ok(go_to(ACCOUNT))
}
