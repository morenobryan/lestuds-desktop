//! The one place both C ABIs (`lestuds-ffi` on the Mac, `lestuds-mobile` on the
//! iPhone) hand a sync request to the store.
//!
//! Requests are `lestuds_store::sync::SyncRequest` JSON (tagged by `call`); answers
//! are `SyncResponse` JSON (tagged by `result`). Nothing else in the workspace names
//! the sync API.

use lestuds_store::sync::SyncRequest;
use lestuds_store::Store;
use serde::Deserialize;
use serde_json::{json, Value};

/// Run one sync request (the JSON object `SyncRequest` serialises to) against `store`.
///
/// # Errors
///
/// Returns the failure text, which the callers wrap into their own error shape.
pub fn call(store: &Store, request: &Value) -> Result<Value, String> {
    let request = SyncRequest::deserialize(request)
        .map_err(|error| format!("invalid sync request: {error}"))?;
    let response = store
        .sync_call(request)
        .map_err(|error| error.to_string())?;
    serde_json::to_value(response).map_err(|error| error.to_string())
}

/// [`call`] over JSON text, answering with the envelope both C ABIs return.
///
/// The answer is `{"type":"sync","response":<the sync response>}` on success, and
/// `{"type":"error","message":"…"}` when the text is not JSON or the call fails. The
/// iPhone core's `Response::Sync` serialises to the same envelope.
#[must_use]
pub fn call_json(store: &Store, request: &str) -> String {
    let answer = serde_json::from_str::<Value>(request)
        .map_err(|error| format!("invalid request: {error}"))
        .and_then(|request| call(store, &request));
    match answer {
        Ok(response) => json!({"type": "sync", "response": response}),
        Err(message) => json!({"type": "error", "message": message}),
    }
    .to_string()
}

/// Whether `request` may have changed library data, so a core fires its change
/// callback after it succeeds. Applying remote records and resetting are the writers.
#[must_use]
pub fn changes_data(request: &Value) -> bool {
    request
        .get("call")
        .and_then(Value::as_str)
        .is_some_and(|kind| matches!(kind, "apply" | "reset" | "disable"))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A migrated file-backed store: the in-memory database is shared across tests.
    fn store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("lestuds.db")).unwrap();
        store.migrate().unwrap();
        (dir, store)
    }

    #[test]
    fn status_reaches_the_store() {
        let (_dir, store) = store();
        let answer = call(&store, &json!({"call": "status"})).unwrap();
        assert_eq!(answer["result"], "status");
        assert_eq!(answer["enabled"], false);
    }

    #[test]
    fn call_json_wraps_answers_and_failures() {
        let (_dir, store) = store();
        let ok: Value = serde_json::from_str(&call_json(&store, r#"{"call":"enable"}"#)).unwrap();
        assert_eq!(ok, json!({"type": "sync", "response": {"result": "ok"}}));
        let unknown: Value =
            serde_json::from_str(&call_json(&store, r#"{"call":"nope"}"#)).unwrap();
        assert_eq!(unknown["type"], "error");
        let broken: Value = serde_json::from_str(&call_json(&store, "{")).unwrap();
        assert_eq!(broken["type"], "error");
        assert!(broken["message"]
            .as_str()
            .unwrap()
            .starts_with("invalid request"));
    }

    #[test]
    fn only_writing_calls_change_data() {
        assert!(changes_data(&json!({"call": "apply", "records": []})));
        assert!(changes_data(&json!({"call": "reset"})));
        assert!(changes_data(&json!({"call": "disable"})));
        assert!(!changes_data(&json!({"call": "pending", "limit": 10})));
        assert!(!changes_data(&json!("apply")));
    }
}
