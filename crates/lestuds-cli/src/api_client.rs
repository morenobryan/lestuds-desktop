//! Blocking client for the loopback API and the CLI's transport selector.
//!
//! The CLI initializes config and token once, probes `/api/v1/health` with a short
//! timeout, and uses HTTP when the API answers. Only a transport failure selects the
//! existing direct-SQLite path; any HTTP response from the health probe (including a
//! `404`/`500` squatter) is a hard error. A health-200 API that rejects the token is
//! likewise a token-mismatch error and never falls back (the design's R7 ruling).
//!
//! The bearer token is held by [`lestuds_store::config::Token`], whose `Debug`
//! output is redacted, and it is only ever placed in the `Authorization` header.

use std::{path::Path, time::Duration};

use anyhow::Context as _;
use lestuds_core::{ExtractionStatus, Item, ItemState, Medium, Section, SectionId};
use lestuds_store::{
    config::{self, Token},
    RunKind, RunStatus,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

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

/// A capture payload sent to `POST /api/v1/items`.
#[derive(Debug, Serialize)]
pub struct CaptureRequest {
    /// The source URL for an article, paper or video.
    pub url: Option<String>,
    /// Display title; the server falls back to the canonical URL.
    pub title: Option<String>,
    /// The medium; the server defaults to article.
    pub medium: Option<Medium>,
    /// Estimated consumption minutes.
    pub est_minutes: Option<u32>,
    /// Section to file into, created when needed.
    pub section_name: Option<String>,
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

/// One bm25 hit from `GET /api/v1/items?q=…`.
#[derive(Debug, Deserialize)]
pub struct SearchHit {
    /// The matching item.
    pub item: Item,
    /// A body fragment surrounding the match.
    pub snippet: String,
}

/// The result of a triage request: the item plus the stored section.
#[derive(Debug)]
pub struct TriageOutcome {
    /// The updated item.
    pub item: Item,
    /// The server-resolved section, including its canonical name.
    pub section: Section,
}

#[derive(Debug, Deserialize)]
struct TriageResponse {
    #[serde(flatten)]
    item: Item,
    section: Section,
}

#[derive(Debug, Deserialize)]
struct ItemPage {
    items: Vec<Item>,
}

#[derive(Debug, Deserialize)]
struct SearchPage {
    items: Vec<SearchHit>,
}

/// A freshness run as returned by the API.
///
/// Only the fields the CLI needs are decoded; the API's timestamps are ignored.
#[derive(Debug, Clone, Deserialize)]
pub struct Run {
    /// Unique run identifier.
    pub id: String,
    /// `running`, `finished` or `failed`.
    pub status: RunStatus,
    /// Suggestions or verdicts the command recorded.
    #[serde(default)]
    pub proposal_count: u32,
    /// The bounded command-output tail, when the command wrote anything.
    #[serde(default)]
    pub log_excerpt: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ErrorEnvelope {
    error: ErrorPayload,
}

#[derive(Debug, Deserialize)]
struct ErrorPayload {
    code: String,
    message: String,
    #[serde(default)]
    details: Option<serde_json::Value>,
}

#[derive(Debug, Serialize)]
struct TriageRequest<'a> {
    section_name: &'a str,
    est_minutes: Option<u32>,
}

/// A blocking client for the local API.
#[derive(Debug)]
pub struct ApiClient {
    base: String,
    token: Token,
    agent: ureq::Agent,
}

impl ApiClient {
    /// Build a client for the configured loopback port.
    #[must_use]
    pub fn new(port: u16, token: Token) -> Self {
        Self {
            base: format!("http://127.0.0.1:{port}"),
            token,
            agent: agent(REQUEST_TIMEOUT),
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
        let mut response = agent(HEALTH_TIMEOUT)
            .get(format!("{}/api/v1/health", self.base))
            .call()
            .map_err(|_| ApiClientError::Unreachable {
                base: self.base.clone(),
            })?;
        let status = response.status().as_u16();
        // A received status is never a transport failure: a messy body from a
        // squatter must still be reported as a server error, not a direct fallback.
        let body = response.body_mut().read_to_string().unwrap_or_default();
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
                self.base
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
        let (status, body) = self.post_json("/api/v1/items", request)?;
        if status == 409 {
            let error = api_error(status, &body);
            if let ApiClientError::Api { details, .. } = &error {
                if let Some(existing) = details
                    .as_ref()
                    .and_then(|value| value.get("existing_item_id"))
                    .and_then(serde_json::Value::as_str)
                {
                    return Ok(CaptureOutcome::Duplicate(existing.to_string()));
                }
            }
            return Err(error);
        }
        let item: Item = decode(status, &body)?;
        Ok(CaptureOutcome::Created(Box::new(item)))
    }

    /// Re-capture an existing URL with `?force=true`, returning the existing item.
    ///
    /// The API re-arms a pending or failed extraction job when no live job exists.
    ///
    /// # Errors
    ///
    /// Returns the typed API or transport error for the request.
    pub fn capture_forced(&self, request: &CaptureRequest) -> Result<Item, ApiClientError> {
        let (status, body) = self.post_json("/api/v1/items?force=true", request)?;
        decode(status, &body)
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
        let request = self
            .agent
            .get(format!("{}/api/v1/items/{id}", self.base))
            .config()
            .timeout_global(Some(timeout))
            .build();
        let request = self.authenticated(request);
        let (status, body) = self.execute(request.call())?;
        decode(status, &body)
    }

    /// List items with the given state, section and limit filters.
    ///
    /// # Errors
    ///
    /// Returns the typed API or transport error for the request.
    pub fn items(&self, query: ItemQuery) -> Result<Vec<Item>, ApiClientError> {
        let mut request = self
            .authenticated(self.agent.get(format!("{}/api/v1/items", self.base)))
            .query("limit", query.limit.to_string());
        if let Some(state) = query.state {
            request = request.query("state", state_name(state));
        }
        if let Some(section) = query.section {
            request = request.query("section", section.to_string());
        }
        let (status, body) = self.execute(request.call())?;
        let page: ItemPage = decode(status, &body)?;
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
        let request = self
            .authenticated(self.agent.get(format!("{}/api/v1/items", self.base)))
            .query("q", query)
            .query("limit", limit.to_string());
        let (status, body) = self.execute(request.call())?;
        let page: SearchPage = decode(status, &body)?;
        Ok(page.items)
    }

    /// List every non-archived section in display order.
    ///
    /// # Errors
    ///
    /// Returns the typed API or transport error for the request.
    pub fn sections(&self) -> Result<Vec<Section>, ApiClientError> {
        let (status, body) = self.get("/api/v1/sections")?;
        decode(status, &body)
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
        let request = self.authenticated(self.agent.post(format!(
            "{}/api/v1/sections/{section_id}/{action}",
            self.base
        )));
        let (status, body) = self.execute(request.send_empty())?;
        decode(status, &body)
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
        let request = self
            .agent
            .get(format!("{}/api/v1/runs/{id}", self.base))
            .config()
            .timeout_global(Some(timeout))
            .build();
        let (status, body) = self.execute(self.authenticated(request).call())?;
        decode(status, &body)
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
            section_name: section,
            est_minutes,
        };
        let (status, body) = self.post_json(&format!("/api/v1/items/{id}/triage"), &request)?;
        let response: TriageResponse = decode(status, &body)?;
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

    fn get(&self, path: &str) -> Result<(u16, String), ApiClientError> {
        let request = self.authenticated(self.agent.get(format!("{}{path}", self.base)));
        self.execute(request.call())
    }

    fn post_json(
        &self,
        path: &str,
        body: &impl Serialize,
    ) -> Result<(u16, String), ApiClientError> {
        let body = serde_json::to_string(body).map_err(ApiClientError::Encode)?;
        let request = self
            .authenticated(self.agent.post(format!("{}{path}", self.base)))
            .header("Content-Type", "application/json");
        self.execute(request.send(body))
    }

    fn authenticated<B>(&self, request: ureq::RequestBuilder<B>) -> ureq::RequestBuilder<B> {
        request.header("Authorization", format!("Bearer {}", self.token.expose()))
    }

    fn execute(
        &self,
        result: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
    ) -> Result<(u16, String), ApiClientError> {
        let mut response = result.map_err(|_| ApiClientError::Unreachable {
            base: self.base.clone(),
        })?;
        let status = response.status().as_u16();
        let body =
            response
                .body_mut()
                .read_to_string()
                .map_err(|_| ApiClientError::Unreachable {
                    base: self.base.clone(),
                })?;
        Ok((status, body))
    }
}

fn decode<T: DeserializeOwned>(status: u16, body: &str) -> Result<T, ApiClientError> {
    if !(200..300).contains(&status) {
        return Err(api_error(status, body));
    }
    serde_json::from_str(body).map_err(ApiClientError::Decode)
}

fn api_error(status: u16, body: &str) -> ApiClientError {
    if status == 401 || status == 403 {
        return ApiClientError::Unauthorized;
    }
    if let Ok(envelope) = serde_json::from_str::<ErrorEnvelope>(body) {
        return ApiClientError::Api {
            status,
            code: envelope.error.code,
            message: envelope.error.message,
            details: envelope.error.details,
        };
    }
    ApiClientError::Api {
        status,
        code: format!("http_{status}"),
        message: format!("HTTP {status}"),
        details: None,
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
        let client = ApiClient::new(config.port, token);
        match client.health() {
            Ok(()) => Ok(Self::Http(client)),
            // Only a transport failure selects direct SQLite. Any HTTP response
            // (401/403 token mismatch, 404/500 squatter, decode failure) is surfaced.
            Err(ApiClientError::Unreachable { .. }) => Ok(Self::Direct),
            Err(error) => Err(error.into()),
        }
    }
}

fn agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .proxy(None)
        .timeout_global(Some(timeout))
        .build()
        .into()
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

    use tiny_http::{Response, Server};

    use super::*;

    #[test]
    fn waiting_for_a_run_stops_at_the_deadline() {
        let server = Arc::new(Server::http("127.0.0.1:0").expect("run server"));
        let port = server.server_addr().to_ip().expect("IP listener").port();
        let running = r#"{"id":"run-1","status":"running","proposal_count":0}"#;
        let worker = {
            let server = Arc::clone(&server);
            thread::spawn(move || {
                while let Ok(request) = server.recv() {
                    let _ = request.respond(Response::from_string(running));
                }
            })
        };

        let home = tempfile::tempdir().expect("tempdir");
        let token = Token::load_or_create(home.path()).expect("token");
        let client = ApiClient::new(port, token);
        let run = Run {
            id: "run-1".to_string(),
            status: RunStatus::Running,
            proposal_count: 0,
            log_excerpt: None,
        };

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
}
