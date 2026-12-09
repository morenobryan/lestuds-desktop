//! Round-trip guards for each DTO family: serialize, parse back and re-serialize to the
//! same JSON, and pin the wire spellings that other clients (extension, scripts) rely on.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use lestuds_core::{Item, ItemId, Medium, NewItem, Section, SectionId, SectionKind};
use lestuds_wire::{
    AcceptVerdictRequest, AcceptedSuggestion, AcceptedVerdict, CaptureRequest, ContentResponse,
    CreateRunRequest, CreateSectionRequest, ErrorEnvelope, ErrorPayload, FinishRunRequest,
    ItemPage, ReviewQueueDto, ReviewSuggestionDto, ReviewVerdictDto, RunDto, RunKind, RunStatus,
    SearchHit, SearchPage, SubmitAuditRequest, SubmitSuggestionsRequest, SuggestionBatchResponse,
    SuggestionDto, SuggestionInput, SuggestionStatus, TriageRequest, TriageResponse, VerdictAction,
    VerdictBatchResponse, VerdictDto, VerdictGrade, VerdictInput, VerdictStatus, WireError,
};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};
use time::OffsetDateTime;

/// Serialize, parse back, serialize again, and require identical JSON.
fn round_trip<T: Serialize + DeserializeOwned>(value: &T) -> Value {
    let first = serde_json::to_value(value).expect("serialize");
    let parsed: T = serde_json::from_value(first.clone()).expect("deserialize");
    let second = serde_json::to_value(&parsed).expect("re-serialize");
    assert_eq!(first, second);
    first
}

fn at() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_700_000_000).expect("timestamp")
}

fn item() -> Item {
    Item::new(
        ItemId::new(),
        NewItem {
            url: Some("https://example.com/a".to_string()),
            title: "A title".to_string(),
            medium: Medium::Article,
            section_id: None,
            est_minutes: Some(7),
        },
        at(),
    )
    .expect("item")
}

fn section() -> Section {
    Section {
        id: SectionId::new(),
        name: "Rust".to_string(),
        kind: SectionKind::Evergreen,
        position: 1,
        is_focus: false,
        colour: None,
    }
}

fn run() -> RunDto {
    RunDto {
        id: "6f1f6c1e-0000-4000-8000-000000000001".to_string(),
        kind: RunKind::Refresh,
        section_id: SectionId::new(),
        status: RunStatus::Finished,
        started_at: at(),
        finished_at: Some(at()),
        log_excerpt: Some("tail".to_string()),
        proposal_count: 2,
    }
}

fn suggestion() -> SuggestionDto {
    SuggestionDto {
        id: "6f1f6c1e-0000-4000-8000-000000000002".to_string(),
        run_id: "6f1f6c1e-0000-4000-8000-000000000001".to_string(),
        section_id: SectionId::new(),
        url: "https://example.com/s".to_string(),
        title: "Suggested".to_string(),
        medium: Medium::Paper,
        est_minutes: Some(12),
        rationale: "because".to_string(),
        source: None,
        status: SuggestionStatus::Duplicate,
        existing_item_id: Some(ItemId::new()),
        created_at: at(),
    }
}

fn verdict() -> VerdictDto {
    VerdictDto {
        id: "6f1f6c1e-0000-4000-8000-000000000003".to_string(),
        run_id: "6f1f6c1e-0000-4000-8000-000000000001".to_string(),
        item_id: ItemId::new(),
        grade: VerdictGrade::Superseded,
        reason: "newer exists".to_string(),
        replacement_url: Some("https://example.com/new".to_string()),
        proposed_action: VerdictAction::Replace,
        status: VerdictStatus::Pending,
        created_at: at(),
    }
}

#[test]
fn error_envelope_round_trips_and_omits_absent_details() {
    let bare = ErrorEnvelope {
        error: ErrorPayload {
            code: "not_found".to_string(),
            message: "no such item".to_string(),
            details: None,
        },
    };
    assert_eq!(
        round_trip(&bare),
        json!({"error": {"code": "not_found", "message": "no such item"}})
    );
    let detailed = ErrorEnvelope {
        error: ErrorPayload {
            code: "duplicate".to_string(),
            message: "exists".to_string(),
            details: Some(json!({"existing_item_id": "abc"})),
        },
    };
    assert_eq!(
        round_trip(&detailed)["error"]["details"]["existing_item_id"],
        "abc"
    );
}

#[test]
fn error_responses_map_to_the_envelope_or_a_status_fallback() {
    let body = r#"{"error":{"code":"x","message":"m","details":{"k":1}}}"#;
    match WireError::from_response(409, body) {
        WireError::Api {
            status,
            code,
            message,
            details,
        } => {
            assert_eq!((status, code.as_str(), message.as_str()), (409, "x", "m"));
            assert_eq!(details, Some(json!({"k": 1})));
        }
        other => panic!("unexpected {other:?}"),
    }
    match WireError::from_response(502, "<html>") {
        WireError::Api { code, message, .. } => {
            assert_eq!((code.as_str(), message.as_str()), ("http_502", "HTTP 502"));
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn section_and_capture_requests_round_trip() {
    let section = CreateSectionRequest {
        name: "Rust".to_string(),
        kind: Some(SectionKind::Evergreen),
    };
    assert_eq!(round_trip(&section)["kind"], "evergreen");

    let capture = CaptureRequest {
        url: Some("https://example.com".to_string()),
        medium: Some(Medium::Video),
        est_minutes: Some(5),
        section_name: Some("Watch".to_string()),
        ..CaptureRequest::default()
    };
    let value = round_trip(&capture);
    assert_eq!(value["medium"], "video");
    // A body without the optional fields must still parse.
    let sparse: CaptureRequest = serde_json::from_value(json!({"url": "https://e.com"})).unwrap();
    assert_eq!(sparse.title, None);
}

#[test]
fn item_pages_search_pages_and_content_round_trip() {
    let page = ItemPage {
        items: vec![item(), item()],
        next: Some("cursor".to_string()),
    };
    assert_eq!(round_trip(&page)["next"], "cursor");

    let search = SearchPage {
        items: vec![SearchHit {
            item: item(),
            snippet: "…match…".to_string(),
            score: 1.5,
        }],
        next: None,
    };
    let value = round_trip(&search);
    assert_eq!(value["items"][0]["snippet"], "…match…");
    assert_eq!(value["next"], Value::Null);

    let content = ContentResponse {
        html: "<p>x</p>".to_string(),
        text: "x".to_string(),
        word_count: 1,
    };
    assert_eq!(round_trip(&content)["word_count"], 1);
}

#[test]
fn triage_round_trips_with_the_section_flattened_beside_the_item() {
    let request = TriageRequest {
        section_name: Some("Rust".to_string()),
        est_minutes: None,
        ..TriageRequest::default()
    };
    assert_eq!(
        round_trip(&request),
        json!({"section_name": "Rust", "est_minutes": null})
    );

    let response = TriageResponse {
        item: item(),
        section: section(),
    };
    let value = round_trip(&response);
    assert!(value.get("title").is_some(), "item fields sit at the top");
    assert_eq!(value["section"]["name"], "Rust");
}

#[test]
fn run_family_round_trips_and_rejects_unknown_fields() {
    let create = CreateRunRequest {
        kind: "refresh".to_string(),
        section_id: SectionId::new().to_string(),
    };
    round_trip(&create);
    assert!(serde_json::from_value::<CreateRunRequest>(json!({
        "kind": "refresh", "section_id": "s", "extra": 1
    }))
    .is_err());

    let finish: FinishRunRequest =
        serde_json::from_value(json!({"status": "finished"})).expect("defaults apply");
    assert_eq!(finish.proposal_count, 0);
    round_trip(&finish);

    let value = round_trip(&run());
    assert_eq!(value["kind"], "refresh");
    assert_eq!(value["status"], "finished");
    assert!(value["started_at"].as_str().unwrap().ends_with('Z'));

    let mut running = run();
    running.status = RunStatus::Running;
    running.finished_at = None;
    assert_eq!(round_trip(&running)["finished_at"], Value::Null);
}

#[test]
fn suggestion_family_round_trips() {
    let input = SuggestionInput {
        url: "https://example.com".to_string(),
        title: "T".to_string(),
        medium: "article".to_string(),
        est_minutes: Some(3),
        rationale: "why".to_string(),
        source: None,
        discovered_at: None,
    };
    round_trip(&input);
    // The legacy `discovered_at` field is still accepted.
    let with_ts: SuggestionInput = serde_json::from_value(json!({
        "url": "u", "title": "t", "medium": "article", "rationale": "r",
        "discovered_at": "2026-01-01T00:00:00Z"
    }))
    .unwrap();
    assert_eq!(
        with_ts.discovered_at.as_deref(),
        Some("2026-01-01T00:00:00Z")
    );

    round_trip(&SubmitSuggestionsRequest {
        run_id: None,
        section_id: Some("s".to_string()),
        items: vec![input],
    });
    let batch = SuggestionBatchResponse {
        items: vec![suggestion()],
    };
    assert_eq!(round_trip(&batch)["items"][0]["status"], "duplicate");
    round_trip(&AcceptedSuggestion {
        item_id: ItemId::new(),
    });
}

#[test]
fn verdict_family_round_trips() {
    let input = VerdictInput {
        item_id: ItemId::new().to_string(),
        grade: "dated".to_string(),
        reason: "old".to_string(),
        replacement_url: None,
        proposed_action: "archive".to_string(),
    };
    round_trip(&input);
    round_trip(&SubmitAuditRequest {
        run_id: "r".to_string(),
        verdicts: vec![input],
    });
    let batch = VerdictBatchResponse {
        items: vec![verdict()],
    };
    let value = round_trip(&batch);
    assert_eq!(value["items"][0]["grade"], "superseded");
    assert_eq!(value["items"][0]["proposed_action"], "replace");
    assert_eq!(value["items"][0]["status"], "pending");

    assert!(!AcceptVerdictRequest::default().confirm);
    round_trip(&AcceptVerdictRequest { confirm: true });
    assert_eq!(
        round_trip(&AcceptedVerdict { item_id: None })["item_id"],
        Value::Null
    );
}

#[test]
fn review_queue_flattens_suggestions_and_verdicts() {
    let queue = ReviewQueueDto {
        suggestions: vec![ReviewSuggestionDto {
            suggestion: suggestion(),
            section_name: Some("Rust".to_string()),
            existing_item_title: None,
        }],
        verdicts: vec![ReviewVerdictDto {
            verdict: verdict(),
            section_name: None,
            item_title: Some("Old".to_string()),
        }],
    };
    let value = round_trip(&queue);
    assert_eq!(value["suggestions"][0]["title"], "Suggested");
    assert_eq!(value["suggestions"][0]["section_name"], "Rust");
    assert_eq!(value["verdicts"][0]["item_title"], "Old");
    assert_eq!(value["verdicts"][0]["grade"], "superseded");
}
