//! Line-delimited JSON-RPC 2.0 over a reader/writer pair (stdin/stdout in production).
//!
//! One JSON value per line, one response line per request, and no responses for
//! notifications. Protocol failures become JSON-RPC errors; API failures become
//! MCP tool results with `isError: true`. Nothing is written to stdout except
//! protocol responses.

use std::io::{self, BufRead, Write};

use serde_json::{json, Value};

use crate::{
    jsonrpc::{failure, success, RpcError},
    tools::{ToolError, ToolRegistry},
};

/// The MCP protocol version this server implements.
pub const PROTOCOL_VERSION: &str = "2024-11-05";

/// The stdio MCP server.
#[derive(Debug)]
pub struct McpServer {
    registry: ToolRegistry,
}

impl McpServer {
    /// Build a server over `registry`.
    #[must_use]
    pub const fn new(registry: ToolRegistry) -> Self {
        Self { registry }
    }

    /// Serve requests from `input` until EOF, writing responses to `output`.
    ///
    /// Blank lines are ignored. A malformed line is answered with a parse error
    /// and does not stop the session.
    ///
    /// # Errors
    ///
    /// Returns an I/O error when reading, encoding or writing a response fails.
    pub fn serve<R: BufRead, W: Write>(&self, mut input: R, mut output: W) -> io::Result<()> {
        let mut buffer = Vec::new();
        loop {
            buffer.clear();
            let read = input.read_until(b'\n', &mut buffer)?;
            if read == 0 {
                return Ok(());
            }
            let line = String::from_utf8_lossy(&buffer);
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let Some(response) = self.handle(line) else {
                continue;
            };
            let encoded = serde_json::to_string(&response).map_err(io::Error::other)?;
            output.write_all(encoded.as_bytes())?;
            output.write_all(b"\n")?;
            output.flush()?;
        }
    }

    fn handle(&self, line: &str) -> Option<Value> {
        let value: Value = match serde_json::from_str(line) {
            Ok(value) => value,
            Err(_) => return Some(failure(&Value::Null, &RpcError::Parse)),
        };
        if let Value::Array(batch) = value {
            return self.handle_batch(&batch);
        }
        self.handle_request(&value)
    }

    fn handle_batch(&self, batch: &[Value]) -> Option<Value> {
        if batch.is_empty() {
            return Some(failure(&Value::Null, &RpcError::InvalidRequest));
        }
        let responses = batch
            .iter()
            .filter_map(|request| self.handle_request(request))
            .collect::<Vec<_>>();
        if responses.is_empty() {
            None
        } else {
            Some(Value::Array(responses))
        }
    }

    fn handle_request(&self, value: &Value) -> Option<Value> {
        let Some(request) = value.as_object() else {
            return Some(failure(&Value::Null, &RpcError::InvalidRequest));
        };
        let id = request.get("id").cloned();
        if let Some(id) = &id {
            // JSON-RPC ids are strings, numbers or null. An object or array cannot
            // be echoed back safely, so the response uses a null id.
            if !(id.is_string() || id.is_number() || id.is_null()) {
                return Some(failure(&Value::Null, &RpcError::InvalidRequest));
            }
        }
        // A request without an id is a notification. The server never replies to
        // one, even when its method or version is malformed.
        let response_id = id?;
        if request.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            return Some(failure(&response_id, &RpcError::InvalidRequest));
        }
        let Some(method) = request.get("method").and_then(Value::as_str) else {
            return Some(failure(&response_id, &RpcError::InvalidRequest));
        };

        let params = request.get("params").cloned().unwrap_or(Value::Null);
        Some(match method {
            "initialize" => success(&response_id, &initialize_result()),
            "ping" | "notifications/initialized" => success(&response_id, &json!({})),
            "tools/list" => success(&response_id, &json!({"tools": self.registry.definitions()})),
            "tools/call" => self.call_tool(&response_id, &params),
            other => failure(&response_id, &RpcError::MethodNotFound(other.to_string())),
        })
    }

    fn call_tool(&self, id: &Value, params: &Value) -> Value {
        let Some(params) = params.as_object() else {
            return failure(
                id,
                &RpcError::InvalidParams("params must be an object".to_string()),
            );
        };
        let Some(name) = params
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())
        else {
            return failure(
                id,
                &RpcError::InvalidParams("tools/call requires a tool name".to_string()),
            );
        };
        let arguments = match params.get("arguments") {
            Some(Value::Null) | None => json!({}),
            Some(arguments) => arguments.clone(),
        };
        match self.registry.call(name, &arguments) {
            Ok(value) => success(
                id,
                &json!({
                    "content": [{"type": "text", "text": value.to_string()}],
                    "isError": false,
                }),
            ),
            Err(ToolError::InvalidParams(detail)) => failure(id, &RpcError::InvalidParams(detail)),
            Err(ToolError::Api(error)) => success(
                id,
                &json!({
                    "content": [{"type": "text", "text": error.tool_message()}],
                    "isError": true,
                }),
            ),
        }
    }
}

fn initialize_result() -> Value {
    json!({
        "protocolVersion": PROTOCOL_VERSION,
        "capabilities": {"tools": {}},
        "serverInfo": {
            "name": "lestuds-mcp",
            "version": env!("CARGO_PKG_VERSION"),
        },
        "instructions": "Read and propose from the local lestuds API. Review actions are \
                         opt-in through allow_review_actions in config.json.",
    })
}
