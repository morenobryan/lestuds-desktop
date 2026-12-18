//! The generated Swift input `Theme.swift`, for the Mac app and the iPhone's `LestudsCommon`.
//! Compares freshly generated text with each committed file and rewrites them when
//! `LESTUDS_BLESS=1`: `LESTUDS_BLESS=1 cargo test -p lestuds-themegen`.

#![allow(clippy::unwrap_used, clippy::panic)]

use std::path::PathBuf;

use lestuds_themegen::theme_swift;

fn check(relative: &str, generated: &str) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(relative);
    if std::env::var_os("LESTUDS_BLESS").is_some_and(|value| value == "1") {
        std::fs::write(&path, generated).unwrap();
        return;
    }
    let committed = std::fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("{} is missing; run with LESTUDS_BLESS=1", path.display()));
    assert!(
        committed == generated,
        "{} is stale; run LESTUDS_BLESS=1 cargo test -p lestuds-themegen",
        path.display()
    );
}

#[test]
fn theme_swift_is_current() {
    check(
        "../../apps/macos/Sources/LestudsKit/Theme.swift",
        &theme_swift::source(),
    );
}

#[test]
fn ios_theme_swift_is_current() {
    check(
        "../../apps/ios/LestudsMobileKit/Sources/LestudsCommon/Theme.swift",
        &theme_swift::source_public(),
    );
}

#[test]
fn the_iphone_theme_is_the_mac_theme_made_public() {
    let mac = theme_swift::source();
    let phone = theme_swift::source_public();
    assert_ne!(mac, phone);
    assert_eq!(
        phone.replace("public ", ""),
        mac,
        "the two files differ by more than access"
    );
}
