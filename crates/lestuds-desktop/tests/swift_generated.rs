//! The generated Swift inputs: `Theme.swift` and the `ViewState` fixtures.
//!
//! Each test compares freshly generated text with the committed file and rewrites
//! it when `LESTUDS_BLESS=1`:
//! `LESTUDS_BLESS=1 cargo test -p lestuds-desktop --test swift_generated`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::path::PathBuf;

use lestuds_desktop::app::text::TextValue;
use lestuds_desktop::app::view_state::{
    Banner, CaptureStrip, Effect, Nav, Pending, Push, Tone, ViewState,
};
use lestuds_desktop::theme_swift;
use lestuds_desktop::View;

fn macos_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../apps/macos")
}

fn check_or_bless(path: &std::path::Path, generated: &str) {
    if std::env::var_os("LESTUDS_BLESS").is_some_and(|value| value == "1") {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, generated).unwrap();
        return;
    }
    let committed = std::fs::read_to_string(path)
        .unwrap_or_else(|_| panic!("{} is missing; run with LESTUDS_BLESS=1", path.display()));
    assert!(
        committed == generated,
        "{} is stale; run LESTUDS_BLESS=1 cargo test -p lestuds-desktop --test swift_generated",
        path.display()
    );
}

#[test]
fn theme_swift_is_current() {
    let path = macos_root().join("Sources/LestudsKit/Theme.swift");
    check_or_bless(&path, &theme_swift::source());
}

fn state(view: View, title: &str) -> ViewState {
    let capture = matches!(view, View::Bench | View::Inbox).then(|| CaptureStrip {
        url: TextValue {
            text: "https://example.com/a".to_owned(),
            revision: 2,
        },
        editing: true,
        extracting: false,
    });
    ViewState {
        view,
        window_title: title.to_owned(),
        nav: Nav {
            inbox_count: 3,
            review_count: 1,
        },
        banners: vec![
            Banner {
                tone: Tone::Info,
                text: "Local API: port 8765 is in use".to_owned(),
            },
            Banner {
                tone: Tone::Error,
                text: "Could not save".to_owned(),
            },
        ],
        capture,
        bench: (view == View::Bench).then(Pending::default),
        inbox: (view == View::Inbox).then(Pending::default),
        reader: (view == View::Reader).then(Pending::default),
        detail: (view == View::Detail).then(Pending::default),
        review: (view == View::Review).then(Pending::default),
        settings: (view == View::Settings).then(Pending::default),
        palette: None,
        pairing: None,
        focus: None,
    }
}

fn fixtures() -> Vec<(&'static str, Push)> {
    let screen = |view, effects| Push::State {
        state: state(view, "Lestuds"),
        effects,
    };
    let mut palette = state(View::Bench, "Lestuds");
    palette.palette = Some(Pending::default());
    palette.focus = Some(lestuds_desktop::app::FieldId::Search);
    let mut pairing = state(View::Settings, "Lestuds");
    pairing.settings = Some(Pending::default());
    pairing.pairing = Some(Pending::default());
    vec![
        ("bench", screen(View::Bench, vec![])),
        (
            "inbox",
            screen(
                View::Inbox,
                vec![Effect::OpenUrl {
                    url: "https://example.com/a".to_owned(),
                }],
            ),
        ),
        ("reader", screen(View::Reader, vec![])),
        ("detail", screen(View::Detail, vec![])),
        ("review", screen(View::Review, vec![])),
        (
            "settings",
            screen(
                View::Settings,
                vec![Effect::CopyText {
                    text: "token-123".to_owned(),
                }],
            ),
        ),
        (
            "palette",
            Push::State {
                state: palette,
                effects: vec![],
            },
        ),
        (
            "pairing",
            Push::State {
                state: pairing,
                effects: vec![],
            },
        ),
        ("closed", screen(View::Bench, vec![Effect::Closed])),
        (
            "fatal",
            Push::Fatal {
                message: "Could not open the library".to_owned(),
            },
        ),
    ]
}

#[test]
fn view_state_fixtures_are_current() {
    let dir = macos_root().join("Tests/LestudsKitTests/Fixtures");
    for (name, push) in fixtures() {
        let mut text = serde_json::to_string_pretty(&push).unwrap();
        text.push('\n');
        check_or_bless(&dir.join(format!("{name}.json")), &text);
    }
}
