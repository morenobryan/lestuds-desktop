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

use crate::{
    error::ApiError, is_pair_path, is_public_path, pairing::is_valid_extension_origin,
    state::AppState,
};

const ALLOW_METHODS: &str = "GET,POST,PATCH,OPTIONS";
const ALLOW_HEADERS: &str = "Authorization,Content-Type";

/// Apply the paired-origin CORS policy and answer allowed preflights with `204`.
///
/// Pairing routes are the one exception: any valid `chrome-extension://` origin may
/// call them so an extension can ask to pair. Every other route still requires the
/// origin to be in the shared paired list.
pub async fn cors(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let Some(origin) = request.headers().get(header::ORIGIN).cloned() else {
        return next.run(request).await;
    };
    let preflight = request.method() == Method::OPTIONS;

    if is_pair_path(request.uri().path()) {
        return if is_extension_origin(&origin) {
            if preflight {
                with_cors(StatusCode::NO_CONTENT.into_response(), &origin)
            } else {
                with_cors(next.run(request).await, &origin)
            }
        } else {
            ApiError::forbidden(
                "origin_not_allowed",
                "origin must be a chrome-extension:// origin",
            )
            .into_response()
        };
    }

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

fn is_extension_origin(origin: &HeaderValue) -> bool {
    origin.to_str().is_ok_and(is_valid_extension_origin)
}

async fn is_paired_extension_origin(origin: &HeaderValue, state: &AppState) -> bool {
    if !is_extension_origin(origin) {
        return false;
    }
    let Ok(origin) = origin.to_str() else {
        return false;
    };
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
