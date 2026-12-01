//! Extractors that turn axum rejections into the documented [`ApiError`] envelope.
//!
//! The bare `Json` and `Query` extractors answer with axum's plain-text bodies and
//! non-400 statuses (`422` for data errors, `415` for a missing content type). The
//! v1 contract instead uses `{"error":{"code","message"}}` with `400` for every
//! malformed request, so routes take these wrappers.

use axum::{
    extract::{
        rejection::{JsonRejection, QueryRejection},
        FromRequest, FromRequestParts, Query,
    },
    http::request::Parts,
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
        Json::<T>::from_request(req, state)
            .await
            .map(|Json(value)| Self(value))
            .map_err(json_rejection)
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
    ApiError::bad_request("invalid_json", "request body must be valid JSON")
}

/// A query string that cannot be deserialized is a `400 invalid_query`.
fn query_rejection(_rejection: QueryRejection) -> ApiError {
    ApiError::bad_request("invalid_query", "invalid query parameters")
}
