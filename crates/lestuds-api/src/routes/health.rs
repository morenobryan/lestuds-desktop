//! The unauthenticated health probe and the JSON fallback.

use axum::Json;
use serde::Serialize;

use crate::error::ApiError;

#[derive(Debug, Serialize)]
pub struct HealthResponse {
    status: &'static str,
    version: &'static str,
}

/// `GET /api/v1/health` — the only unauthenticated endpoint.
#[allow(clippy::unused_async)]
pub async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok",
        version: lestuds_core::version(),
    })
}

/// Unknown routes still pass through bearer auth and return the standard JSON error.
#[allow(clippy::unused_async)]
pub async fn not_found() -> ApiError {
    ApiError::not_found("not_found", "route not found")
}
