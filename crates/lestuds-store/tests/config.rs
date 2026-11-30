//! Contract tests for the shared `config.json` and `0600` bearer-token files.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::fs;
use std::os::unix::fs::PermissionsExt;

use base64::Engine as _;
use lestuds_core::SectionId;
use lestuds_store::config::{init, Config, ConfigError, Token};

#[test]
fn first_init_creates_defaults_and_a_private_token() {
    let directory = tempfile::tempdir().expect("tempdir");
    let home = directory.path().join("nested").join("lestuds");

    let (config, token) = init(&home).expect("first init");

    assert_eq!(config.port, 8765);
    assert!(!config.auto_file_captures);
    assert_eq!(config.default_section_id, None);
    assert_eq!(config.paired_origins.len(), 0);

    let raw = fs::read_to_string(Config::path(&home)).expect("read config");
    let document: serde_json::Value = serde_json::from_str(&raw).expect("config json");
    assert_eq!(document["port"], 8765);
    assert_eq!(document["auto_file_captures"], false);
    assert!(document["default_section_id"].is_null());
    assert_eq!(document["paired_origins"], serde_json::json!([]));

    let exposed = token.expose();
    assert_eq!(exposed.len(), 43, "32 bytes base64url without padding");
    assert!(!exposed.contains('='), "token must be unpadded");
    let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(exposed)
        .expect("base64url token");
    assert_eq!(decoded.len(), 32);

    let mode = fs::metadata(Token::path(&home))
        .expect("token metadata")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600, "token file must be private");
}

#[test]
fn second_init_preserves_config_and_token() {
    let directory = tempfile::tempdir().expect("tempdir");
    let home = directory.path();

    let mut config = Config::load(home).expect("load config");
    let section = SectionId::new();
    config.port = 9123;
    config.auto_file_captures = true;
    config.default_section_id = Some(section);
    config
        .paired_origins
        .push("chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string());
    config.save(home).expect("save config");
    let token = Token::load_or_create(home).expect("load token");

    let loaded = Config::load(home).expect("reload config");
    assert_eq!(loaded, config);
    assert_eq!(loaded.default_section_id, Some(section));

    let reloaded_token = Token::load_or_create(home).expect("reload token");
    assert_eq!(reloaded_token.expose(), token.expose());
}

#[test]
fn config_round_trips_through_disk() {
    let directory = tempfile::tempdir().expect("tempdir");
    let home = directory.path();

    let config = Config {
        port: 7000,
        auto_file_captures: true,
        default_section_id: Some(SectionId::new()),
        paired_origins: vec!["chrome-extension://bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string()],
    };
    config.save(home).expect("save");

    let loaded = Config::load(home).expect("load");
    assert_eq!(loaded, config);
}

#[test]
fn invalid_config_is_an_error_and_is_not_reset() {
    let directory = tempfile::tempdir().expect("tempdir");
    let home = directory.path();
    fs::create_dir_all(home).expect("create home");
    let path = Config::path(home);
    fs::write(&path, b"{ this is not json").expect("write invalid config");

    let error = Config::load(home).expect_err("invalid config must fail");
    assert!(matches!(error, ConfigError::InvalidConfig(_)));
    assert_eq!(fs::read(&path).expect("read config"), b"{ this is not json");
}

#[test]
fn token_verify_accepts_only_the_exact_value() {
    let directory = tempfile::tempdir().expect("tempdir");
    let token = Token::load_or_create(directory.path()).expect("token");

    assert!(token.verify(token.expose()));
    assert!(!token.verify(""));
    assert!(!token.verify("wrong"));
    let mut near_miss = token.expose().to_string();
    near_miss.push('x');
    assert!(!token.verify(&near_miss));
}

#[test]
fn invalid_token_file_is_an_error_and_is_not_reset() {
    let directory = tempfile::tempdir().expect("tempdir");
    let home = directory.path();
    fs::create_dir_all(home).expect("create home");
    let path = Token::path(home);
    fs::write(&path, b"not a valid token").expect("write invalid token");

    let error = Token::load_or_create(home).expect_err("invalid token must fail");
    assert!(matches!(error, ConfigError::InvalidToken));
    assert_eq!(fs::read(&path).expect("read token"), b"not a valid token");
}
