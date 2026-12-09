//! Blocking client for the loopback API and the CLI's transport selector.
//!
//! The CLI initializes config and token once, probes `/api/v1/health` with a short
//! timeout, and uses HTTP when the API answers. Only a transport failure selects the
//! existing direct-SQLite path; any HTTP response from the health probe (including a
//! `404`/`500` squatter) is a hard error. A health-200 API that rejects the token is
//! likewise a token-mismatch error and never falls back (the design's R7 ruling).
//!
//! Transport, request/response DTOs and the error envelope come from `lestuds-wire`.
//! The bearer token is held by [`lestuds_store::config::Token`], whose `Debug`
//! output is redacted, and it is only ever placed in the `Authorization` header.

use std::{path::Path, time::Duration};

use anyhow::Context as _;
use lestuds_core::{ExtractionStatus, Item, ItemState, Section, SectionId};
use lestuds_store::{
    config::{self, Token},
    RunKind,
};
use lestuds_wire::{
    client::decode, Client, ErrorEnvelope, ItemPage, SearchPage, TriageRequest, TriageResponse,
    WireError,
};
pub use lestuds_wire::{CaptureRequest, RunDto as Run, RunStatus, SearchHit};

/// Deadline for the unauthenticated health probe.
const HEALTH_TIMEOUT: Duration = Duration::from_millis(250);

/// Global request timeout for authenticated calls.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

/// Delay between extraction polls after an HTTP capture.
pub const POLL_INTERVAL: Duration = Duration::from_millis(250);

/// Maximum time an HTTP `add` waits for extraction to settle.
pub const POLL_DEADLINE: Duration = Duration::from_secs(15);

/// Delay between freshness-run polls.
pub const RUN_POLL_INTERVAL: Duration = Duration::from_millis(250);

/// Maximum time `suggest`/`audit` wait for a triggered run to settle.
pub const RUN_POLL_DEADLINE: Duration = Duration::from_secs(300);

/// A typed failure from the loopback API.
#[derive(Debug, thiserror::Error)]
pub enum ApiClientError {
    /// The API did not answer (connection refused, timeout or a broken response).
    #[error("the local API at {base} is unreachable")]
    Unreachable {
        /// Loopback base URL that was probed.
        base: String,
    },

    /// The API answered health but rejected the bearer token (`401`/`403`).
    ///
    /// This is deliberately not recoverable: falling back to the local database
    /// would silently use a different store from the running API.
    #[error(
        "token mismatch: the API rejected the configured token; refusing to fall back \
         to the local database"
    )]
    Unauthorized,

    /// The API returned a non-success response with its stable error envelope.
    #[error("API error {status} ({code}): {message}")]
    Api {
        /// HTTP status code.
        status: u16,
        /// Stable error code from the envelope.
        code: String,
        /// Human-readable message.
        message: String,
        /// Optional structured details (for example `existing_item_id`).
        details: Option<serde_json::Value>,
    },

    /// A success response body was not the expected JSON shape.
    #[error("could not decode the API response: {0}")]
    Decode(#[source] serde_json::Error),

    /// A request payload could not be encoded as JSON.
    #[error("could not encode the API request: {0}")]
    Encode(#[source] serde_json::Error),

    /// A triggered run was still running when the polling deadline elapsed.
    #[error("run {id} did not finish before the polling deadline")]
    RunTimeout {
        /// The run that was still in flight.
        id: String,
    },
}

impl From<WireError> for ApiClientError {
    fn from(error: WireError) -> Self {
        match error {
            WireError::Unreachable { base } => Self::Unreachable { base },
            // A rejected token must never fall back to the local database.
            WireError::Api {
                status: 401 | 403, ..
            } => Self::Unauthorized,
            WireError::Api {
                status,
                code,
                message,
                details,
            } => Self::Api {
                status,
                code,
                message,
                details,
            },
            WireError::Decode(error) => Self::Decode(error),
            WireError::Encode(error) => Self::Encode(error),
        }
    }
}

/// The result of a capture request.
#[derive(Debug)]
pub enum CaptureOutcome {
    /// A new row was created (`201`).
    Created(Box<Item>),
    /// The URL already exists (`409`); the id comes from `details.existing_item_id`.
    Duplicate(String),
}

/// Filters accepted by `GET /api/v1/items` without a query string.
#[derive(Debug, Clone, Copy)]
pub struct ItemQuery {
    /// Restrict to a single lifecycle state.
    pub state: Option<ItemState>,
    /// Restrict to a single section id.
    pub section: Option<SectionId>,
    /// Maximum number of items to return.
    pub limit: u32,
}

/// The result of a triage request: the item plus the stored section.
#[derive(Debug)]
pub struct TriageOutcome {
    /// The updated item.
    pub item: Item,
    /// The server-resolved section, including its canonical name.
    pub section: Section,
}

/// A blocking client for the local API.
#[derive(Debug)]
pub struct ApiClient {
    wire: Client,
}

impl ApiClient {
    /// Build a client for the configured loopback port.
    #[must_use]
    pub fn new(port: u16, token: &Token) -> Self {
        Self {
            wire: Client::new(
                format!("http://127.0.0.1:{port}"),
                token.expose(),
                REQUEST_TIMEOUT,
            ),
        }
    }

    /// Probe `/api/v1/health` with a 250 ms deadline.
    ///
    /// # Errors
    ///
    /// Returns [`ApiClientError::Unreachable`] when no API answers,
    /// [`ApiClientError::Unauthorized`] for `401`/`403`, and
    /// [`ApiClientError::Api`] for any other non-200 health response. Only the
    /// unreachable case is allowed to select the direct database.
    pub fn health(&self) -> Result<(), ApiClientError> {
        let (status, body) = self.wire.probe("/api/v1/health", HEALTH_TIMEOUT)?;
        if status == 200 {
            return Ok(());
        }
        if status == 401 || status == 403 {
            return Err(ApiClientError::Unauthorized);
        }
        let (code, detail) = match serde_json::from_str::<ErrorEnvelope>(&body) {
            Ok(envelope) => (envelope.error.code, Some(envelope.error.message)),
            Err(_) => ("health_failed".to_string(), None),
        };
        let suffix = detail.map_or_else(String::new, |message| format!(": {message}"));
        Err(ApiClientError::Api {
            status,
            code,
            message: format!(
                "the local API at {} returned HTTP {status} on /api/v1/health{suffix}",
                self.wire.base()
            ),
            details: None,
        })
    }

    /// Capture a URL and report whether it was created or already existed.
    ///
    /// # Errors
    ///
    /// Returns the typed API or transport error for the request.
    pub fn capture(&self, request: &CaptureRequest) -> Result<CaptureOutcome, ApiClientError> {
        match self.wire.post_json::<Item>("/api/v1/items", request) {
            Ok(item) => Ok(CaptureOutcome::Created(Box::new(item))),
            Err(error) => {
                if let WireError::Api {
                    status: 409,
                    details: Some(details),
                    ..
                } = &error
                {
                    if let Some(existing) = details
                        .get("existing_item_id")
                        .and_then(serde_json::Value::as_str)
                    {
                        return Ok(CaptureOutcome::Duplicate(existing.to_string()));
                    }
                }
                Err(error.into())
            }
        }
    }

    /// Re-capture an existing URL with `?force=true`, returning the existing item.
    ///
    /// The API re-arms a pending or failed extraction job when no live job exists.
    ///
    /// # Errors
    ///
    /// Returns the typed API or transport error for the request.
    pub fn capture_forced(&self, request: &CaptureRequest) -> Result<Item, ApiClientError> {
        Ok(self.wire.post_json("/api/v1/items?force=true", request)?)
    }

    /// Read one item by full UUID or unambiguous prefix.
    ///
    /// # Errors
    ///
    /// Returns the typed API or transport error for the request.
    #[expect(
        dead_code,
        reason = "documented client surface; polling uses the deadline-aware variant"
    )]
    pub fn item(&self, id: &str) -> Result<Item, ApiClientError> {
        self.item_with_timeout(id, REQUEST_TIMEOUT)
    }

    fn item_with_timeout(&self, id: &str, timeout: Duration) -> Result<Item, ApiClientError> {
        Ok(self
            .wire
            .get_json(&format!("/api/v1/items/{id}"), &[], Some(timeout))?)
    }

    /// List items with the given state, section and limit filters.
    ///
    /// # Errors
    ///
    /// Returns the typed API or transport error for the request.
    pub fn items(&self, query: ItemQuery) -> Result<Vec<Item>, ApiClientError> {
        let mut params = vec![("limit", query.limit.to_string())];
        if let Some(state) = query.state {
            params.push(("state", state_name(state).to_string()));
        }
        if let Some(section) = query.section {
            params.push(("section", section.to_string()));
        }
        let page: ItemPage = self.wire.get_json("/api/v1/items", &params, None)?;
        Ok(page.items)
    }

    /// Search titles and bodies, returning the documented hit shape.
    ///
    /// # Errors
    ///
    /// Returns the typed API or transport error for the request.
    pub fn search(&self, query: &str, limit: u32) -> Result<Vec<SearchHit>, ApiClientError> {
        let query = query.trim();
        if query.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let params = [("q", query.to_string()), ("limit", limit.to_string())];
        let page: SearchPage = self.wire.get_json("/api/v1/items", &params, None)?;
        Ok(page.items)
    }

    /// List every non-archived section in display order.
    ///
    /// # Errors
    ///
    /// Returns the typed API or transport error for the request.
    pub fn sections(&self) -> Result<Vec<Section>, ApiClientError> {
        Ok(self.wire.get_json("/api/v1/sections", &[], None)?)
    }

    /// Trigger the configured refresh or audit command for a section.
    ///
    /// # Errors
    ///
    /// Returns [`ApiClientError::Api`] with `no_command`, `invalid_command` or
    /// `already_running` when the API refuses the trigger.
    pub fn trigger_run(&self, kind: RunKind, section_id: SectionId) -> Result<Run, ApiClientError> {
        let action = match kind {
            RunKind::Refresh => "refresh",
            RunKind::Audit => "audit",
        };
        Ok(self
            .wire
            .post_empty_json(&format!("/api/v1/sections/{section_id}/{action}"))?)
    }

    /// Read one run by id.
    ///
    /// # Errors
    ///
    /// Returns the typed API or transport error for the request.
    #[expect(
        dead_code,
        reason = "documented client surface; polling uses the deadline-aware variant"
    )]
    pub fn run(&self, id: &str) -> Result<Run, ApiClientError> {
        self.run_with_timeout(id, REQUEST_TIMEOUT)
    }

    fn run_with_timeout(&self, id: &str, timeout: Duration) -> Result<Run, ApiClientError> {
        Ok(self
            .wire
            .get_json(&format!("/api/v1/runs/{id}"), &[], Some(timeout))?)
    }

    /// Poll a triggered run every [`RUN_POLL_INTERVAL`] until it settles or
    /// [`RUN_POLL_DEADLINE`] elapses.
    ///
    /// # Errors
    ///
    /// Returns [`ApiClientError::RunTimeout`] when the run is still `running` at
    /// the deadline, and the typed API or transport error for a failed poll.
    pub fn wait_for_run(&self, run: Run) -> Result<Run, ApiClientError> {
        self.wait_for_run_until(run, std::time::Instant::now() + RUN_POLL_DEADLINE)
    }

    /// The deadline-parameterized form, so tests can prove the bound cheaply.
    fn wait_for_run_until(
        &self,
        mut run: Run,
        deadline: std::time::Instant,
    ) -> Result<Run, ApiClientError> {
        loop {
            if run.status != RunStatus::Running {
                return Ok(run);
            }
            let now = std::time::Instant::now();
            if now >= deadline {
                return Err(ApiClientError::RunTimeout { id: run.id });
            }
            run = self.run_with_timeout(&run.id, deadline - now)?;
            if run.status != RunStatus::Running {
                return Ok(run);
            }
            let now = std::time::Instant::now();
            if now >= deadline {
                return Err(ApiClientError::RunTimeout { id: run.id });
            }
            std::thread::sleep((deadline - now).min(RUN_POLL_INTERVAL));
        }
    }

    /// File an inbox item into a section, creating the section when needed.
    ///
    /// # Errors
    ///
    /// Returns the typed API or transport error for the request.
    pub fn triage(
        &self,
        id: &str,
        section: &str,
        est_minutes: Option<u32>,
    ) -> Result<TriageOutcome, ApiClientError> {
        let request = TriageRequest {
            section_name: Some(section.to_string()),
            est_minutes,
            ..TriageRequest::default()
        };
        let body = self
            .wire
            .post_text(&format!("/api/v1/items/{id}/triage"), &request)?;
        let response: TriageResponse = decode(&body)?;
        Ok(TriageOutcome {
            item: response.item,
            section: response.section,
        })
    }

    /// Poll an item until extraction settles, bounded by [`POLL_DEADLINE`].
    ///
    /// Each poll uses the remaining time as its request timeout, so a slow server
    /// cannot exceed the deadline by one full request timeout. On a transport
    /// failure during polling the last known item is returned; a duplicate
    /// `add` still reports the capture it already made.
    ///
    /// # Errors
    ///
    /// Returns the typed API error for any non-transport poll failure.
    pub fn wait_for_extraction(&self, id: &str, mut item: Item) -> Result<Item, ApiClientError> {
        let deadline = std::time::Instant::now() + POLL_DEADLINE;
        loop {
            let now = std::time::Instant::now();
            if item.extraction_status != ExtractionStatus::Pending || now >= deadline {
                return Ok(item);
            }
            let remaining = deadline - now;
            match self.item_with_timeout(id, remaining) {
                Ok(next) => item = next,
                Err(ApiClientError::Unreachable { .. }) => return Ok(item),
                Err(error) => return Err(error),
            }
            let now = std::time::Instant::now();
            if item.extraction_status == ExtractionStatus::Pending && now < deadline {
                std::thread::sleep((deadline - now).min(POLL_INTERVAL));
            }
        }
    }
}

/// The CLI transport chosen once per command invocation.
#[derive(Debug)]
pub enum CliTransport {
    /// A health-200 API owns the data; every command goes over HTTP.
    Http(ApiClient),
    /// No API answered, so the existing direct-SQLite path is used.
    Direct,
}

impl CliTransport {
    /// Initialize config/token and select HTTP or direct SQLite.
    ///
    /// # Errors
    ///
    /// Propagates config/token initialization failures. A health-200 API that
    /// rejects the token is surfaced as [`ApiClientError::Unauthorized`] by the
    /// command's first request, never by falling back here.
    pub fn select(home: &Path) -> anyhow::Result<Self> {
        let (config, token) = config::init(home).context("initialize config and token")?;
        let client = ApiClient::new(config.port, &token);
        match client.health() {
            Ok(()) => Ok(Self::Http(client)),
            // Only a transport failure selects direct SQLite. Any HTTP response
            // (401/403 token mismatch, 404/500 squatter, decode failure) is surfaced.
            Err(ApiClientError::Unreachable { .. }) => Ok(Self::Direct),
            Err(error) => Err(error.into()),
        }
    }
}

/// The `snake_case` wire name of a lifecycle state.
const fn state_name(state: ItemState) -> &'static str {
    match state {
        ItemState::Inbox => "inbox",
        ItemState::Queued => "queued",
        ItemState::Reading => "reading",
        ItemState::Done => "done",
        ItemState::Archived => "archived",
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )]

    use std::{sync::Arc, thread};

    use lestuds_core::SectionId;
    use tiny_http::{Response, Server};

    use super::*;

    #[test]
    fn waiting_for_a_run_stops_at_the_deadline() {
        let server = Arc::new(Server::http("127.0.0.1:0").expect("run server"));
        let port = server.server_addr().to_ip().expect("IP listener").port();
        let running = serde_json::to_string(&running_run("run-1")).expect("encode run");
        let worker = {
            let server = Arc::clone(&server);
            thread::spawn(move || {
                while let Ok(request) = server.recv() {
                    let _ = request.respond(Response::from_string(running.clone()));
                }
            })
        };

        let home = tempfile::tempdir().expect("tempdir");
        let token = Token::load_or_create(home.path()).expect("token");
        let client = ApiClient::new(port, &token);
        let run = running_run("run-1");

        let started = std::time::Instant::now();
        let error = client
            .wait_for_run_until(run, started + Duration::from_millis(450))
            .expect_err("a run that stays running must hit the deadline");
        assert!(
            matches!(error, ApiClientError::RunTimeout { ref id } if id == "run-1"),
            "unexpected error: {error:?}"
        );
        assert!(
            started.elapsed() >= Duration::from_millis(400),
            "the poll must wait for its deadline (took {:?})",
            started.elapsed()
        );
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "the poll must not exceed its deadline by much (took {:?})",
            started.elapsed()
        );

        server.unblock();
        worker.join().expect("join run server");
    }

    fn running_run(id: &str) -> Run {
        Run {
            id: id.to_string(),
            kind: lestuds_wire::RunKind::Refresh,
            section_id: SectionId::new(),
            status: RunStatus::Running,
            started_at: time::OffsetDateTime::UNIX_EPOCH,
            finished_at: None,
            log_excerpt: None,
            proposal_count: 0,
        }
    }
}
