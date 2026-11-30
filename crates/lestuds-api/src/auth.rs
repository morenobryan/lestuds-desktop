//! Bearer-token authentication for every route except health and pairing.

use axum::{
    extract::{Request, State},
    http::header,
    middleware::Next,
    response::{IntoResponse, Response},
};

use crate::{error::ApiError, is_public_path, state::AppState};

/// Require `Authorization: Bearer <token>` for non-public routes.
///
/// Health and the exact pairing routes bypass this middleware; pair handlers enforce
/// the extension origin themselves. A missing or malformed credential is `401`; a
/// well-formed but wrong token is `403`. The comparison itself is constant-time and
/// reads the live shared token so rotation takes effect on the next request.
pub async fn require_bearer(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    if is_public_path(request.uri().path()) {
        return next.run(request).await;
    }

    let Some(header) = request.headers().get(header::AUTHORIZATION) else {
        return ApiError::unauthorized("unauthorized", "missing bearer token").into_response();
    };
    let Ok(value) = header.to_str() else {
        return ApiError::unauthorized("unauthorized", "invalid authorization header")
            .into_response();
    };
    let Some((scheme, candidate)) = value.split_once(' ') else {
        return ApiError::unauthorized("unauthorized", "missing bearer token").into_response();
    };
    if !scheme.eq_ignore_ascii_case("bearer") || candidate.is_empty() {
        return ApiError::unauthorized("unauthorized", "missing bearer token").into_response();
    }

    let candidate = candidate.to_string();
    let valid = state.token.read().await.verify(&candidate);
    if valid {
        next.run(request).await
    } else {
        ApiError::forbidden("invalid_token", "bearer token is not valid").into_response()
    }
}
