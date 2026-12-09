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
use serde_json::Value;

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
#[allow(clippy::unwrap_used)]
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
    fn only_apply_and_reset_change_data() {
        assert!(changes_data(&json!({"type": "apply", "records": []})));
        assert!(changes_data(&json!({"type": "reset"})));
        assert!(!changes_data(&json!({"type": "pending", "limit": 10})));
        assert!(!changes_data(&json!("apply")));
    }
}
