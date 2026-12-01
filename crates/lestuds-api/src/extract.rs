//! Extractors that turn axum rejections into the documented [`ApiError`] envelope.
//!
//! The bare `Json` and `Query` extractors answer with axum's plain-text bodies and
//! non-400 statuses (`422` for data errors, `415` for a missing content type). The
//! v1 contract instead uses `{"error":{"code","message"}}` with `400` for every
//! malformed request, so routes take these wrappers.

use axum::{
    body::Bytes,
    extract::{
        rejection::{JsonRejection, QueryRejection},
        FromRequest, FromRequestParts, OptionalFromRequest, Query,
    },
    http::{header::CONTENT_TYPE, request::Parts},
    Json,
};
use serde::de::DeserializeOwned;

use crate::error::ApiError;

/// A JSON body extractor that rejects with [`ApiError`].
pub struct ApiJson<T>(pub T);

impl<S, T> FromRequest<S> for ApiJson<T>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
    type Rejection = ApiError;

    async fn from_request(req: axum::extract::Request, state: &S) -> Result<Self, Self::Rejection> {
        <Json<T> as FromRequest<S>>::from_request(req, state)
            .await
            .map(|Json(value)| Self(value))
            .map_err(json_rejection)
    }
}

/// Optional [`ApiJson`] for endpoints whose body is entirely optional.
///
/// A missing body or content type yields `None`, as does a zero-length body even
/// when the client sent `Content-Type: application/json`. Malformed JSON with a
/// JSON content type still produces the `400 invalid_json` envelope.
impl<S, T> OptionalFromRequest<S> for ApiJson<T>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
    type Rejection = ApiError;

    async fn from_request(
        req: axum::extract::Request,
        state: &S,
    ) -> Result<Option<Self>, Self::Rejection> {
        let Some(content_type) = req
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
        else {
            return Ok(None);
        };
        let media_type = content_type.split(';').next().unwrap_or_default().trim();
        let json_suffix = media_type
            .get(media_type.len().saturating_sub("+json".len())..)
            .is_some_and(|suffix| suffix.eq_ignore_ascii_case("+json"));
        if !media_type.eq_ignore_ascii_case("application/json") && !json_suffix {
            return Err(invalid_json());
        }

        let bytes = Bytes::from_request(req, state)
            .await
            .map_err(|_| invalid_json())?;
        if bytes.is_empty() {
            return Ok(None);
        }
        serde_json::from_slice(&bytes)
            .map(|value| Some(Self(value)))
            .map_err(|_| invalid_json())
    }
}

/// A query-string extractor that rejects with [`ApiError`].
pub struct ApiQuery<T>(pub T);

impl<S, T> FromRequestParts<S> for ApiQuery<T>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        Query::<T>::from_request_parts(parts, state)
            .await
            .map(|Query(value)| Self(value))
            .map_err(query_rejection)
    }
}

/// Malformed JSON, bad field values and missing/incorrect content types are all a
/// `400 invalid_json` in the v1 contract.
fn json_rejection(_rejection: JsonRejection) -> ApiError {
    invalid_json()
}

/// The stable `400 invalid_json` envelope.
fn invalid_json() -> ApiError {
    ApiError::bad_request("invalid_json", "request body must be valid JSON")
}

/// A query string that cannot be deserialized is a `400 invalid_query`.
fn query_rejection(_rejection: QueryRejection) -> ApiError {
    ApiError::bad_request("invalid_query", "invalid query parameters")
}
