//! The lestuds local API: a loopback HTTP contract over the shared store.
//!
//! The server binds `127.0.0.1` only and serves versioned JSON under `/api/v1`. Only
//! `GET /api/v1/health` is public; every other route requires a bearer token. CORS is
//! restricted to paired `chrome-extension://` origins, so a normal web page cannot read
//! or mutate the API even though it can reach loopback.
//!
//! [`start`] binds the listener before returning, runs the server on a background
//! runtime, and yields an [`ApiHandle`] whose [`ApiHandle::shutdown`] stops it cleanly.
//! The mounted contract covers sections, capture, keyset item pages, bm25 search,
//! item lookup and stored content alongside health, bearer auth, CORS and the shared
//! change-event bus.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

use axum::{
    middleware,
    routing::{get, post},
    Router,
};

mod auth;
mod cors;
mod dto;
mod error;
mod events;
mod extract;
mod routes;
mod state;
mod worker;

pub use error::ApiError;
pub use events::{ChangeEvent, ChangeKind};
pub use state::{start, ApiConfig, ApiHandle, ApiMode, StartError};
pub use worker::{
    run_worker_gated, run_worker_loop, ExtractionGate, ExtractionWorker, WorkerStartError,
    WorkerTrigger, WORKER_INTERVAL,
};

/// The single unauthenticated route.
const HEALTH_PATH: &str = "/api/v1/health";

/// Whether `path` may be served without a bearer token.
///
/// Task 5 adds the pair routes here, before they are mounted outside bearer auth.
pub(crate) fn is_public_path(path: &str) -> bool {
    path == HEALTH_PATH
}

fn router(state: state::AppState) -> Router {
    Router::new()
        .route(HEALTH_PATH, get(routes::health::health))
        .route(
            "/api/v1/sections",
            get(routes::sections::list).post(routes::sections::create),
        )
        .route(
            "/api/v1/items",
            get(routes::items::list).post(routes::items::capture),
        )
        .route(
            "/api/v1/items/{id}",
            get(routes::items::get).patch(routes::actions::patch),
        )
        .route("/api/v1/items/{id}/triage", post(routes::actions::triage))
        .route(
            "/api/v1/items/{id}/complete",
            post(routes::actions::complete),
        )
        .route("/api/v1/items/{id}/snooze", post(routes::actions::snooze))
        .route(
            "/api/v1/items/{id}/progress",
            post(routes::actions::progress),
        )
        .route("/api/v1/items/{id}/content", get(routes::items::content))
        .fallback(routes::health::not_found)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            auth::require_bearer,
        ))
        // Added last so origin rejection runs before bearer auth: a web page must get
        // `403` without learning whether a token would have been accepted.
        .layer(middleware::from_fn_with_state(state.clone(), cors::cors))
        .with_state(state)
}
