//! The one place both C ABIs (`lestuds-ffi` on the Mac, `lestuds-mobile` on the
//! iPhone) hand a sync request to the store.
//!
//! The store's sync API (`lestuds_store::sync`, a `Store::sync_call(SyncRequest) ->
//! Result<SyncResponse, StoreError>` JSON contract) lands in a separate change. Until
//! it is wired, this function answers every request with [`UNAVAILABLE`]. When it
//! lands, replace the body of [`call`] with a deserialise, `store.sync_call`, serialise
//! round trip and keep [`changes_data`] in step with the request kinds that write.
//! Nothing else in the workspace names the sync API.

use lestuds_store::Store;
use serde_json::{json, Value};

/// The error text while the store has no sync API.
pub const UNAVAILABLE: &str = "sync unavailable";

/// Run one sync request (the JSON object `SyncRequest` serialises to) against `store`.
///
/// # Errors
///
/// Returns the failure text, which the callers wrap into their own error shape.
pub fn call(store: &Store, request: &Value) -> Result<Value, String> {
    let _ = (store, request);
    Err(UNAVAILABLE.to_owned())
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
        .get("type")
        .and_then(Value::as_str)
        .is_some_and(|kind| matches!(kind, "apply" | "reset"))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_stub_reports_unavailable() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(
            call(&store, &json!({"type": "status"})).unwrap_err(),
            UNAVAILABLE
        );
    }

    #[test]
    fn call_json_wraps_failures_in_the_error_envelope() {
        let store = Store::open_in_memory().unwrap();
        let unavailable: Value =
            serde_json::from_str(&call_json(&store, r#"{"type":"status"}"#)).unwrap();
        assert_eq!(
            unavailable,
            json!({"type": "error", "message": UNAVAILABLE})
        );
        let broken: Value = serde_json::from_str(&call_json(&store, "{")).unwrap();
        assert_eq!(broken["type"], "error");
        assert!(broken["message"]
            .as_str()
            .unwrap()
            .starts_with("invalid request"));
    }

    #[test]
    fn only_apply_and_reset_change_data() {
        assert!(changes_data(&json!({"type": "apply", "records": []})));
        assert!(changes_data(&json!({"type": "reset"})));
        assert!(!changes_data(&json!({"type": "pending", "limit": 10})));
        assert!(!changes_data(&json!("apply")));
    }
}
