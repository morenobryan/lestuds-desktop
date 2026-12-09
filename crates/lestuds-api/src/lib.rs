//! The lestuds local API: a loopback HTTP contract over the shared store.
//!
//! The server binds `127.0.0.1` only and serves versioned JSON under `/api/v1`. Health
//! and the pairing routes are outside bearer auth; the pairing routes additionally
//! require an exact `chrome-extension://` origin and JSON. Every other route requires a
//! bearer token. CORS is restricted to paired `chrome-extension://` origins, except for
//! the two pairing routes, so a normal web page cannot read or mutate the API even
//! though it can reach loopback.
//!
//! [`start`] binds the listener before returning, runs the server on a background
//! runtime, and yields an [`ApiHandle`] whose [`ApiHandle::shutdown`] stops it cleanly.
//! The mounted contract covers sections, capture, keyset item pages, bm25 search,
//! item lookup and stored content alongside the M4 freshness review routes (runs,
//! suggestions, audits/verdicts and the unified queue), health, bearer auth, CORS
//! and the shared change-event bus.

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
mod captures;
mod commands;
mod config_store;
mod cors;
mod dto;
mod error;
mod events;
mod extract;
mod pairing;
mod routes;
mod state;
mod worker;

pub use commands::{RunTrigger, RunTriggerError, COMMAND_TIMEOUT};
pub use config_store::{
    install_config_read_hook, remove_paired_origin, rotate_token, set_auto_file, set_port,
    update_config, ConfigLock, ConfigReadHookGuard,
};
pub use error::ApiError;
pub use events::{ChangeEvent, ChangeKind};
pub use pairing::{
    is_valid_extension_origin, PairPoll, PairPrompt, PairRequestCreated, PairingError,
    PairingManager, MAX_CLIENT_NAME_BYTES, MAX_PENDING_REQUESTS, PAIRING_WINDOW, RATE_LIMIT_WINDOW,
};
pub use state::{is_canonical_host, start, ApiConfig, ApiHandle, ApiMode, StartError};
pub use worker::{
    run_worker_gated, run_worker_loop, worker_status_channel, ExtractionGate, ExtractionRunError,
    ExtractionWorker, WorkerStartError, WorkerTrigger, WORKER_INTERVAL,
};

/// The single unauthenticated route besides pairing.
const HEALTH_PATH: &str = "/api/v1/health";

/// The pairing request collection.
pub(crate) const PAIR_REQUESTS_PATH: &str = "/api/v1/pair/requests";

/// Prefix shared by the poll route, including its single id segment.
pub(crate) const PAIR_REQUEST_PREFIX: &str = "/api/v1/pair/requests/";

/// Whether `path` is one of the two exact pairing routes.
///
/// These routes are outside bearer auth and get their own CORS rule: any valid
/// extension origin may reach them, while normal routes stay paired-only. The
/// exemption deliberately does not cover unknown paths under the pair prefix.
pub(crate) fn is_pair_path(path: &str) -> bool {
    if path == PAIR_REQUESTS_PATH {
        return true;
    }
    path.strip_prefix(PAIR_REQUEST_PREFIX)
        .is_some_and(|id| !id.is_empty() && !id.contains('/'))
}

/// Whether `path` may be served without a bearer token.
pub(crate) fn is_public_path(path: &str) -> bool {
    path == HEALTH_PATH || is_pair_path(path)
}

fn router(state: state::AppState) -> Router {
    Router::new()
        .route(HEALTH_PATH, get(routes::health::health))
        .route(PAIR_REQUESTS_PATH, post(routes::pair::create))
        // POST is what the extension uses: Chrome leaves `Origin` off an extension's
        // GET to a permitted host, and the poll must see the creating origin.
        .route(
            "/api/v1/pair/requests/{id}",
            get(routes::pair::poll).post(routes::pair::poll),
        )
        .route(
            "/api/v1/sections",
            get(routes::sections::list).post(routes::sections::create),
        )
        .route(
            "/api/v1/sections/{id}/refresh",
            post(routes::runs::trigger_refresh),
        )
        .route(
            "/api/v1/sections/{id}/audit",
            post(routes::runs::trigger_audit),
        )
        .route(
            "/api/v1/items",
            get(routes::items::list).post(routes::items::capture),
        )
        .route(
            "/api/v1/items/{id}",
            get(routes::items::get).patch(routes::actions::patch),
        )
        .route("/api/v1/captures/{id}/undo", post(routes::captures::undo))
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
        .route(
            "/api/v1/runs",
            get(routes::runs::list).post(routes::runs::create),
        )
        .route("/api/v1/runs/{id}", get(routes::runs::get))
        .route("/api/v1/runs/{id}/finish", post(routes::runs::finish))
        .route(
            "/api/v1/suggestions",
            get(routes::suggestions::list).post(routes::suggestions::submit),
        )
        .route(
            "/api/v1/suggestions/{id}/accept",
            post(routes::suggestions::accept),
        )
        .route(
            "/api/v1/suggestions/{id}/reject",
            post(routes::suggestions::reject),
        )
        .route(
            "/api/v1/audits",
            get(routes::runs::list_audits).post(routes::verdicts::submit),
        )
        .route("/api/v1/verdicts", get(routes::verdicts::list))
        .route(
            "/api/v1/verdicts/{id}/accept",
            post(routes::verdicts::accept),
        )
        .route(
            "/api/v1/verdicts/{id}/dismiss",
            post(routes::verdicts::dismiss),
        )
        .route("/api/v1/reviews", get(routes::reviews::list))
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
