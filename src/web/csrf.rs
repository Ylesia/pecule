//! Protection against forms sent from another site: the origin given by the browser, and a
//! token in the form, signed with the secret key and bound to a cookie and to the session.

use axum::{
    Form,
    body::{Body, Bytes},
    extract::{FromRequest, Multipart, Request},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::Response,
};
use serde::Deserialize;
use subtle::ConstantTimeEq;
use tower_sessions::session::Id;

use super::error::AppError;
use crate::config::{Config, hex};

pub const HEADER: &str = "x-csrf-token";
/// Type of a form with a file.
pub const MULTIPART: &str = "multipart/form-data";
/// Largest form read here, the picture of an icon included.
const MAX_FORM_BYTES: usize = 1024 * 1024;

pub struct Csrf {
    seed: String,
    is_new: bool,
}

#[derive(Deserialize)]
struct TokenField {
    #[serde(default)]
    csrf_token: String,
}

fn cookie_name(config: &Config) -> &'static str {
    // Browsers accept the __Host- prefix only from this exact host, over HTTPS.
    if config.secure_cookies {
        "__Host-pecule_csrf"
    } else {
        "pecule_csrf"
    }
}

impl Csrf {
    pub fn read(config: &Config, headers: &HeaderMap) -> Self {
        let name = cookie_name(config);
        let known = headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .flat_map(|value| value.split(';'))
            .filter_map(|pair| pair.trim().split_once('='))
            .find(|(key, value)| {
                *key == name && value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
            })
            .map(|(_, value)| value.to_owned());
        Self {
            is_new: known.is_none(),
            seed: known.unwrap_or_else(|| hex(&rand::random::<[u8; 32]>())),
        }
    }

    pub fn token(&self, config: &Config, session: Option<Id>) -> String {
        let session = session.map(|id| id.to_string()).unwrap_or_default();
        config.secret_key.sign("csrf", &[&self.seed, &session])
    }

    pub fn set_cookie(&self, config: &Config, response: &mut Response) {
        if !self.is_new {
            return;
        }
        let secure = if config.secure_cookies {
            "; Secure"
        } else {
            ""
        };
        let cookie = format!(
            "{}={}; Path=/; HttpOnly; SameSite=Lax{secure}",
            cookie_name(config),
            self.seed
        );
        if let Ok(value) = HeaderValue::from_str(&cookie) {
            response.headers_mut().append(header::SET_COOKIE, value);
        }
    }

    /// Gives the request back, body included, when it really comes from a page of this site.
    pub async fn check(
        &self,
        config: &Config,
        expected: &str,
        request: Request,
    ) -> Result<Request, AppError> {
        if !same_origin(request.headers()) {
            tracing::warn!("form refused: sent from another site");
            return Err(AppError::ExpiredForm);
        }
        let (request, token) = read_token(request).await?;
        if self.is_new || !bool::from(token.as_bytes().ct_eq(expected.as_bytes())) {
            tracing::info!(
                secure_cookies = config.secure_cookies,
                "form refused: expired or missing token"
            );
            return Err(AppError::ExpiredForm);
        }
        Ok(request)
    }
}

/// What the browser says about the origin. Old browsers say nothing: the token still protects.
fn same_origin(headers: &HeaderMap) -> bool {
    let text = |name: header::HeaderName| headers.get(name).map(HeaderValue::as_bytes);
    if let Some(site) = headers.get("sec-fetch-site") {
        return site == "same-origin" || site == "none";
    }
    let Some(origin) = text(header::ORIGIN) else {
        return true;
    };
    // Only host and port: behind a proxy, the application does not see "https".
    let host = origin
        .strip_prefix(b"https://")
        .or_else(|| origin.strip_prefix(b"http://"));
    host.is_some() && host == text(header::HOST)
}

async fn read_token(request: Request) -> Result<(Request, String), AppError> {
    if let Some(token) = request.headers().get(HEADER) {
        let token = token.to_str().unwrap_or_default().to_owned();
        return Ok((request, token));
    }
    let kind = request.headers().get(header::CONTENT_TYPE);
    let kind = kind.and_then(|kind| kind.to_str().ok()).unwrap_or_default();
    let is_multipart = kind.starts_with(MULTIPART);
    if !is_multipart && !kind.starts_with("application/x-www-form-urlencoded") {
        return Ok((request, String::new()));
    }
    let (parts, body) = request.into_parts();
    let bytes: Bytes = axum::body::to_bytes(body, MAX_FORM_BYTES)
        .await
        .map_err(|_| AppError::Status(StatusCode::PAYLOAD_TOO_LARGE))?;
    let mut copy = Request::new(Body::from(bytes.clone()));
    if let Some(kind) = parts.headers.get(header::CONTENT_TYPE) {
        *copy.method_mut() = parts.method.clone();
        copy.headers_mut()
            .insert(header::CONTENT_TYPE, kind.clone());
    }
    let token = if is_multipart {
        token_of_multipart(copy).await
    } else {
        let form = Form::<TokenField>::from_request(copy, &()).await;
        form.ok().map(|Form(field)| field.csrf_token)
    };
    let token = token.ok_or(AppError::Status(StatusCode::BAD_REQUEST))?;
    Ok((Request::from_parts(parts, Body::from(bytes)), token))
}

/// None when the form cannot be read.
async fn token_of_multipart(request: Request) -> Option<String> {
    let mut parts = Multipart::from_request(request, &()).await.ok()?;
    while let Some(part) = parts.next_field().await.ok()? {
        if part.name() == Some("csrf_token") {
            return part.text().await.ok();
        }
    }
    Some(String::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
        pairs
            .iter()
            .map(|(name, value)| {
                (
                    header::HeaderName::from_static(name),
                    HeaderValue::from_static(value),
                )
            })
            .collect()
    }

    #[test]
    fn another_site_is_recognised() {
        let host = ("host", "pecule.example.com");
        assert!(same_origin(&headers(&[host])));
        assert!(same_origin(&headers(&[
            host,
            ("sec-fetch-site", "same-origin")
        ])));
        assert!(!same_origin(&headers(&[
            host,
            ("sec-fetch-site", "cross-site")
        ])));
        assert!(!same_origin(&headers(&[
            host,
            ("sec-fetch-site", "same-site")
        ])));
        assert!(same_origin(&headers(&[
            host,
            ("origin", "https://pecule.example.com")
        ])));
        assert!(!same_origin(&headers(&[
            host,
            ("origin", "https://evil.example")
        ])));
        assert!(!same_origin(&headers(&[host, ("origin", "null")])));
    }
}
