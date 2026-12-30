use std::net::{IpAddr, SocketAddr};

use askama::Template;
use axum::{
    Form,
    extract::{ConnectInfo, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, Uri, header},
    response::{IntoResponse, Redirect, Response},
};
use serde::{Deserialize, Serialize};
use tower_sessions::{Expiry, Session, cookie::time::Duration};

use super::{
    error::AppError,
    login_code,
    page::{Page, render},
};
use crate::{
    auth::{MAX_PASSWORD_BYTES, MAX_USERNAME_CHARS},
    config::{Config, SecretKey},
    db::{
        self,
        admin::logins::{self, LoginOutcome},
        login_attempts::{Attempt, Step},
    },
    state::AppState,
};

pub const LOGIN: &str = "/login";
pub const SESSION_KEY: &str = "login";
const REMEMBER_ME: Duration = Duration::days(30);

/// Who a session belongs to. Written at the end of a login only.
#[derive(Serialize, Deserialize)]
pub struct SessionLogin {
    pub user_id: i64,
    pub version: i32,
}

pub fn session_cookie_name(config: &Config) -> &'static str {
    if config.secure_cookies {
        "__Host-pecule_session"
    } else {
        "pecule_session"
    }
}

#[derive(Template)]
#[template(path = "login.html")]
struct LoginPage {
    page: Page,
    username: String,
    remember_me: bool,
    next: String,
    problem: Option<Problem>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Problem {
    WrongPassword,
    Blocked,
}

impl Problem {
    const fn key(self) -> &'static str {
        match self {
            Self::WrongPassword => "login.wrong",
            Self::Blocked => "login.blocked",
        }
    }
}

#[derive(Deserialize)]
pub struct NextPage {
    #[serde(default)]
    pub next: String,
}

pub async fn show(page: Page, Query(query): Query<NextPage>) -> Result<Response, AppError> {
    if page.user.is_some() {
        return Ok(Redirect::to("/").into_response());
    }
    render(&LoginPage {
        page,
        username: String::new(),
        remember_me: false,
        next: safe_next(&query.next).unwrap_or_default().to_owned(),
        problem: None,
    })
}

#[derive(Deserialize)]
pub struct LoginForm {
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    remember_me: Option<String>,
    #[serde(default)]
    next: String,
}

pub async fn submit(
    State(state): State<AppState>,
    page: Page,
    session: Session,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Form(form): Form<LoginForm>,
) -> Result<Response, AppError> {
    let address = client_address(&state.config, peer.ip(), &headers).to_string();
    let username = form.username.trim();
    let next = safe_next(&form.next).unwrap_or_default().to_owned();
    let account = account_key(&state.config.secret_key, username);

    let log = |outcome| logins::record(&state.db, username, &address, outcome);
    let problem = if db::login_attempts::begin(&state.db, &account, &address, Step::Password)
        .await?
        == Attempt::Blocked
    {
        Problem::Blocked
    } else if let Some(right) = check_password(&state, username, form.password).await? {
        let remember_me = form.remember_me.is_some();
        if right.has_two_factor {
            // The attempt still counts as a failure: only the code completes the login.
            return login_code::ask(&session, right.login, remember_me, &next).await;
        }
        db::login_attempts::forgive(&state.db, &account, &address).await?;
        log(LoginOutcome::Accepted).await?;
        tracing::info!(address, "login");
        return open_session(&state, &session, right.login, remember_me, &next).await;
    } else {
        Problem::WrongPassword
    };
    log(match problem {
        Problem::WrongPassword => LoginOutcome::Wrong,
        Problem::Blocked => LoginOutcome::Blocked,
    })
    .await?;
    tracing::warn!(
        address,
        blocked = problem == Problem::Blocked,
        "login refused"
    );
    let response = render(&LoginPage {
        page,
        username: username.chars().take(MAX_USERNAME_CHARS).collect(),
        remember_me: form.remember_me.is_some(),
        next,
        problem: Some(problem),
    })?;
    Ok(if problem == Problem::Blocked {
        blocked(response)
    } else {
        response
    })
}

/// The answer to somebody who tried too often.
pub fn blocked(mut response: Response) -> Response {
    *response.status_mut() = StatusCode::TOO_MANY_REQUESTS;
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from_static("900"));
    response
}

/// End of a complete login.
pub async fn open_session(
    state: &AppState,
    session: &Session,
    login: SessionLogin,
    remember_me: bool,
    next: &str,
) -> Result<Response, AppError> {
    db::users::record_login(&state.db, login.user_id).await?;
    // New identifier: one known by somebody before the login is worth nothing after it.
    session.clear().await;
    session.cycle_id().await?;
    session.insert(SESSION_KEY, login).await?;
    if remember_me {
        session.set_expiry(Some(Expiry::OnInactivity(REMEMBER_ME)));
    }
    Ok(Redirect::to(if next.is_empty() { "/" } else { next }).into_response())
}

/// An account whose password is right.
pub struct RightPassword {
    pub login: SessionLogin,
    pub has_two_factor: bool,
}

pub async fn check_password(
    state: &AppState,
    username: &str,
    password: String,
) -> Result<Option<RightPassword>, AppError> {
    if password.len() > MAX_PASSWORD_BYTES || username.chars().count() > MAX_USERNAME_CHARS {
        return Ok(None);
    }
    let known = db::users::credentials(&state.db, username).await?;
    let right = known.as_ref().map(|user| RightPassword {
        login: SessionLogin {
            user_id: user.id,
            version: user.session_version,
        },
        has_two_factor: user.has_two_factor,
    });
    let is_right = state
        .passwords
        .verify(password, known.map(|user| user.password_hash))
        .await?;
    Ok(right.filter(|_| is_right))
}

pub async fn logout(State(state): State<AppState>, session: Session) -> Result<Response, AppError> {
    session.flush().await?;
    let mut response = Redirect::to(LOGIN).into_response();
    // The library removes the cookie without "Secure", which browsers ignore for a __Host- name.
    let secure = if state.config.secure_cookies {
        "; Secure"
    } else {
        ""
    };
    let cookie = format!(
        "{}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0{secure}",
        session_cookie_name(&state.config)
    );
    if let Ok(value) = HeaderValue::from_str(&cookie) {
        response.headers_mut().append(header::SET_COOKIE, value);
    }
    Ok(response)
}

/// The user name as counted by the login limits.
pub fn account_key(secret_key: &SecretKey, username: &str) -> String {
    secret_key.sign("login-account", &[&username.trim().to_lowercase()])
}

/// Login page that comes back to `uri` afterwards.
pub fn address_with_next(uri: &Uri) -> String {
    let here = uri.path_and_query().map_or("/", |path| path.as_str());
    with_next(LOGIN, if here == "/" { "" } else { here })
}

/// `step` of the login, which remembers the page asked first.
pub fn with_next(step: &str, next: &str) -> String {
    let Some(next) = safe_next(next) else {
        return step.to_owned();
    };
    let encoded: String = next
        .bytes()
        .map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' => {
                char::from(byte).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect();
    format!("{step}?next={encoded}")
}

/// Only a page of this site: "//evil.example" and "/\evil.example" lead elsewhere.
pub fn safe_next(next: &str) -> Option<&str> {
    let is_local = next.starts_with('/')
        && !next.starts_with("//")
        && !next.contains('\\')
        && next.bytes().all(|byte| byte.is_ascii_graphic());
    is_local.then_some(next)
}

/// Address of the visitor. `X-Forwarded-For` counts only when a listed proxy sent the request,
/// and is read from the end: the start is written by the visitor.
pub fn client_address(config: &Config, peer: IpAddr, headers: &HeaderMap) -> IpAddr {
    let mut address = peer.to_canonical();
    let forwarded: Vec<&str> = headers
        .get_all("x-forwarded-for")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .collect();
    for hop in forwarded.into_iter().rev() {
        if !config.is_trusted_proxy(address) {
            break;
        }
        let Ok(previous) = hop.trim().parse::<IpAddr>() else {
            break;
        };
        address = previous.to_canonical();
    }
    address
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_stays_on_this_site() {
        assert_eq!(safe_next("/budget?month=2"), Some("/budget?month=2"));
        for wrong in ["", "budget", "//evil.example", "/\\evil.example", "/a\r\nb"] {
            assert_eq!(safe_next(wrong), None, "{wrong:?}");
        }
        assert_eq!(safe_next("https://evil.example"), None);
    }

    #[test]
    fn the_page_asked_for_is_kept() {
        let uri = Uri::from_static("/budget?a=1&b=2");
        assert_eq!(
            address_with_next(&uri),
            "/login?next=/budget%3Fa%3D1%26b%3D2"
        );
        assert_eq!(address_with_next(&Uri::from_static("/")), "/login");
    }

    #[test]
    fn a_forwarded_address_counts_only_from_a_listed_proxy() {
        let config = Config::from_lookup(|name| match name {
            "PECULE_ENV" => Some("dev".to_owned()),
            "PECULE_SECRET_KEY" => Some("test".to_owned()),
            "PECULE_TRUSTED_PROXIES" => Some("203.0.113.1".to_owned()),
            _ => None,
        })
        .unwrap();
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-forwarded-for",
            HeaderValue::from_static("192.0.2.66, 198.51.100.5"),
        );
        let address =
            |peer: &str| client_address(&config, peer.parse().unwrap(), &headers).to_string();
        // The visitor wrote 192.0.2.66 itself; the proxy added what it really saw.
        assert_eq!(address("203.0.113.1"), "198.51.100.5");
        assert_eq!(address("198.51.100.77"), "198.51.100.77");
    }
}
