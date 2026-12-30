//! Files of `static/`, built into the program.

use std::sync::LazyLock;

use askama::Template;
use axum::{
    extract::{Path, State},
    http::{HeaderValue, header},
    response::{IntoResponse, Response},
};
use rust_embed::Embed;
use sha2::{Digest, Sha256};

use super::error::AppError;
use crate::{config::hex, db, i18n::Lang, state::AppState};

#[derive(Embed)]
#[folder = "static/"]
struct Files;

static VERSION: LazyLock<String> = LazyLock::new(|| {
    let mut names: Vec<_> = Files::iter().collect();
    names.sort_unstable();
    let mut hash = Sha256::new();
    for file in names.iter().filter_map(|name| Files::get(name)) {
        hash.update(file.metadata.sha256_hash());
    }
    hex(&hash.finalize()[..6])
});

pub fn version() -> &'static str {
    &VERSION
}

pub async fn file(Path((version, path)): Path<(String, String)>) -> Result<Response, AppError> {
    // An old address, from a page opened before an update: right file, but not to be kept.
    let is_current = version == *VERSION && !cfg!(debug_assertions);
    serve(&path, is_current)
}

pub async fn favicon() -> Result<Response, AppError> {
    serve("brand/favicon.ico", false)
}

fn serve(path: &str, keep: bool) -> Result<Response, AppError> {
    let file = Files::get(path).ok_or(AppError::NotFound)?;
    let cache = if keep {
        "public, max-age=31536000, immutable"
    } else {
        "public, max-age=300"
    };
    Ok((
        [
            (header::CONTENT_TYPE, content_type(path)),
            (header::CACHE_CONTROL, cache),
        ],
        file.data,
    )
        .into_response())
}

fn content_type(path: &str) -> &'static str {
    match path.rsplit_once('.').map(|(_, extension)| extension) {
        Some("css") => "text/css; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        _ => "text/plain; charset=utf-8",
    }
}

/// Lets a phone install the site on its home screen.
#[derive(Template)]
#[template(path = "manifest.json", escape = "none")]
struct Manifest {
    lang: Lang,
}

pub async fn manifest(State(state): State<AppState>) -> Result<Response, AppError> {
    let lang = db::settings::load(&state.db).await?.lang;
    let mut response = Manifest { lang }.render()?.into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/manifest+json"),
    );
    Ok(response)
}
