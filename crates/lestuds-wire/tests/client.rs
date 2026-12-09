//! The blocking client against a throwaway `tiny_http` server.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::{sync::Arc, thread, time::Duration};

use lestuds_wire::{Client, WireError};
use serde_json::{json, Value};
use tiny_http::{Header, Response, Server};

type Seen = Vec<(String, String, Option<String>, String)>;

/// Serve `replies` (status, body) in order, recording each request's
/// `(method, url, authorization, body)`.
fn serve(replies: Vec<(u16, &'static str)>) -> (String, thread::JoinHandle<Seen>) {
    let server = Arc::new(Server::http("127.0.0.1:0").expect("server"));
    let port = server.server_addr().to_ip().expect("ip").port();
    let handle = thread::spawn(move || {
        let mut seen = Vec::new();
        for (status, body) in replies {
            let mut request = server.recv().expect("request");
            let auth = request
                .headers()
                .iter()
                .find(|header| header.field.equiv("Authorization"))
                .map(|header| header.value.to_string());
            let mut text = String::new();
            std::io::Read::read_to_string(request.as_reader(), &mut text).unwrap();
            seen.push((
                request.method().to_string(),
                request.url().to_string(),
                auth,
                text,
            ));
            let response = Response::from_string(body)
                .with_status_code(status)
                .with_header(
                    Header::from_bytes("Content-Type", "application/json").expect("header"),
                );
            request.respond(response).expect("respond");
        }
        seen
    });
    (format!("http://127.0.0.1:{port}"), handle)
}

#[test]
fn requests_carry_the_bearer_and_decode_success_bodies() {
    let (base, handle) = serve(vec![(200, r#"{"a":1}"#), (201, r#"{"b":2}"#), (200, "{}")]);
    let client = Client::new(format!("{base}/"), "secret-token", Duration::from_secs(5));
    assert_eq!(client.base(), base);

    let got: Value = client
        .get_json("/api/v1/x", &[("q", "a b&c".to_string())], None)
        .unwrap();
    assert_eq!(got, json!({"a": 1}));
    let posted: Value = client.post_json("/api/v1/y", &json!({"k": "v"})).unwrap();
    assert_eq!(posted, json!({"b": 2}));
    client.post_empty_text("/api/v1/z").unwrap();

    let seen = handle.join().unwrap();
    assert_eq!(seen[0].0, "GET");
    assert_eq!(seen[0].1, "/api/v1/x?q=a%20b%26c");
    assert_eq!(seen[0].2.as_deref(), Some("Bearer secret-token"));
    assert_eq!(seen[1].0, "POST");
    assert_eq!(seen[1].3, r#"{"k":"v"}"#);
    assert_eq!(seen[2].3, "");
}

#[test]
fn non_success_maps_to_the_envelope_or_a_status_fallback() {
    let (base, handle) = serve(vec![
        (
            409,
            r#"{"error":{"code":"duplicate","message":"exists","details":{"existing_item_id":"i"}}}"#,
        ),
        (500, "not json"),
    ]);
    let client = Client::new(base, "t", Duration::from_secs(5));

    match client.get_text("/a", &[], None).unwrap_err() {
        WireError::Api {
            status,
            code,
            details,
            ..
        } => {
            assert_eq!((status, code.as_str()), (409, "duplicate"));
            assert_eq!(details.unwrap()["existing_item_id"], "i");
        }
        other => panic!("unexpected {other:?}"),
    }
    match client.get_text("/b", &[], None).unwrap_err() {
        WireError::Api { status, code, .. } => {
            assert_eq!((status, code.as_str()), (500, "http_500"));
        }
        other => panic!("unexpected {other:?}"),
    }
    handle.join().unwrap();
}

#[test]
fn a_bad_success_body_is_a_decode_error_and_a_closed_port_is_unreachable() {
    let (base, handle) = serve(vec![(200, "not json")]);
    let client = Client::new(base, "t", Duration::from_secs(5));
    assert!(matches!(
        client.get_json::<Value>("/a", &[], None),
        Err(WireError::Decode(_))
    ));
    handle.join().unwrap();

    let dead = Client::new("http://127.0.0.1:1", "t", Duration::from_millis(500));
    assert!(matches!(
        dead.get_text("/a", &[], None),
        Err(WireError::Unreachable { .. })
    ));
    assert!(matches!(
        dead.probe("/a", Duration::from_millis(250)),
        Err(WireError::Unreachable { .. })
    ));
}

#[test]
fn probe_reports_any_status_and_debug_redacts_the_token() {
    let (base, handle) = serve(vec![(503, "squatter")]);
    let client = Client::new(base, "super-secret", Duration::from_secs(5));
    assert_eq!(
        client
            .probe("/api/v1/health", Duration::from_secs(1))
            .unwrap(),
        (503, "squatter".to_string())
    );
    let seen = handle.join().unwrap();
    assert_eq!(seen[0].2, None, "the probe is unauthenticated");
    assert!(!format!("{client:?}").contains("super-secret"));
}
