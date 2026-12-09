//! The generated Swift input `Theme.swift`. Compares freshly generated text with the
//! committed file and rewrites it when `LESTUDS_BLESS=1`:
//! `LESTUDS_BLESS=1 cargo test -p lestuds-themegen`.

#![allow(clippy::unwrap_used, clippy::panic)]

use std::path::PathBuf;

use lestuds_themegen::theme_swift;

#[test]
fn theme_swift_is_current() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../apps/macos/Sources/LestudsKit/Theme.swift");
    let generated = theme_swift::source();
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
