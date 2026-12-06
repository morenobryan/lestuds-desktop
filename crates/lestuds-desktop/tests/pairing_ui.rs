//! GPUI-free tests for the pairing approval prompt's state transitions.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use lestuds_api::PairPrompt;
use lestuds_desktop::pairing_ui::PairingUi;
use time::OffsetDateTime;

/// Before every test prompt's expiry.
const NOW: OffsetDateTime = OffsetDateTime::UNIX_EPOCH;

fn prompt(id: &str, origin: &str, name: &str) -> PairPrompt {
    PairPrompt {
        id: id.to_owned(),
        origin: origin.to_owned(),
        client_name: name.to_owned(),
        expires_at: time::OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(120),
    }
}

#[test]
fn a_pending_request_becomes_the_visible_prompt() {
    let mut ui = PairingUi::default();
    assert!(ui.visible().is_none());

    let first = prompt(
        "one",
        "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "Chrome",
    );
    assert!(ui.sync(std::slice::from_ref(&first), NOW));
    assert_eq!(ui.visible(), Some(&first));
    assert!(!ui.is_busy());

    assert!(
        !ui.sync(std::slice::from_ref(&first), NOW),
        "no change means no redraw"
    );
}

#[test]
fn only_one_prompt_is_shown_and_the_next_appears_after_resolution() {
    let mut ui = PairingUi::default();
    let first = prompt(
        "one",
        "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "A",
    );
    let second = prompt(
        "two",
        "chrome-extension://bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        "B",
    );

    assert!(ui.sync(&[first.clone(), second.clone()], NOW));
    assert_eq!(ui.visible(), Some(&first));

    let decided = ui.deny().expect("deny visible prompt");
    assert_eq!(decided, first);
    assert!(ui.is_busy());
    assert!(ui.deny().is_none(), "a prompt can only be decided once");
    assert!(
        ui.approve().is_none(),
        "denial cannot be overwritten by allow"
    );

    ui.finish();
    assert!(!ui.is_busy());
    assert!(ui.visible().is_none());

    assert!(ui.sync(std::slice::from_ref(&second), NOW));
    assert_eq!(ui.visible(), Some(&second));
}

#[test]
fn allow_marks_the_prompt_busy_and_finishes_cleanly() {
    let mut ui = PairingUi::default();
    let first = prompt(
        "one",
        "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "Chrome",
    );
    ui.sync(std::slice::from_ref(&first), NOW);

    let allowed = ui.approve().expect("allow visible prompt");
    assert_eq!(allowed, first);
    assert!(ui.is_busy());
    assert!(ui.approve().is_none());
    assert!(ui.deny().is_none());

    ui.finish();
    assert!(!ui.is_busy());
    assert!(ui.visible().is_none());
}

#[test]
fn escape_and_close_use_the_deny_path() {
    let mut ui = PairingUi::default();
    let first = prompt(
        "one",
        "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "Chrome",
    );
    ui.sync(std::slice::from_ref(&first), NOW);

    let denied = ui.dismiss().expect("escape denies the prompt");
    assert_eq!(denied, first);
    assert!(ui.is_busy());

    ui.finish();
    assert!(ui.visible().is_none());
}

#[test]
fn a_request_that_disappears_is_removed_from_the_prompt() {
    let mut ui = PairingUi::default();
    let first = prompt(
        "one",
        "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "Chrome",
    );
    ui.sync(std::slice::from_ref(&first), NOW);

    assert!(ui.sync(&[], NOW), "an expired request must clear the modal");
    assert!(ui.visible().is_none());
}

#[test]
fn a_failed_approval_keeps_the_prompt_visible() {
    let mut ui = PairingUi::default();
    let first = prompt(
        "one",
        "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "Chrome",
    );
    ui.sync(std::slice::from_ref(&first), NOW);
    ui.approve().expect("allow");

    ui.fail("could not save the configuration");
    assert!(!ui.is_busy());
    assert_eq!(ui.visible(), Some(&first));
    assert_eq!(ui.notice(), Some("could not save the configuration"));
}

#[test]
fn a_stale_snapshot_cannot_resurrect_a_resolved_prompt() {
    let mut ui = PairingUi::default();
    let first = prompt(
        "one",
        "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "Chrome",
    );
    ui.sync(std::slice::from_ref(&first), NOW);
    ui.deny().expect("deny");
    ui.finish();

    assert!(
        !ui.sync(std::slice::from_ref(&first), NOW),
        "the just-resolved request must stay hidden"
    );
    assert!(ui.visible().is_none());

    assert!(
        !ui.sync(&[], NOW),
        "an empty snapshot has no prompt to show"
    );
    assert!(ui.visible().is_none());
}

#[test]
fn the_prompt_carries_the_exact_origin_and_client_name() {
    let mut ui = PairingUi::default();
    let first = prompt(
        "one",
        "chrome-extension://abcdefghijklmnopabcdefghijklmnop",
        "lestuds for Chrome",
    );
    ui.sync(std::slice::from_ref(&first), NOW);
    let visible = ui.visible().expect("visible prompt");
    assert_eq!(
        visible.origin,
        "chrome-extension://abcdefghijklmnopabcdefghijklmnop"
    );
    assert_eq!(visible.client_name, "lestuds for Chrome");
}

#[test]
fn an_expired_prompt_stays_until_closed_and_closes_without_the_api() {
    let mut ui = PairingUi::default();
    let first = prompt(
        "one",
        "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "Chrome",
    );
    ui.sync(std::slice::from_ref(&first), NOW);
    let after = first.expires_at + time::Duration::seconds(1);
    // The API drops the request the moment it expires; the prompt must say so, not vanish.
    assert!(
        !ui.sync(&[], after),
        "an expired prompt stays to say it expired"
    );
    assert_eq!(ui.visible(), Some(&first));
    assert!(ui.is_expired(after));
    // Closing it is local: there is no request left to deny.
    assert!(ui.close_expired(after));
    assert!(ui.visible().is_none());
    assert!(!ui.is_busy());
}

#[test]
fn a_new_request_replaces_an_expired_prompt() {
    let mut ui = PairingUi::default();
    let first = prompt(
        "one",
        "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "Chrome",
    );
    ui.sync(std::slice::from_ref(&first), NOW);
    let after = first.expires_at + time::Duration::seconds(1);
    let mut second = prompt(
        "two",
        "chrome-extension://bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        "Chrome",
    );
    second.expires_at = after + time::Duration::seconds(120);
    assert!(ui.sync(std::slice::from_ref(&second), after));
    assert_eq!(ui.visible(), Some(&second));
    assert!(
        !ui.close_expired(after),
        "a live prompt is not closed as expired"
    );
}
