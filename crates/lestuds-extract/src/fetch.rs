//! Bounded HTTP fetching.
//!
//! [`HttpFetcher`] is the network edge of the crate. It accepts only http(s) URLs, follows
//! redirects, applies a timeout and refuses responses larger than the configured byte cap.
//! The [`Fetcher`] trait is deliberately object-safe so the worker can be handed any fetcher
//! (including a test double) as `&dyn Fetcher`.

use std::fmt;
use std::io::{self, Read};
use std::sync::OnceLock;
use std::time::Duration;

use ureq::{Agent, ResponseExt};
use url::Url;

/// Byte and time budgets applied to a single fetch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Maximum number of body bytes accepted. One extra byte is read to detect overflow.
    pub max_bytes: usize,
    /// Total deadline for the fetch, including redirects and the response body.
    pub timeout: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_bytes: 5 * 1024 * 1024,
            timeout: Duration::from_secs(15),
        }
    }
}

/// A successfully fetched response, after any redirects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched {
    /// The URL that produced the response, which may differ from the requested one.
    pub final_url: String,
    /// The response's raw `Content-Type` header, empty when absent.
    pub content_type: String,
    /// The response body, bounded by [`Limits::max_bytes`].
    pub body: Vec<u8>,
}

/// Failures while fetching a URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchError {
    /// The body exceeded [`Limits::max_bytes`].
    TooLarge,
    /// A connection or read timed out.
    Timeout,
    /// A non-success HTTP status was returned.
    Status(u16),
    /// A transport or protocol failure, with a human-readable detail.
    Network(String),
    /// The URL scheme was not http or https.
    UnsupportedScheme,
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge => f.write_str("response body exceeds the byte limit"),
            Self::Timeout => f.write_str("fetch timed out"),
            Self::Status(code) => write!(f, "unexpected HTTP status {code}"),
            Self::Network(detail) => write!(f, "network error: {detail}"),
            Self::UnsupportedScheme => f.write_str("unsupported URL scheme"),
        }
    }
}

impl std::error::Error for FetchError {}

/// Object-safe source of fetched bytes.
pub trait Fetcher {
    /// Fetch `url`, honouring `limits`.
    ///
    /// # Errors
    ///
    /// Returns a [`FetchError`] for unsupported schemes, timeouts, bad statuses, oversized
    /// bodies and transport failures.
    fn fetch(&self, url: &str, limits: &Limits) -> Result<Fetched, FetchError>;
}

/// HTTP fetcher backed by `ureq`, with redirect following and bounded reads.
#[derive(Debug, Default, Clone, Copy)]
pub struct HttpFetcher;

impl HttpFetcher {
    /// Create a fetcher with no stored state.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

/// The one agent every fetch shares, so connections and TLS sessions are reused.
///
/// The per-fetch deadline is applied to each request, not baked into the agent.
fn shared_agent() -> &'static Agent {
    static AGENT: OnceLock<Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        // ureq treats 4xx/5xx as errors by default; we want the status code ourselves.
        let config = Agent::config_builder().http_status_as_error(false).build();
        Agent::new_with_config(config)
    })
}

impl Fetcher for HttpFetcher {
    fn fetch(&self, url: &str, limits: &Limits) -> Result<Fetched, FetchError> {
        reject_non_http(url)?;

        let response = shared_agent()
            .get(url)
            .config()
            .timeout_global(Some(limits.timeout))
            .build()
            .call()
            .map_err(map_ureq_error)?;
        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(FetchError::Status(status));
        }

        let final_url = response.get_uri().to_string();
        let content_type = response
            .headers()
            .get(ureq::http::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned();

        // A truthful Content-Length lets us fail before reading anything at all.
        let declared_length = response
            .headers()
            .get(ureq::http::header::CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<usize>().ok());
        if declared_length.is_some_and(|length| length > limits.max_bytes) {
            return Err(FetchError::TooLarge);
        }

        // Read at most one byte beyond the cap: enough to tell "exactly at the limit" from
        // "over the limit" without ever buffering an unbounded response.
        let read_limit = u64::try_from(limits.max_bytes.saturating_add(1)).unwrap_or(u64::MAX);
        let mut body = Vec::new();
        response
            .into_body()
            .into_reader()
            .take(read_limit)
            .read_to_end(&mut body)
            .map_err(|error| map_io_error(&error))?;
        if body.len() > limits.max_bytes {
            return Err(FetchError::TooLarge);
        }

        Ok(Fetched {
            final_url,
            content_type,
            body,
        })
    }
}

/// Validate the scheme before any socket is opened.
fn reject_non_http(url: &str) -> Result<(), FetchError> {
    let parsed = Url::parse(url).map_err(|_| FetchError::UnsupportedScheme)?;
    if matches!(parsed.scheme(), "http" | "https") {
        Ok(())
    } else {
        Err(FetchError::UnsupportedScheme)
    }
}

fn map_ureq_error(error: ureq::Error) -> FetchError {
    match error {
        ureq::Error::StatusCode(code) => FetchError::Status(code),
        ureq::Error::Timeout(_) => FetchError::Timeout,
        ureq::Error::Io(io_error) if io_error.kind() == io::ErrorKind::TimedOut => {
            FetchError::Timeout
        }
        other => FetchError::Network(other.to_string()),
    }
}

fn map_io_error(error: &io::Error) -> FetchError {
    if error.kind() == io::ErrorKind::TimedOut {
        FetchError::Timeout
    } else {
        FetchError::Network(error.to_string())
    }
}
