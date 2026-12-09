//! The stable error envelope and the client-side error type.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The JSON error envelope: `{"error":{"code","message","details"?}}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorEnvelope {
    /// The error body.
    pub error: ErrorPayload,
}

/// The inner body of an [`ErrorEnvelope`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorPayload {
    /// Stable machine-readable code.
    pub code: String,
    /// Human-readable message.
    pub message: String,
    /// Optional structured details, such as `existing_item_id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
}

/// A typed failure from a wire client call. No variant carries the bearer token.
#[derive(Debug, thiserror::Error)]
pub enum WireError {
    /// The API did not answer (connection refused, timeout or a broken body).
    #[error("the local API at {base} is unreachable")]
    Unreachable {
        /// Loopback base URL that was contacted.
        base: String,
    },

    /// The API returned a non-success response, with its envelope when it had one.
    #[error("API error {status} ({code}): {message}")]
    Api {
        /// HTTP status code.
        status: u16,
        /// Stable error code from the envelope, or `http_<status>`.
        code: String,
        /// Human-readable message.
        message: String,
        /// Optional structured details.
        details: Option<Value>,
    },

    /// A success response body was not the expected JSON shape.
    #[error("could not decode the API response: {0}")]
    Decode(#[source] serde_json::Error),

    /// A request payload could not be encoded as JSON.
    #[error("could not encode the API request: {0}")]
    Encode(#[source] serde_json::Error),
}

impl WireError {
    /// Map a non-2xx `status` and its `body` to [`WireError::Api`].
    ///
    /// A body that is not the envelope yields `http_<status>` / `HTTP <status>`.
    #[must_use]
    pub fn from_response(status: u16, body: &str) -> Self {
        if let Ok(ErrorEnvelope { error }) = serde_json::from_str::<ErrorEnvelope>(body) {
            return Self::Api {
                status,
                code: error.code,
                message: error.message,
                details: error.details,
            };
        }
        Self::Api {
            status,
            code: format!("http_{status}"),
            message: format!("HTTP {status}"),
            details: None,
        }
    }
}
