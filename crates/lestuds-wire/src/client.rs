//! A small blocking JSON client for the loopback API.
//!
//! Requests carry the bearer token in the `Authorization` header only. Non-2xx
//! responses become [`WireError::Api`] via the error envelope; transport failures
//! become [`WireError::Unreachable`]. The token is held as plain text but the
//! client's `Debug` output redacts it.

use std::{fmt, time::Duration};

use serde::{de::DeserializeOwned, Serialize};

use crate::error::WireError;

/// A blocking client for one API base URL.
pub struct Client {
    base: String,
    bearer: String,
    agent: ureq::Agent,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field("base", &self.base)
            .field("bearer", &"<redacted>")
            .finish_non_exhaustive()
    }
}

/// Build an agent that reports HTTP statuses (not errors), skips proxies and
/// applies `timeout` globally.
fn agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .proxy(None)
        .timeout_global(Some(timeout))
        .build()
        .into()
}

impl Client {
    /// Build a client for `base` (for example `http://127.0.0.1:8765`).
    #[must_use]
    pub fn new(base: impl Into<String>, bearer: impl Into<String>, timeout: Duration) -> Self {
        let base = base.into();
        Self {
            base: base.trim_end_matches('/').to_string(),
            bearer: bearer.into(),
            agent: agent(timeout),
        }
    }

    /// The normalized base URL.
    #[must_use]
    pub fn base(&self) -> &str {
        &self.base
    }

    /// `GET path` with percent-encoded `query` parameters, returning the 2xx body.
    ///
    /// `timeout` overrides the client's default for this request.
    ///
    /// # Errors
    ///
    /// [`WireError::Unreachable`] on transport failure, [`WireError::Api`] for non-2xx.
    pub fn get_text(
        &self,
        path: &str,
        query: &[(&str, String)],
        timeout: Option<Duration>,
    ) -> Result<String, WireError> {
        let mut request = self.agent.get(format!("{}{path}", self.base));
        for (key, value) in query {
            request = request.query(*key, value.as_str());
        }
        if let Some(timeout) = timeout {
            request = request.config().timeout_global(Some(timeout)).build();
        }
        self.finish(self.authenticated(request).call())
    }

    /// `POST path` with `body` encoded as JSON, returning the 2xx body.
    ///
    /// # Errors
    ///
    /// [`WireError::Encode`], [`WireError::Unreachable`] or [`WireError::Api`].
    pub fn post_text(&self, path: &str, body: &impl Serialize) -> Result<String, WireError> {
        let body = serde_json::to_string(body).map_err(WireError::Encode)?;
        let request = self
            .authenticated(self.agent.post(format!("{}{path}", self.base)))
            .header("Content-Type", "application/json");
        self.finish(request.send(body))
    }

    /// `POST path` with no body, returning the 2xx body.
    ///
    /// # Errors
    ///
    /// [`WireError::Unreachable`] or [`WireError::Api`].
    pub fn post_empty_text(&self, path: &str) -> Result<String, WireError> {
        let request = self.authenticated(self.agent.post(format!("{}{path}", self.base)));
        self.finish(request.send_empty())
    }

    /// `GET path` decoded as `T`.
    ///
    /// # Errors
    ///
    /// As [`Client::get_text`], plus [`WireError::Decode`].
    pub fn get_json<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, String)],
        timeout: Option<Duration>,
    ) -> Result<T, WireError> {
        decode(&self.get_text(path, query, timeout)?)
    }

    /// `POST path` with a JSON body, decoded as `T`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_text`], plus [`WireError::Decode`].
    pub fn post_json<T: DeserializeOwned>(
        &self,
        path: &str,
        body: &impl Serialize,
    ) -> Result<T, WireError> {
        decode(&self.post_text(path, body)?)
    }

    /// `POST path` with no body, decoded as `T`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_empty_text`], plus [`WireError::Decode`].
    pub fn post_empty_json<T: DeserializeOwned>(&self, path: &str) -> Result<T, WireError> {
        decode(&self.post_empty_text(path)?)
    }

    /// Unauthenticated `GET path` with its own `timeout`, returning any received
    /// `(status, body)` without mapping non-2xx to an error. Used for health probes,
    /// where a squatter's HTTP response must be told apart from a transport failure.
    ///
    /// # Errors
    ///
    /// [`WireError::Unreachable`] only when no HTTP response was received.
    pub fn probe(&self, path: &str, timeout: Duration) -> Result<(u16, String), WireError> {
        let result = agent(timeout).get(format!("{}{path}", self.base)).call();
        let mut response = result.map_err(|_| self.unreachable())?;
        let status = response.status().as_u16();
        // A received status is never a transport failure, even with a messy body.
        let body = response.body_mut().read_to_string().unwrap_or_default();
        Ok((status, body))
    }

    fn authenticated<B>(&self, request: ureq::RequestBuilder<B>) -> ureq::RequestBuilder<B> {
        request.header("Authorization", format!("Bearer {}", self.bearer))
    }

    fn unreachable(&self) -> WireError {
        WireError::Unreachable {
            base: self.base.clone(),
        }
    }

    fn finish(
        &self,
        result: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
    ) -> Result<String, WireError> {
        let mut response = result.map_err(|_| self.unreachable())?;
        let status = response.status().as_u16();
        let body = response
            .body_mut()
            .read_to_string()
            .map_err(|_| self.unreachable())?;
        if (200..300).contains(&status) {
            Ok(body)
        } else {
            Err(WireError::from_response(status, &body))
        }
    }
}

/// Decode a 2xx body as `T`.
///
/// # Errors
///
/// [`WireError::Decode`] when the body is not the expected shape.
pub fn decode<T: DeserializeOwned>(body: &str) -> Result<T, WireError> {
    serde_json::from_str(body).map_err(WireError::Decode)
}
