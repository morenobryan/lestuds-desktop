#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use lestuds_core::*;
use time::format_description::well_known::Rfc3339;

fn ts(s: &str) -> time::OffsetDateTime {
    time::OffsetDateTime::parse(s, &Rfc3339).expect("timestamp")
}

#[test]
fn new_item_without_section_lands_in_inbox() {
    let item = Item::new(
        ItemId::new(),
        NewItem {
            url: Some("https://example.com/a".into()),
            title: "A".into(),
            medium: Medium::Article,
            section_id: None,
            est_minutes: None,
        },
        ts("2026-11-25T10:00:00Z"),
    )
    .expect("valid item");
    assert_eq!(item.state, ItemState::Inbox);
    assert_eq!(item.progress, 0.0);
    assert_eq!(item.extraction_status, ExtractionStatus::Pending);
}

#[test]
fn new_item_with_section_is_queued() {
    let item = Item::new(
        ItemId::new(),
        NewItem {
            url: Some("https://example.com/a".into()),
            title: "A".into(),
            medium: Medium::Article,
            section_id: Some(SectionId::new()),
            est_minutes: None,
        },
        ts("2026-11-25T10:00:00Z"),
    )
    .expect("valid item");
    assert_eq!(item.state, ItemState::Queued);
    assert_eq!(item.progress, 0.0);
    assert_eq!(item.extraction_status, ExtractionStatus::Pending);
}

#[test]
fn url_is_required_for_consumable_media() {
    let result = Item::new(
        ItemId::new(),
        NewItem {
            url: None,
            title: "A".into(),
            medium: Medium::Video,
            section_id: None,
            est_minutes: None,
        },
        ts("2026-11-25T10:00:00Z"),
    );
    assert!(matches!(result, Err(ItemError::UrlRequired)));
}

#[test]
fn blank_title_is_rejected() {
    let result = Item::new(
        ItemId::new(),
        NewItem {
            url: Some("https://example.com/a".into()),
            title: "   ".into(),
            medium: Medium::Article,
            section_id: None,
            est_minutes: None,
        },
        ts("2026-11-25T10:00:00Z"),
    );
    assert!(matches!(result, Err(ItemError::EmptyTitle)));
}

#[test]
fn item_round_trips_through_json() {
    let item = Item::new(
        ItemId::new(),
        NewItem {
            url: Some("https://example.com/a".into()),
            title: "A".into(),
            medium: Medium::Article,
            section_id: None,
            est_minutes: None,
        },
        ts("2026-11-25T10:00:00Z"),
    )
    .expect("valid item");
    let value = serde_json::to_value(&item).expect("serialize");
    let back: Item = serde_json::from_value(value).expect("deserialize");
    assert_eq!(back.state, ItemState::Inbox);
    assert_eq!(back.medium, Medium::Article);
}

#[test]
fn reading_minutes_rounds_up_at_230_wpm() {
    assert_eq!(reading_minutes(0), 1);
    assert_eq!(reading_minutes(230), 1);
    assert_eq!(reading_minutes(231), 2);
    assert_eq!(reading_minutes(2300), 10);
}

#[test]
fn all_medium_variants_serialize_correctly() {
    let ts = ts("2026-11-25T10:00:00Z");

    let article = Item::new(
        ItemId::new(),
        NewItem {
            url: Some("https://example.com/a".into()),
            title: "Article".into(),
            medium: Medium::Article,
            section_id: None,
            est_minutes: None,
        },
        ts,
    )
    .expect("valid");
    let json = serde_json::to_value(&article).expect("serialize");
    assert_eq!(json["medium"], "article");

    let paper = Item::new(
        ItemId::new(),
        NewItem {
            url: Some("https://example.com/p".into()),
            title: "Paper".into(),
            medium: Medium::Paper,
            section_id: None,
            est_minutes: None,
        },
        ts,
    )
    .expect("valid");
    let json = serde_json::to_value(&paper).expect("serialize");
    assert_eq!(json["medium"], "paper");

    let video = Item::new(
        ItemId::new(),
        NewItem {
            url: Some("https://example.com/v".into()),
            title: "Video".into(),
            medium: Medium::Video,
            section_id: None,
            est_minutes: None,
        },
        ts,
    )
    .expect("valid");
    let json = serde_json::to_value(&video).expect("serialize");
    assert_eq!(json["medium"], "video");

    let book = Item::new(
        ItemId::new(),
        NewItem {
            url: None,
            title: "Book".into(),
            medium: Medium::Book,
            section_id: None,
            est_minutes: None,
        },
        ts,
    )
    .expect("valid");
    let json = serde_json::to_value(&book).expect("serialize");
    assert_eq!(json["medium"], "book");

    let project = Item::new(
        ItemId::new(),
        NewItem {
            url: None,
            title: "Project".into(),
            medium: Medium::Project,
            section_id: None,
            est_minutes: None,
        },
        ts,
    )
    .expect("valid");
    let json = serde_json::to_value(&project).expect("serialize");
    assert_eq!(json["medium"], "project");

    let course = Item::new(
        ItemId::new(),
        NewItem {
            url: None,
            title: "Course".into(),
            medium: Medium::Course,
            section_id: None,
            est_minutes: None,
        },
        ts,
    )
    .expect("a course needs no link");
    let json = serde_json::to_value(&course).expect("serialize");
    assert_eq!(json["medium"], "course");
}

#[test]
fn all_item_state_variants_serialize_correctly() {
    let ts = ts("2026-11-25T10:00:00Z");

    let inbox = Item::new(
        ItemId::new(),
        NewItem {
            url: Some("https://example.com/a".into()),
            title: "Inbox".into(),
            medium: Medium::Article,
            section_id: None,
            est_minutes: None,
        },
        ts,
    )
    .expect("valid");
    let json = serde_json::to_value(&inbox).expect("serialize");
    assert_eq!(json["state"], "inbox");

    let queued = Item::new(
        ItemId::new(),
        NewItem {
            url: Some("https://example.com/a".into()),
            title: "Queued".into(),
            medium: Medium::Article,
            section_id: Some(SectionId::new()),
            est_minutes: None,
        },
        ts,
    )
    .expect("valid");
    let json = serde_json::to_value(&queued).expect("serialize");
    assert_eq!(json["state"], "queued");

    let mut reading = queued.clone();
    reading.state = ItemState::Reading;
    let json = serde_json::to_value(&reading).expect("serialize");
    assert_eq!(json["state"], "reading");

    let mut done = queued.clone();
    done.state = ItemState::Done;
    let json = serde_json::to_value(&done).expect("serialize");
    assert_eq!(json["state"], "done");

    let mut archived = queued;
    archived.state = ItemState::Archived;
    let json = serde_json::to_value(&archived).expect("serialize");
    assert_eq!(json["state"], "archived");
}

#[test]
fn all_extraction_status_variants_serialize_correctly() {
    let ts = ts("2026-11-25T10:00:00Z");

    let pending = Item::new(
        ItemId::new(),
        NewItem {
            url: Some("https://example.com/a".into()),
            title: "Pending".into(),
            medium: Medium::Article,
            section_id: None,
            est_minutes: None,
        },
        ts,
    )
    .expect("valid");
    let json = serde_json::to_value(&pending).expect("serialize");
    assert_eq!(json["extraction_status"], "pending");

    let mut ok = pending.clone();
    ok.extraction_status = ExtractionStatus::Ok;
    let json = serde_json::to_value(&ok).expect("serialize");
    assert_eq!(json["extraction_status"], "ok");

    let mut failed = pending.clone();
    failed.extraction_status = ExtractionStatus::Failed;
    let json = serde_json::to_value(&failed).expect("serialize");
    assert_eq!(json["extraction_status"], "failed");

    let mut manual = pending;
    manual.extraction_status = ExtractionStatus::Manual;
    let json = serde_json::to_value(&manual).expect("serialize");
    assert_eq!(json["extraction_status"], "manual");
}

#[test]
fn byline_and_site_round_trip() {
    let ts = ts("2026-11-25T10:00:00Z");

    let mut item = Item::new(
        ItemId::new(),
        NewItem {
            url: Some("https://example.com/a".into()),
            title: "Test".into(),
            medium: Medium::Article,
            section_id: None,
            est_minutes: None,
        },
        ts,
    )
    .expect("valid");

    assert_eq!(item.byline, None);
    assert_eq!(item.site, None);

    item.byline = Some("John Doe".into());
    item.site = Some("Example Site".into());

    let json = serde_json::to_value(&item).expect("serialize");
    assert_eq!(json["byline"], "John Doe");
    assert_eq!(json["site"], "Example Site");

    let back: Item = serde_json::from_value(json).expect("deserialize");
    assert_eq!(back.byline, Some("John Doe".into()));
    assert_eq!(back.site, Some("Example Site".into()));
}

#[test]
fn section_kind_serializes_to_kebab_case() {
    let evergreen = serde_json::to_value(SectionKind::Evergreen).expect("serialize");
    assert_eq!(evergreen, "evergreen");

    let fast = serde_json::to_value(SectionKind::FastMoving).expect("serialize");
    assert_eq!(fast, "fast-moving");

    let back: SectionKind = serde_json::from_str("\"evergreen\"").expect("deserialize");
    assert_eq!(back, SectionKind::Evergreen);

    let back: SectionKind = serde_json::from_str("\"fast-moving\"").expect("deserialize");
    assert_eq!(back, SectionKind::FastMoving);

    // The pre-spec variants must no longer deserialize.
    for stale in ["\"queue\"", "\"reference\"", "\"project\"", "\"archive\""] {
        assert!(serde_json::from_str::<SectionKind>(stale).is_err());
    }
}
