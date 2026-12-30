//! The one place where access is decided, in this order: first setup, module switched off,
//! login, administrator, forged form. It also draws the error pages, which need the menu.

use std::{collections::HashMap, sync::Arc};

use axum::{
    extract::{MatchedPath, Request, State},
    http::{Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Redirect, Response},
};
use tower_sessions::Session;

use super::{
    PUBLIC_ROUTES, csrf, error, error::AppError, flash, login, page::Page, routes::RouteInfo,
};
use crate::{
    db::{self, users::CurrentUser},
    state::AppState,
};

const SETUP: &str = "/setup";

#[derive(Clone)]
pub struct GateState {
    pub app: AppState,
    pub routes: Arc<HashMap<&'static str, RouteInfo>>,
}

pub async fn gate(
    State(state): State<GateState>,
    session: Session,
    request: Request,
    next: Next,
) -> Response {
    let route = request
        .extensions()
        .get::<MatchedPath>()
        .and_then(|path| state.routes.get(path.as_str()))
        .cloned();
    if route.as_ref().is_some_and(|route| route.plain) {
        return next.run(request).await;
    }
    let csrf = csrf::Csrf::read(&state.app.config, request.headers());
    let path = request.uri().path().to_owned();
    let mut page = match open_page(&state.app, &session, path, &csrf, route.as_ref()).await {
        Ok(page) => page,
        Err(error) => return error.into_response(),
    };
    // A part of a page, asked by HTMX, does not show them.
    if request.method() == Method::GET && !request.headers().contains_key("hx-request") {
        if page.is_admin() && state.app.config.agent_db_password.is_some() {
            page.waiting_proposals = match db::agent::waiting_count(&state.app.db).await {
                Ok(count) => Some(count),
                Err(error) => return AppError::from(error).into_response(),
            };
        }
        page.messages = match flash::take(&session).await {
            Ok(messages) => messages,
            Err(error) => return error.into_response(),
        };
    }
    let response = match check(&state.app, &page, &csrf, route.as_ref(), request).await {
        Ok(mut request) => {
            request.extensions_mut().insert(page.clone());
            next.run(request).await
        }
        Err(refusal) => refusal,
    };
    let mut response = error::with_page(&page, response);
    csrf.set_cookie(&state.app.config, &mut response);
    response
}

async fn open_page(
    app: &AppState,
    session: &Session,
    path: String,
    csrf: &csrf::Csrf,
    route: Option<&RouteInfo>,
) -> Result<Page, AppError> {
    let settings = db::settings::load(&app.db).await?;
    app.remember_lang(settings.lang);
    let user = session_user(app, session).await?;
    Ok(Page {
        lang: settings.lang,
        modules: settings.modules,
        setup_done: settings.setup_done,
        user,
        section: route.and_then(|route| route.module),
        // Bound to the session: a token does not survive a login or a logout.
        csrf_token: csrf.token(&app.config, session.id()),
        path,
        now: app.now(),
        messages: Vec::new(),
        waiting_proposals: None,
    })
}

async fn session_user(app: &AppState, session: &Session) -> Result<Option<CurrentUser>, AppError> {
    let Some(login) = session
        .get::<login::SessionLogin>(login::SESSION_KEY)
        .await?
    else {
        return Ok(None);
    };
    Ok(db::users::for_session(&app.db, login.user_id, login.version).await?)
}

/// Gives the request back when it may go on, or else the answer to send.
async fn check(
    app: &AppState,
    page: &Page,
    csrf: &csrf::Csrf,
    route: Option<&RouteInfo>,
    request: Request,
) -> Result<Request, Response> {
    let is_setup = request.uri().path() == SETUP;
    if !page.setup_done && !is_setup {
        return Err(Redirect::to(SETUP).into_response());
    }
    // Unknown address, module switched off, or setup already done: nothing here, for anybody.
    let Some(route) = route else {
        return Err(AppError::NotFound.into_response());
    };
    let module_is_off = route
        .module
        .is_some_and(|module| !page.modules.is_enabled(module));
    if module_is_off || (page.setup_done && is_setup) {
        return Err(AppError::NotFound.into_response());
    }
    if !PUBLIC_ROUTES.contains(&route.path) {
        let Some(user) = &page.user else {
            return Err(to_login(&request));
        };
        if route.admin_only && !user.is_admin {
            return Err(AppError::Forbidden.into_response());
        }
    }
    if request.method().is_safe() {
        return Ok(request);
    }
    csrf.check(&app.config, &page.csrf_token, request)
        .await
        .map_err(IntoResponse::into_response)
}

fn to_login(request: &Request) -> Response {
    let target = if request.method() == Method::GET {
        login::address_with_next(request.uri())
    } else {
        login::LOGIN.to_owned()
    };
    // HTMX would put the login page inside the current one: this header changes the whole page.
    if request.headers().contains_key("hx-request") {
        let to_login = [("hx-redirect", login::LOGIN)];
        return (StatusCode::NO_CONTENT, to_login).into_response();
    }
    Redirect::to(&target).into_response()
}
