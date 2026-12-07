//! The generated Swift input `Theme.swift`. (The `ViewState` fixtures are written by
//! `view_state_fixtures_are_current` in `src/app/view/tests.rs`, which owns the harness.)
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

use lestuds_desktop::theme_swift;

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

mod commands {
    use super::{check_or_bless, macos_root};
    use lestuds_core::Medium;
    use lestuds_desktop::app::command::{
        AddFieldId, BannerKind, CommandKind, DetailFieldId, Direction, FieldId, KeyInput,
        Modifiers, NavTarget, PlaceChoice, ReviewTarget,
    };
    use lestuds_desktop::app::Command;
    use lestuds_desktop::{LibraryStatus, ReviewTab};
    use lestuds_store::config::{ReaderFontSize, ReaderLineWidth};

    const A: &str = "11111111-1111-4111-8111-111111111111";
    const B: &str = "22222222-2222-4222-8222-222222222222";

    fn id<T: std::str::FromStr>(text: &str) -> T {
        text.parse().unwrap_or_else(|_| panic!("bad id"))
    }

    /// The wire tag of each variant. The match has no wildcard, so adding a variant
    /// to `Command` fails to compile here until it is listed.
    const fn tag(command: &Command) -> &'static str {
        match command {
            Command::Key(_) => "key",
            Command::Paste { .. } => "paste",
            Command::Navigate { .. } => "navigate",
            Command::ToggleSearch => "toggleSearch",
            Command::ToggleShortcuts => "toggleShortcuts",
            Command::DismissBenchGuide => "dismissBenchGuide",
            Command::ShowBenchGuide => "showBenchGuide",
            Command::BeginEdit { .. } => "beginEdit",
            Command::EndEdit { .. } => "endEdit",
            Command::SetText { .. } => "setText",
            Command::Submit { .. } => "submit",
            Command::CancelEdit { .. } => "cancelEdit",
            Command::SelectBench { .. } => "selectBench",
            Command::OpenItem { .. } => "openItem",
            Command::CompleteItem { .. } => "completeItem",
            Command::SnoozeItem { .. } => "snoozeItem",
            Command::MoveItem { .. } => "moveItem",
            Command::SetItemLane { .. } => "setItemLane",
            Command::SetItemMedium { .. } => "setItemMedium",
            Command::SetItemEstimate { .. } => "setItemEstimate",
            Command::OpenEstimate { .. } => "openEstimate",
            Command::CloseEstimate => "closeEstimate",
            Command::SubmitEstimate => "submitEstimate",
            Command::SetMinutes { .. } => "setMinutes",
            Command::SetPlace { .. } => "setPlace",
            Command::SetLane { .. } => "setLane",
            Command::CycleLane => "cycleLane",
            Command::ToggleFocus => "toggleFocus",
            Command::OpenAdd => "openAdd",
            Command::CloseAdd => "closeAdd",
            Command::SetAddKind { .. } => "setAddKind",
            Command::SetAddLane { .. } => "setAddLane",
            Command::SubmitAdd => "submitAdd",
            Command::Extract => "extract",
            Command::Refresh => "refresh",
            Command::SelectInbox { .. } => "selectInbox",
            Command::SelectLibrary { .. } => "selectLibrary",
            Command::OpenLibraryItem { .. } => "openLibraryItem",
            Command::SetLibraryStatus { .. } => "setLibraryStatus",
            Command::SetLibraryLane { .. } => "setLibraryLane",
            Command::ToggleBatch { .. } => "toggleBatch",
            Command::TriageItem { .. } => "triageItem",
            Command::TriageBatch { .. } => "triageBatch",
            Command::OpenLanePicker => "openLanePicker",
            Command::ClearBatch => "clearBatch",
            Command::CloseLanePicker => "closeLanePicker",
            Command::CloseReader => "closeReader",
            Command::CompleteOpen => "completeOpen",
            Command::DeleteItem { .. } => "deleteItem",
            Command::DismissBanner { .. } => "dismissBanner",
            Command::Undo => "undo",
            Command::RetryExtraction { .. } => "retryExtraction",
            Command::OpenInboxLink { .. } => "openInboxLink",
            Command::SetReaderFont { .. } => "setReaderFont",
            Command::SetReaderWidth { .. } => "setReaderWidth",
            Command::ReaderScrolled { .. } => "readerScrolled",
            Command::OpenLink { .. } => "openLink",
            Command::DetailBack => "detailBack",
            Command::DetailOpenExternal => "detailOpenExternal",
            Command::DetailMarkConsumed => "detailMarkConsumed",
            Command::DetailSave => "detailSave",
            Command::ReviewTab { .. } => "reviewTab",
            Command::ReviewSection { .. } => "reviewSection",
            Command::ReviewTrigger { .. } => "reviewTrigger",
            Command::ReviewAccept { .. } => "reviewAccept",
            Command::ReviewReject { .. } => "reviewReject",
            Command::SelectReview { .. } => "selectReview",
            Command::SearchSelect { .. } => "searchSelect",
            Command::SearchOpen => "searchOpen",
            Command::SearchDone => "searchDone",
            Command::SearchClose => "searchClose",
            Command::RequestRotate => "requestRotate",
            Command::CancelRotate => "cancelRotate",
            Command::ConfirmRotate => "confirmRotate",
            Command::CopyToken => "copyToken",
            Command::RemoveOrigin { .. } => "removeOrigin",
            Command::ToggleAutoFile => "toggleAutoFile",
            Command::ToggleCalendar => "toggleCalendar",
            Command::ToggleSectionFocus { .. } => "toggleSectionFocus",
            Command::CreateLane { .. } => "createLane",
            Command::RenameLane { .. } => "renameLane",
            Command::SetLaneColour { .. } => "setLaneColour",
            Command::MoveLane { .. } => "moveLane",
            Command::RemoveLane { .. } => "removeLane",
            Command::SaveCommand { .. } => "saveCommand",
            Command::ClearCommand { .. } => "clearCommand",
            Command::BackupNow => "backupNow",
            Command::PairingAllow => "pairingAllow",
            Command::PairingDeny => "pairingDeny",
            Command::WindowActivated => "windowActivated",
            Command::WindowClosing => "windowClosing",
        }
    }

    /// Every variant at least once, with option variants in both forms. The Swift
    /// test builds the same list in the same order.
    #[allow(clippy::too_many_lines)]
    fn all() -> Vec<Command> {
        vec![
            Command::Key(KeyInput {
                key: "j".to_owned(),
                modifiers: Modifiers {
                    command: true,
                    control: false,
                    alt: true,
                    shift: false,
                },
                repeat: true,
            }),
            Command::Key(KeyInput {
                key: "escape".to_owned(),
                modifiers: Modifiers::default(),
                repeat: false,
            }),
            Command::Paste {
                text: "pasted".to_owned(),
            },
            Command::Navigate {
                view: NavTarget::Settings,
            },
            Command::ToggleSearch,
            Command::ToggleShortcuts,
            Command::DismissBenchGuide,
            Command::ShowBenchGuide,
            Command::BeginEdit {
                field: FieldId::Add {
                    field: AddFieldId::Link,
                },
            },
            Command::EndEdit {
                field: FieldId::Add {
                    field: AddFieldId::Link,
                },
            },
            Command::SetText {
                field: FieldId::Add {
                    field: AddFieldId::Title,
                },
                text: "A title".to_owned(),
            },
            Command::SetText {
                field: FieldId::Search,
                text: "query".to_owned(),
            },
            Command::Submit {
                field: FieldId::Port,
            },
            Command::Submit {
                field: FieldId::NewLane,
            },
            Command::BeginEdit {
                field: FieldId::NewLaneSetting,
            },
            Command::SetText {
                field: FieldId::LaneName { section: id(A) },
                text: "Go".to_owned(),
            },
            Command::CancelEdit {
                field: FieldId::Command {
                    section: id(A),
                    kind: CommandKind::Audit,
                },
            },
            Command::SelectBench { id: id(A) },
            Command::OpenItem { id: id(A) },
            Command::CompleteItem { id: id(A) },
            Command::SnoozeItem { id: id(A) },
            Command::MoveItem {
                id: id(A),
                direction: Direction::Down,
            },
            Command::SetItemLane {
                id: id(A),
                section: id(B),
            },
            Command::SetItemMedium {
                id: id(B),
                medium: Medium::Video,
            },
            Command::SetItemEstimate {
                id: id(A),
                minutes: Some(45),
            },
            Command::SetItemEstimate {
                id: id(B),
                minutes: None,
            },
            Command::OpenEstimate { id: id(A) },
            Command::CloseEstimate,
            Command::SubmitEstimate,
            Command::BeginEdit {
                field: FieldId::Estimate,
            },
            Command::SetText {
                field: FieldId::Estimate,
                text: "1h30".to_owned(),
            },
            Command::Submit {
                field: FieldId::Estimate,
            },
            Command::CancelEdit {
                field: FieldId::Estimate,
            },
            Command::SetMinutes { minutes: Some(15) },
            Command::SetMinutes { minutes: None },
            Command::SetPlace {
                place: PlaceChoice::Bed,
            },
            Command::SetLane {
                section: Some(id(B)),
            },
            Command::SetLane { section: None },
            Command::CycleLane,
            Command::ToggleFocus,
            Command::OpenAdd,
            Command::CloseAdd,
            Command::SetAddKind {
                medium: Medium::Book,
            },
            Command::SetAddLane { section: None },
            Command::SetAddLane {
                section: Some(id(B)),
            },
            Command::SubmitAdd,
            Command::Extract,
            Command::Refresh,
            Command::SelectInbox { id: id(A) },
            Command::SelectLibrary { id: id(B) },
            Command::OpenLibraryItem { id: id(A) },
            Command::SetLibraryStatus {
                status: LibraryStatus::Done,
            },
            Command::SetLibraryLane {
                section: Some(id(B)),
            },
            Command::SetLibraryLane { section: None },
            Command::ToggleBatch { id: id(A) },
            Command::TriageItem {
                id: id(A),
                section: "AI".to_owned(),
            },
            Command::TriageBatch {
                section: "AI".to_owned(),
            },
            Command::OpenLanePicker,
            Command::ClearBatch,
            Command::CloseLanePicker,
            Command::CloseReader,
            Command::CompleteOpen,
            Command::DeleteItem { id: id(B) },
            Command::DismissBanner {
                kind: BannerKind::Notice,
            },
            Command::Undo,
            Command::RetryExtraction { id: id(A) },
            Command::OpenInboxLink { id: id(B) },
            Command::SetReaderFont {
                size: ReaderFontSize::Large,
            },
            Command::SetReaderWidth {
                width: ReaderLineWidth::Narrow,
            },
            Command::ReaderScrolled { fraction: 0.5 },
            Command::OpenLink {
                url: "https://example.test/a".to_owned(),
            },
            Command::DetailBack,
            Command::DetailOpenExternal,
            Command::DetailMarkConsumed,
            Command::DetailSave,
            Command::ReviewTab {
                tab: ReviewTab::Verdicts,
            },
            Command::ReviewSection {
                section: Some(id(B)),
            },
            Command::ReviewSection { section: None },
            Command::ReviewTrigger {
                kind: CommandKind::Refresh,
            },
            Command::ReviewAccept {
                target: ReviewTarget::Suggestion(id(A)),
            },
            Command::ReviewReject {
                target: ReviewTarget::Verdict(id(B)),
            },
            Command::SelectReview {
                target: ReviewTarget::Suggestion(id(B)),
            },
            Command::SearchSelect { id: id(A) },
            Command::SearchOpen,
            Command::SearchDone,
            Command::SearchClose,
            Command::RequestRotate,
            Command::CancelRotate,
            Command::ConfirmRotate,
            Command::CopyToken,
            Command::RemoveOrigin {
                origin: "chrome-extension://abc".to_owned(),
            },
            Command::ToggleAutoFile,
            Command::ToggleCalendar,
            Command::ToggleSectionFocus { section: id(B) },
            Command::CreateLane {
                name: "Go".to_owned(),
            },
            Command::RenameLane {
                section: id(A),
                name: "Systems".to_owned(),
            },
            Command::SetLaneColour {
                section: id(A),
                colour: Some(6),
            },
            Command::SetLaneColour {
                section: id(B),
                colour: None,
            },
            Command::MoveLane {
                section: id(A),
                direction: Direction::Up,
            },
            Command::RemoveLane { section: id(B) },
            Command::SaveCommand {
                field: FieldId::Detail {
                    field: DetailFieldId::TotalPages,
                },
            },
            Command::ClearCommand {
                field: FieldId::Command {
                    section: id(A),
                    kind: CommandKind::Refresh,
                },
            },
            Command::BackupNow,
            Command::PairingAllow,
            Command::PairingDeny,
            Command::WindowActivated,
            Command::WindowClosing,
        ]
    }

    /// The variant names written in `command.rs`, in declaration order.
    fn declared_variants() -> Vec<String> {
        let source = include_str!("../src/app/command.rs");
        let start = source.find("pub enum Command {").expect("enum Command");
        let body = &source[start..];
        let end = body.find("\n}\n").expect("end of enum");
        body[..end]
            .lines()
            .filter(|line| {
                line.starts_with("    ") && line[4..].starts_with(|c: char| c.is_ascii_uppercase())
            })
            .map(|line| {
                let name: String = line[4..]
                    .chars()
                    .take_while(char::is_ascii_alphanumeric)
                    .collect();
                let mut chars = name.chars();
                chars.next().map_or_else(String::new, |first| {
                    first.to_ascii_lowercase().to_string() + chars.as_str()
                })
            })
            .collect()
    }

    #[test]
    fn every_command_variant_has_a_sample_and_the_right_tag() {
        let samples = all();
        for command in &samples {
            let json = serde_json::to_value(command).unwrap();
            assert_eq!(json["type"], tag(command), "{command:?}");
        }
        let mut tags: Vec<String> = samples.iter().map(|c| tag(c).to_owned()).collect();
        tags.sort();
        tags.dedup();
        let mut declared = declared_variants();
        declared.sort();
        assert_eq!(tags, declared, "a Command variant has no sample");
    }

    #[test]
    fn command_fixture_is_current() {
        let json = serde_json::to_value(all()).unwrap();
        let mut text = serde_json::to_string_pretty(&json).unwrap();
        text.push('\n');
        check_or_bless(
            &macos_root().join("Tests/LestudsKitTests/Fixtures/commands.json"),
            &text,
        );
    }
}
