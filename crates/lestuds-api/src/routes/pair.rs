//! The unauthenticated pairing routes.
//!
//! These routes sit outside bearer authentication, but only accept a valid
//! `chrome-extension://` `Origin` and JSON bodies. The CORS layer grants any valid
//! extension origin on these paths so an unpaired extension can ask to connect; normal
//! routes remain restricted to origins already present in `paired_origins`.
//!
//! Headless `lestuds serve` has no approval prompt, so every pair route answers
//! `503 pairing_unavailable`.

use axum::{
    extract::{Path, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::{
    error::ApiError,
    extract::ApiJson,
    pairing::{is_valid_extension_origin, PairPoll, PairingError},
    state::{ApiMode, AppState},
};

/// `POST /api/v1/pair/requests` body.
#[derive(Debug, Default, Deserialize)]
pub struct CreatePairRequest {
    /// Human-readable client name shown in the app prompt.
    #[serde(default)]
    pub client_name: String,
}

#[derive(Debug, Serialize)]
struct CreatePairResponse {
    id: String,
    status: &'static str,
}

#[derive(Serialize)]
struct PollPairResponse {
    status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    api_url: Option<String>,
}

/// `POST /api/v1/pair/requests` — ask the app to approve a new extension origin.
pub async fn create(
    State(state): State<AppState>,
    headers: HeaderMap,
    ApiJson(request): ApiJson<CreatePairRequest>,
) -> Response {
    let Some(pairing) = pairing_manager(&state) else {
        return pairing_unavailable();
    };
    let Some(origin) = valid_origin(&headers) else {
        return origin_not_allowed();
    };

    match pairing.request(origin, &request.client_name, OffsetDateTime::now_utc()) {
        Ok(created) => (
            StatusCode::OK,
            Json(CreatePairResponse {
                id: created.id,
                status: "pending",
            }),
        )
            .into_response(),
        Err(error) => pairing_error(&error),
    }
}

/// `POST` (or `GET`) `/api/v1/pair/requests/{id}` — poll the decision from the
/// creating origin.
///
/// The extension polls with `POST` because Chrome omits the `Origin` header on an
/// extension's `GET` to a host it has permission for; `GET` stays for other clients.
pub async fn poll(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let Some(pairing) = pairing_manager(&state) else {
        return pairing_unavailable();
    };
    let Some(origin) = valid_origin(&headers) else {
        return origin_not_allowed();
    };

    match pairing.poll(&id, origin, OffsetDateTime::now_utc()) {
        Ok(PairPoll::Pending) => Json(PollPairResponse {
            status: "pending",
            token: None,
            api_url: None,
        })
        .into_response(),
        Ok(PairPoll::Approved { token, api_url }) => Json(PollPairResponse {
            status: "approved",
            token,
            api_url: Some(api_url),
        })
        .into_response(),
        Ok(PairPoll::Denied) => Json(PollPairResponse {
            status: "denied",
            token: None,
            api_url: None,
        })
        .into_response(),
        Ok(PairPoll::Expired) => {
            ApiError::gone("pair_expired", "the pairing request expired").into_response()
        }
        Err(error) => pairing_error(&error),
    }
}

fn pairing_manager(state: &AppState) -> Option<&crate::pairing::PairingManager> {
    if state.mode == ApiMode::Headless {
        return None;
    }
    state.pairing.as_ref()
}

fn valid_origin(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        .filter(|origin| is_valid_extension_origin(origin))
}

fn pairing_unavailable() -> Response {
    ApiError::unavailable(
        "pairing_unavailable",
        "pairing is only available while the lestuds app is running",
    )
    .into_response()
}

fn origin_not_allowed() -> Response {
    ApiError::forbidden(
        "origin_not_allowed",
        "origin must be a chrome-extension:// origin",
    )
    .into_response()
}

fn pairing_error(error: &PairingError) -> Response {
    match error {
        PairingError::InvalidOrigin => origin_not_allowed(),
        PairingError::RateLimited | PairingError::TooManyPending => {
            ApiError::too_many_requests("rate_limited", "too many pairing requests").into_response()
        }
        PairingError::NotFound => ApiError::not_found("not_found", "not found").into_response(),
        PairingError::Expired => {
            ApiError::gone("pair_expired", "the pairing request expired").into_response()
        }
        PairingError::NotPending => ApiError::conflict(
            "pair_not_pending",
            "the pairing request is no longer pending",
        )
        .into_response(),
        PairingError::Save(_) => {
            ApiError::internal("internal", "the pairing request could not be completed")
                .into_response()
        }
    }
}
