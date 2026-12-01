//! A minimal blocking JSON client for the loopback API.
//!
//! The MCP server runs on a thread per stdio session and only needs small,
//! synchronous request/response calls, so this deliberately mirrors the CLI's
//! `ureq` usage instead of depending on the CLI crate. The bearer token lives in
//! [`lestuds_store::config::Token`], whose `Debug` output is redacted, and it is
//! only ever placed in the `Authorization` header.

use std::time::Duration;

use lestuds_store::config::Token;
use serde_json::{json, Value};

/// Global timeout for one API request.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// A typed failure from the loopback API.
///
/// No variant carries the bearer token; [`ApiError::tool_message`] is safe to
/// return to an MCP client.
#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    /// The API did not answer (connection refused, timeout or a broken body).
    #[error("the local API at {base} is unreachable")]
    Unreachable {
        /// Loopback base URL that was contacted.
        base: String,
    },

    /// The API returned a non-success response with its stable error envelope.
    #[error("API error {status} ({code}): {message}")]
    Api {
        /// HTTP status code.
        status: u16,
        /// Stable error code from the envelope.
        code: String,
        /// Human-readable message.
        message: String,
        /// Optional structured details, such as `existing_item_id`.
        details: Option<Value>,
    },

    /// A success response body was not JSON.
    #[error("could not decode the API response: {0}")]
    Decode(#[source] serde_json::Error),

    /// A request payload could not be encoded as JSON.
    #[error("could not encode the API request: {0}")]
    Encode(#[source] serde_json::Error),
}

impl ApiError {
    /// A one-line, token-free message suitable for an MCP tool result.
    #[must_use]
    pub fn tool_message(&self) -> String {
        match self {
            Self::Unreachable { base } => {
                format!("the local API at {base} is unreachable; start lestuds or lestuds serve")
            }
            Self::Api {
                status,
                code,
                message,
                details,
            } => {
                let suffix = details
                    .as_ref()
                    .map_or_else(String::new, |details| format!(" (details: {details})"));
                format!("API error {status} ({code}): {message}{suffix}")
            }
            Self::Decode(error) => format!("could not decode the API response: {error}"),
            Self::Encode(error) => format!("could not encode the API request: {error}"),
        }
    }
}

/// A blocking client for the configured loopback API.
#[derive(Debug)]
pub struct ApiClient {
    base: String,
    token: Token,
    agent: ureq::Agent,
}

impl ApiClient {
    /// Build a client for `base` (`http://127.0.0.1:<port>`) and the shared token.
    #[must_use]
    pub fn new(base: impl Into<String>, token: Token) -> Self {
        let base = base.into();
        Self {
            base: base.trim_end_matches('/').to_string(),
            token,
            agent: ureq::Agent::config_builder()
                .http_status_as_error(false)
                .proxy(None)
                .timeout_global(Some(REQUEST_TIMEOUT))
                .build()
                .into(),
        }
    }

    /// `GET path`.
    ///
    /// # Errors
    ///
    /// Returns [`ApiError`] for transport, HTTP or decode failures.
    pub fn get(&self, path: &str) -> Result<Value, ApiError> {
        self.get_query(path, &[])
    }

    /// `GET path` with percent-encoded query parameters.
    ///
    /// # Errors
    ///
    /// Returns [`ApiError`] for transport, HTTP or decode failures.
    pub fn get_query(&self, path: &str, query: &[(&str, String)]) -> Result<Value, ApiError> {
        let mut request = self.agent.get(format!("{}{path}", self.base));
        for (key, value) in query {
            request = request.query(*key, value.as_str());
        }
        self.execute(self.authenticated(request).call())
    }

    /// `POST path` with a JSON body.
    ///
    /// # Errors
    ///
    /// Returns [`ApiError`] for encoding, transport, HTTP or decode failures.
    pub fn post(&self, path: &str, body: &Value) -> Result<Value, ApiError> {
        let body = serde_json::to_string(body).map_err(ApiError::Encode)?;
        let request = self
            .authenticated(self.agent.post(format!("{}{path}", self.base)))
            .header("Content-Type", "application/json");
        self.execute(request.send(body))
    }

    /// `POST path` with an empty JSON object.
    ///
    /// # Errors
    ///
    /// Returns [`ApiError`] for transport, HTTP or decode failures.
    pub fn post_empty(&self, path: &str) -> Result<Value, ApiError> {
        self.post(path, &json!({}))
    }

    fn authenticated<B>(&self, request: ureq::RequestBuilder<B>) -> ureq::RequestBuilder<B> {
        request.header("Authorization", format!("Bearer {}", self.token.expose()))
    }

    fn execute(
        &self,
        result: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
    ) -> Result<Value, ApiError> {
        let mut response = result.map_err(|_| ApiError::Unreachable {
            base: self.base.clone(),
        })?;
        let status = response.status().as_u16();
        let body = response
            .body_mut()
            .read_to_string()
            .map_err(|_| ApiError::Unreachable {
                base: self.base.clone(),
            })?;
        if !(200..300).contains(&status) {
            return Err(api_error(status, &body));
        }
        if body.trim().is_empty() {
            return Ok(json!({"ok": true}));
        }
        serde_json::from_str(&body).map_err(ApiError::Decode)
    }
}

fn api_error(status: u16, body: &str) -> ApiError {
    #[derive(serde::Deserialize)]
    struct Envelope {
        error: Payload,
    }

    #[derive(serde::Deserialize)]
    struct Payload {
        code: String,
        message: String,
        #[serde(default)]
        details: Option<Value>,
    }

    if let Ok(Envelope { error }) = serde_json::from_str::<Envelope>(body) {
        return ApiError::Api {
            status,
            code: error.code,
            message: error.message,
            details: error.details,
        };
    }
    ApiError::Api {
        status,
        code: format!("http_{status}"),
        message: format!("HTTP {status}"),
        details: None,
    }
}
