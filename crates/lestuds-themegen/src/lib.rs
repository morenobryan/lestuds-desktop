//! Generator for `apps/macos/Sources/LestudsKit/Theme.swift`.
//!
//! The design tokens, WCAG contrast rules, shadow layers and the Swift emitter live here,
//! outside the shipped app library: nothing in `lestuds-ffi`'s dependency graph depends
//! on this crate. `tests/theme_swift.rs` fails when the committed file is stale.

pub mod theme;
pub mod theme_swift;
pub mod titlebar;
