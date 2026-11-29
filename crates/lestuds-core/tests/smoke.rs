//! Smoke test: the crate builds as a library and reports its package version.

#[test]
fn version_matches_crate_metadata() {
    assert_eq!(lestuds_core::version(), env!("CARGO_PKG_VERSION"));
}
