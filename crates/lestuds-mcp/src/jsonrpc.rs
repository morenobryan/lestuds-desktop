//! JSON-RPC 2.0 envelopes for the stdio MCP transport.

use serde_json::{json, Value};

/// The JSON-RPC version string every envelope carries.
pub const VERSION: &str = "2.0";

/// A protocol-level JSON-RPC failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RpcError {
    /// The line was not valid JSON.
    Parse,
    /// The JSON value was not a valid JSON-RPC request.
    InvalidRequest,
    /// The method is not implemented.
    MethodNotFound(String),
    /// The params did not match the method's contract.
    InvalidParams(String),
    /// An unexpected server failure occurred.
    Internal(String),
}

impl RpcError {
    /// The JSON-RPC error code.
    #[must_use]
    pub const fn code(&self) -> i64 {
        match self {
            Self::Parse => -32_700,
            Self::InvalidRequest => -32_600,
            Self::MethodNotFound(_) => -32_601,
            Self::InvalidParams(_) => -32_602,
            Self::Internal(_) => -32_603,
        }
    }

    /// The human-readable error message.
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::Parse => "Parse error".to_string(),
            Self::InvalidRequest => "Invalid request".to_string(),
            Self::MethodNotFound(method) => format!("Method not found: {method}"),
            Self::InvalidParams(detail) => format!("Invalid params: {detail}"),
            Self::Internal(detail) => format!("Internal error: {detail}"),
        }
    }
}

/// Build a successful JSON-RPC response.
#[must_use]
pub fn success(id: &Value, result: &Value) -> Value {
    json!({
        "jsonrpc": VERSION,
        "id": id,
        "result": result,
    })
}

/// Build a JSON-RPC error response.
#[must_use]
pub fn failure(id: &Value, error: &RpcError) -> Value {
    json!({
        "jsonrpc": VERSION,
        "id": id,
        "error": {
            "code": error.code(),
            "message": error.message(),
        },
    })
}
