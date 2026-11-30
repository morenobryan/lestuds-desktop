//! Origin policy for the loopback API.
//!
//! Non-browser clients send no `Origin` and are allowed through to bearer auth. Only
//! origins present in `paired_origins` and shaped like `chrome-extension://…` receive
//! CORS headers. Every other origin is rejected on authenticated routes without an
//! `Access-Control-Allow-Origin` header, so a normal web page can neither read nor
//! mutate the API. Wildcards are never emitted.

use axum::{
    extract::{Request, State},
    http::{header, HeaderValue, Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};

use crate::{error::ApiError, is_public_path, state::AppState};

const ALLOW_METHODS: &str = "GET,POST,PATCH,OPTIONS";
const ALLOW_HEADERS: &str = "Authorization,Content-Type";
const EXTENSION_PREFIX: &str = "chrome-extension://";

/// Apply the paired-origin CORS policy and answer allowed preflights with `204`.
pub async fn cors(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let Some(origin) = request.headers().get(header::ORIGIN).cloned() else {
        return next.run(request).await;
    };
    let preflight = request.method() == Method::OPTIONS;

    if is_paired_extension_origin(&origin, &state).await {
        if preflight {
            return with_cors(StatusCode::NO_CONTENT.into_response(), &origin);
        }
        return with_cors(next.run(request).await, &origin);
    }

    // The health probe is public, so a web origin may read it but still gets no grant.
    if !preflight && is_public_path(request.uri().path()) {
        return next.run(request).await;
    }

    ApiError::forbidden(
        "origin_not_allowed",
        "origin is not a paired chrome extension",
    )
    .into_response()
}

async fn is_paired_extension_origin(origin: &HeaderValue, state: &AppState) -> bool {
    let Ok(origin) = origin.to_str() else {
        return false;
    };
    if !origin.starts_with(EXTENSION_PREFIX) || origin.len() == EXTENSION_PREFIX.len() {
        return false;
    }
    let config = state.config.read().await;
    config.paired_origins.iter().any(|paired| paired == origin)
}

fn with_cors(mut response: Response, origin: &HeaderValue) -> Response {
    let headers = response.headers_mut();
    headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin.clone());
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static(ALLOW_METHODS),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static(ALLOW_HEADERS),
    );
    headers.append(header::VARY, HeaderValue::from_static("Origin"));
    response
}
