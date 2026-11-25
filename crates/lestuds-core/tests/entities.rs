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
