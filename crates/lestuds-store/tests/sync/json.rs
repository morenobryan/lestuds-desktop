//! The JSON contract: every request and response shape, and `sync_call` end to end.

use lestuds_store::sync::SyncRequest;
use serde_json::{json, Value};

use crate::support::{inbox_item, store};

fn call(store: &lestuds_store::Store, request: &Value) -> Value {
    let request: SyncRequest = serde_json::from_value(request.clone()).expect("parse request");
    let response = store.sync_call(request).expect("call");
    serde_json::to_value(&response).expect("serialise response")
}

#[test]
fn every_request_parses_from_its_documented_shape() {
    let requests = [
        json!({"call": "status"}),
        json!({"call": "enable"}),
        json!({"call": "disable"}),
        json!({"call": "pending"}),
        json!({"call": "pending", "limit": 10}),
        json!({"call": "pending_ids"}),
        json!({"call": "sent", "acks": [
            {"kind": "item", "id": "a", "modified_at": 5, "system_fields": "AAEC"},
            {"kind": "section", "id": "b", "modified_at": 6}
        ]}),
        json!({"call": "apply", "records": [
            {"kind": "item", "id": "a", "modified_at": 5, "deleted": false, "payload": {}, "system_fields": null},
            {"kind": "content", "id": "a", "modified_at": 0, "deleted": true}
        ]}),
        json!({"call": "failed", "kind": "progress", "id": "a"}),
        json!({"call": "load_state"}),
        json!({"call": "save_state", "state": "AAEC"}),
        json!({"call": "save_state", "state": null}),
        json!({"call": "reset"}),
    ];
    for request in requests {
        let parsed: SyncRequest =
            serde_json::from_value(request.clone()).unwrap_or_else(|e| panic!("{request}: {e}"));
        let back = serde_json::to_value(&parsed).unwrap();
        assert_eq!(back["call"], request["call"]);
    }
}

#[test]
fn status_enable_state_and_reset_answer_as_documented() {
    let (_dir, store) = store();
    assert_eq!(
        call(&store, &json!({"call": "status"})),
        json!({"result": "status", "enabled": false, "pending": 0, "failed": 0, "deferred": 0,
               "has_state": false, "last_sent_at": null, "last_applied_at": null})
    );
    assert_eq!(
        call(&store, &json!({"call": "enable"})),
        json!({"result": "ok"})
    );
    assert_eq!(call(&store, &json!({"call": "status"}))["enabled"], true);
    assert_eq!(
        call(&store, &json!({"call": "save_state", "state": "AAEC"})),
        json!({"result": "ok"})
    );
    assert_eq!(
        call(&store, &json!({"call": "load_state"})),
        json!({"result": "state", "state": "AAEC"})
    );
    assert_eq!(
        call(&store, &json!({"call": "reset"})),
        json!({"result": "ok"})
    );
    assert_eq!(
        call(&store, &json!({"call": "load_state"})),
        json!({"result": "state", "state": null})
    );
    assert_eq!(
        call(&store, &json!({"call": "disable"})),
        json!({"result": "ok"})
    );
}

#[test]
fn pending_and_sent_round_trip_as_documented() {
    let (_dir, store) = store();
    let id = inbox_item(&store, Some("https://example.com/a"), "A").to_string();

    let ids = call(&store, &json!({"call": "pending_ids"}));
    assert_eq!(ids["result"], "pending_ids");
    assert_eq!(ids["ids"].as_array().unwrap().len(), 2);
    assert_eq!(ids["ids"][0]["id"], id);
    assert_eq!(ids["ids"][0]["deleted"], false);

    let pending = call(&store, &json!({"call": "pending", "limit": 50}));
    assert_eq!(pending["result"], "pending");
    let records = pending["records"].as_array().unwrap();
    let item = records.iter().find(|r| r["kind"] == "item").unwrap();
    assert_eq!(item["id"], id);
    assert_eq!(item["deleted"], false);
    assert_eq!(item["payload"]["title"], "A");
    assert_eq!(item["system_fields"], Value::Null);
    assert!(item["modified_at"].as_i64().unwrap() > 1_700_000_000_000);

    let acks: Vec<Value> = records
        .iter()
        .map(|r| json!({"kind": r["kind"], "id": r["id"], "modified_at": r["modified_at"], "system_fields": "AAEC"}))
        .collect();
    assert_eq!(
        call(&store, &json!({"call": "sent", "acks": acks})),
        json!({"result": "ok"})
    );
    assert_eq!(
        call(&store, &json!({"call": "pending_ids"})),
        json!({"result": "pending_ids", "ids": []})
    );
}

#[test]
fn apply_answers_with_counts_and_the_records_the_local_side_won() {
    let (_dir, store) = store();
    let id = inbox_item(&store, Some("https://example.com/a"), "A").to_string();
    let future = i64::MAX / 2;
    let response = call(
        &store,
        &json!({"call": "apply", "records": [
            {"kind": "item", "id": id, "modified_at": 1, "deleted": false,
             "payload": crate::support::item_json("Stale", Some("https://example.com/a"), None)},
            {"kind": "item", "id": crate::support::new_id(), "modified_at": future, "deleted": false,
             "payload": {"title": "no medium"}}
        ]}),
    );
    assert_eq!(response["result"], "applied");
    assert_eq!(response["applied"], 0);
    assert_eq!(response["deferred"], 0);
    assert_eq!(response["dropped"], 1);
    assert_eq!(response["local_won"], json!([{"kind": "item", "id": id}]));
    assert_eq!(response["dropped_records"][0]["kind"], "item");
    assert!(response["dropped_records"][0]["reason"]
        .as_str()
        .unwrap()
        .contains("unreadable"));
}

#[test]
fn failed_answers_ok() {
    let (_dir, store) = store();
    let id = inbox_item(&store, Some("https://example.com/a"), "A").to_string();
    assert_eq!(
        call(&store, &json!({"call": "failed", "kind": "item", "id": id})),
        json!({"result": "ok"})
    );
}
