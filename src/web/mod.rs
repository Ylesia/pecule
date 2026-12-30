//! Web pages. `gate` decides who may open what; the handlers only do their own work.

mod account;
pub(crate) mod admin;
mod assets;
pub(crate) mod budget;
mod csrf;
pub(crate) mod error;
mod flash;
pub(crate) mod form;
mod gate;
mod headers;
mod health;
mod home;
mod icons;
pub(crate) mod income_tax;
pub(crate) mod loan;
mod login;
mod login_code;
pub(crate) mod page;
pub(crate) mod rental;
mod routes;
mod setup;
pub(crate) mod simulator;
pub(crate) mod wealth;

use std::{collections::HashMap, sync::Arc, time::Duration};

use axum::{Router, extract::Request, http::StatusCode, middleware::from_fn_with_state};
use tower_http::{catch_panic::CatchPanicLayer, timeout::TimeoutLayer, trace::TraceLayer};
use tower_sessions::{Expiry, SessionManagerLayer, cookie::SameSite};
use tower_sessions_sqlx_store::PostgresStore;

pub use error::AppError;
pub use login::account_key;
pub use routes::{RouteInfo, RouteSet};
pub use setup::setup_code;

use crate::state::AppState;

/// Addresses open without login. Every other one needs an account, even if nobody thought of it.
pub const PUBLIC_ROUTES: &[&str] = &[
    "/health",
    "/favicon.ico",
    "/manifest.webmanifest",
    "/static/{version}/{*path}",
    "/login",
    "/login/code",
    "/setup",
];

const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Every page of the application.
pub fn all_routes() -> RouteSet {
    RouteSet::plain()
        .get("/health", health::show)
        .get("/favicon.ico", assets::favicon)
        .get("/manifest.webmanifest", assets::manifest)
        .get("/static/{version}/{*path}", assets::file)
        .merge(
            RouteSet::pages()
                .get("/", home::show)
                .get("/login", login::show)
                .post("/login", login::submit)
                .get(login_code::LOGIN_CODE, login_code::show)
                .post(login_code::LOGIN_CODE, login_code::submit)
                .post("/logout", login::logout)
                .get(account::ACCOUNT, account::show)
                .post(account::START, account::start)
                .post(account::CONFIRM, account::confirm)
                .post(account::RECOVERY_CODES, account::renew_codes)
                .post(account::STOP, account::stop)
                .get("/icons/{hash}", icons::logo)
                .get("/setup", setup::show)
                .post("/setup", setup::submit),
        )
        .merge(admin::routes())
        .merge(wealth::routes())
        .merge(budget::routes())
        .merge(rental::routes())
        .merge(income_tax::routes())
        .merge(loan::routes())
}

/// The complete application. `routes` is a parameter so that tests can add their own.
pub fn app(state: AppState, routes: RouteSet) -> anyhow::Result<Router> {
    let (router, infos) = routes.into_parts();
    let infos: HashMap<_, _> = infos.into_iter().map(|info| (info.path, info)).collect();
    let gate_state = gate::GateState {
        app: state.clone(),
        routes: Arc::new(infos),
    };
    let sessions = SessionManagerLayer::new(session_store(&state)?)
        .with_name(login::session_cookie_name(&state.config))
        .with_secure(state.config.secure_cookies)
        .with_http_only(true)
        .with_same_site(SameSite::Lax)
        .with_expiry(Expiry::OnSessionEnd);

    // The last layer sees the request first.
    Ok(router
        .fallback(|| async { error::AppError::NotFound })
        .layer(from_fn_with_state(gate_state, gate::gate))
        .layer(sessions)
        .layer(from_fn_with_state(state.clone(), headers::check_address))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::SERVICE_UNAVAILABLE,
            REQUEST_TIMEOUT,
        ))
        .layer(CatchPanicLayer::new())
        .layer(from_fn_with_state(state.clone(), error::plain_errors))
        .layer(from_fn_with_state(state.clone(), headers::security_headers))
        .layer(TraceLayer::new_for_http().make_span_with(|request: &Request| {
            // Without the query string: it can hold amounts or names.
            tracing::info_span!("request", method = %request.method(), path = request.uri().path())
        }))
        .with_state(state))
}

pub fn session_store(state: &AppState) -> anyhow::Result<PostgresStore> {
    PostgresStore::new(state.db.clone())
        .with_schema_name("public")
        .and_then(|store| store.with_table_name("sessions"))
        .map_err(anyhow::Error::msg)
}
