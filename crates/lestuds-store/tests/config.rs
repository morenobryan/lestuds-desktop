//! Contract tests for the shared `config.json` and `0600` bearer-token files.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::sync::{Arc, Barrier};

use base64::Engine as _;
use lestuds_core::{Clock, Section, SectionId, SectionKind, SystemClock, UuidGen};
use lestuds_store::config::{
    init, CommandSpec, Config, ConfigError, ReaderFontSize, ReaderLineWidth, Token,
};
use lestuds_store::Store;

#[test]
fn first_init_creates_defaults_and_a_private_token() {
    let directory = tempfile::tempdir().expect("tempdir");
    let home = directory.path().join("nested").join("lestuds");

    let (config, token) = init(&home).expect("first init");

    assert_eq!(config.port, 8765);
    assert!(!config.auto_file_captures);
    assert_eq!(config.default_section_id, None);
    assert_eq!(config.paired_origins.len(), 0);
    assert!(config.section_commands.is_empty());
    assert!(!config.allow_review_actions);

    let raw = fs::read_to_string(Config::path(&home)).expect("read config");
    let document: serde_json::Value = serde_json::from_str(&raw).expect("config json");
    assert_eq!(document["port"], 8765);
    assert_eq!(document["auto_file_captures"], false);
    assert!(document["default_section_id"].is_null());
    assert_eq!(document["paired_origins"], serde_json::json!([]));
    assert_eq!(document["section_commands"], serde_json::json!({}));
    assert_eq!(document["allow_review_actions"], false);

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

    let section = SectionId::new();
    let config = Config {
        port: 7000,
        auto_file_captures: true,
        default_section_id: Some(SectionId::new()),
        paired_origins: vec!["chrome-extension://bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string()],
        section_commands: BTreeMap::from([(
            section.to_string(),
            CommandSpec {
                refresh: vec!["/usr/bin/research".to_string(), "--section".to_string()],
                audit: vec!["/usr/bin/audit".to_string()],
            },
        )]),
        allow_review_actions: true,
        reader_font_size: ReaderFontSize::Large,
        reader_line_width: ReaderLineWidth::Wide,
        calendar_awareness: true,
        bench_guide_seen: true,
        widget_minutes: 30,
    };
    config.save(home).expect("save");

    let loaded = Config::load(home).expect("load");
    assert_eq!(loaded, config);
    assert!(loaded.allow_review_actions);
    assert_eq!(
        loaded.section_commands[&section.to_string()].refresh,
        vec!["/usr/bin/research", "--section"]
    );
}

#[test]
fn allow_review_actions_defaults_false_and_round_trips_true() {
    let directory = tempfile::tempdir().expect("tempdir");
    let home = directory.path();

    // An older config without the field still opens with the safe default.
    fs::create_dir_all(home).expect("create home");
    fs::write(Config::path(home), r#"{"port":7000}"#).expect("write old config");
    let loaded = Config::load(home).expect("load old config");
    assert!(!loaded.allow_review_actions);

    let enabled = Config {
        allow_review_actions: true,
        ..loaded
    };
    enabled.save(home).expect("save enabled config");
    let reloaded = Config::load(home).expect("reload");
    assert!(reloaded.allow_review_actions);

    let raw = fs::read_to_string(Config::path(home)).expect("read config");
    let document: serde_json::Value = serde_json::from_str(&raw).expect("config json");
    assert_eq!(document["allow_review_actions"], true);
}

#[test]
fn widget_minutes_default_to_fifteen_for_an_older_config() {
    let directory = tempfile::tempdir().expect("tempdir");
    let home = directory.path();
    fs::create_dir_all(home).expect("create home");
    fs::write(Config::path(home), r#"{"port":7000}"#).expect("write old config");
    assert_eq!(
        Config::load(home).expect("load").widget_minutes,
        lestuds_store::config::DEFAULT_WIDGET_MINUTES
    );
    assert_eq!(Config::default().widget_minutes, 15);
}

#[test]
fn invalid_section_commands_are_errors_and_are_not_reset() {
    let directory = tempfile::tempdir().expect("tempdir");
    let home = directory.path();
    fs::create_dir_all(home).expect("create home");
    let path = Config::path(home);
    let invalid = serde_json::json!({
        "section_commands": {
            "not-a-section-id": { "refresh": ["/bin/echo", "hi"] }
        }
    });
    let raw = serde_json::to_vec(&invalid).expect("encode");
    fs::write(&path, &raw).expect("write invalid commands");

    let error = Config::load(home).expect_err("invalid section key must fail");
    assert!(matches!(error, ConfigError::InvalidCommand(_)));
    assert_eq!(fs::read(&path).expect("read config"), raw);

    let mut config = Config::default();
    config.section_commands.insert(
        SectionId::new().to_string(),
        CommandSpec {
            refresh: vec![String::new()],
            audit: Vec::new(),
        },
    );
    let error = config.save(home).expect_err("empty executable must fail");
    assert!(matches!(error, ConfigError::InvalidCommand(_)));
    assert_eq!(fs::read(&path).expect("read config"), raw);
}

#[test]
fn bare_command_names_round_trip_but_relative_paths_are_rejected_at_save() {
    let directory = tempfile::tempdir().expect("tempdir");
    let home = directory.path();
    let section = SectionId::new();
    let mut config = Config::default();
    config.section_commands.insert(
        section.to_string(),
        CommandSpec {
            refresh: vec!["python3".to_string(), "worker.py".to_string()],
            audit: Vec::new(),
        },
    );
    config.save(home).expect("bare command name is allowed");
    let loaded = Config::load(home).expect("load bare command");
    assert_eq!(
        loaded.section_commands[&section.to_string()].refresh,
        vec!["python3", "worker.py"]
    );

    config.section_commands.insert(
        section.to_string(),
        CommandSpec {
            refresh: vec!["./worker.py".to_string()],
            audit: Vec::new(),
        },
    );
    let error = config
        .save(home)
        .expect_err("relative path must fail at save");
    assert!(matches!(error, ConfigError::InvalidCommand(_)));

    // Loading does not lock the user out: a config written elsewhere with a
    // relative path still opens and can be repaired by Settings.
    let key = section.to_string();
    let raw = serde_json::json!({
        "section_commands": {
            key: { "refresh": ["./worker.py"] }
        }
    });
    fs::write(
        Config::path(home),
        serde_json::to_vec(&raw).expect("encode"),
    )
    .expect("write");
    let loaded = Config::load(home).expect("load relative command");
    assert_eq!(
        loaded.section_commands[&section.to_string()].refresh,
        vec!["./worker.py"]
    );
}

#[test]
fn section_command_keys_must_be_canonical_section_ids() {
    let directory = tempfile::tempdir().expect("tempdir");
    let home = directory.path();
    fs::create_dir_all(home).expect("create home");
    let uppercase = SectionId::new().to_string().to_uppercase();
    let invalid = serde_json::json!({
        "section_commands": {
            uppercase: { "refresh": ["/bin/echo", "hi"] }
        }
    });
    fs::write(
        Config::path(home),
        serde_json::to_vec(&invalid).expect("encode"),
    )
    .expect("write");
    let error = Config::load(home).expect_err("non-canonical key must fail");
    assert!(matches!(error, ConfigError::InvalidCommand(_)));
}

#[test]
fn section_command_arguments_may_not_contain_nul_bytes() {
    let directory = tempfile::tempdir().expect("tempdir");
    let mut config = Config::default();
    config.section_commands.insert(
        SectionId::new().to_string(),
        CommandSpec {
            refresh: Vec::new(),
            audit: vec!["/bin/echo".to_string(), "bad\0argument".to_string()],
        },
    );

    let error = config
        .save(directory.path())
        .expect_err("NUL argument must fail");
    assert!(matches!(error, ConfigError::InvalidCommand(_)));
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

#[test]
fn an_existing_world_readable_token_is_restricted_to_owner_only() {
    let directory = tempfile::tempdir().expect("tempdir");
    let home = directory.path();
    let token = Token::load_or_create(home).expect("token");
    let path = Token::path(home);

    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).expect("make token readable");
    assert_eq!(token_mode(&path), 0o644);

    let loaded = Token::load_or_create(home).expect("reload token");
    assert_eq!(loaded.expose(), token.expose());
    assert_eq!(token_mode(&path), 0o600);
}

#[test]
fn a_same_length_one_character_different_token_is_rejected() {
    let directory = tempfile::tempdir().expect("tempdir");
    let token = Token::load_or_create(directory.path()).expect("token");
    let original = token.expose();

    let mut near_miss = String::with_capacity(original.len());
    let mut characters = original.chars();
    let first = characters.next().expect("token is not empty");
    near_miss.push(if first == 'A' { 'B' } else { 'A' });
    near_miss.extend(characters);

    assert_eq!(near_miss.len(), original.len());
    assert_ne!(near_miss, original);
    assert!(!token.verify(&near_miss));
}

#[test]
fn concurrent_initialization_converges_on_one_token() {
    for _ in 0..10 {
        let directory = tempfile::tempdir().expect("tempdir");
        let home = Arc::new(directory.path().to_path_buf());
        let barrier = Arc::new(Barrier::new(8));

        let mut threads = Vec::with_capacity(8);
        for _ in 0..8 {
            let home = Arc::clone(&home);
            let barrier = Arc::clone(&barrier);
            threads.push(std::thread::spawn(move || {
                barrier.wait();
                let (_config, token) = init(home.as_path()).expect("init");
                token.expose().to_string()
            }));
        }

        let mut tokens = Vec::with_capacity(threads.len());
        for thread in threads {
            tokens.push(thread.join().expect("join"));
        }
        let first = tokens.first().expect("at least one token");
        assert!(
            tokens.iter().all(|token| token == first),
            "racing initializers must converge: {tokens:?}"
        );
    }
}

#[test]
fn rotate_replaces_the_token_and_the_file() {
    let directory = tempfile::tempdir().expect("tempdir");
    let home = directory.path();
    let old = Token::load_or_create(home).expect("token");
    let old_value = old.expose().to_string();

    let rotated = Token::rotate(home).expect("rotate");
    assert_ne!(rotated.expose(), old_value);
    assert_eq!(
        fs::read_to_string(Token::path(home)).expect("read rotated token"),
        rotated.expose()
    );
    assert_eq!(token_mode(&Token::path(home)), 0o600);

    let reloaded = Token::load_or_create(home).expect("reload token");
    assert!(!reloaded.verify(&old_value));
    assert!(reloaded.verify(rotated.expose()));
}

#[test]
fn capture_destination_applies_auto_file_and_reports_a_stale_default() {
    let directory = tempfile::tempdir().expect("tempdir");
    let home = directory.path();
    let mut store = Store::open(&home.join("lestuds.db")).expect("store");
    store.migrate().expect("migrate");

    let lane = Section {
        id: SectionId::new(),
        name: "Study".to_owned(),
        kind: SectionKind::Evergreen,
        position: 0,
        is_focus: false,
        colour: None,
    };
    store.insert_section(&lane).expect("lane");

    let mut config = Config::default();
    assert_eq!(
        config.capture_destination(&store).expect("destination"),
        lestuds_store::CaptureDestination {
            section_id: None,
            stale_default: None,
        }
    );

    config.auto_file_captures = true;
    config.default_section_id = Some(lane.id);
    assert_eq!(
        config
            .capture_destination(&store)
            .expect("auto-file destination"),
        lestuds_store::CaptureDestination {
            section_id: Some(lane.id),
            stale_default: None,
        }
    );

    config.auto_file_captures = false;
    assert_eq!(
        config.capture_destination(&store).expect("off destination"),
        lestuds_store::CaptureDestination {
            section_id: None,
            stale_default: None,
        },
        "auto-file off ignores a configured default"
    );

    let stale = SectionId::new();
    config.auto_file_captures = true;
    config.default_section_id = Some(stale);
    assert_eq!(
        config
            .capture_destination(&store)
            .expect("stale destination"),
        lestuds_store::CaptureDestination {
            section_id: None,
            stale_default: Some(stale),
        }
    );
}

#[test]
fn ensure_section_stores_the_trimmed_display_name() {
    let directory = tempfile::tempdir().expect("tempdir");
    let mut store = Store::open(&directory.path().join("lestuds.db")).expect("store");
    store.migrate().expect("migrate");

    let section = store
        .ensure_section("  AI fundamentals  ", &mut UuidGen, SystemClock.now())
        .expect("ensure section");
    assert_eq!(section.name, "AI fundamentals");

    let again = store
        .ensure_section("ai FUNDAMENTALS", &mut UuidGen, SystemClock.now())
        .expect("case-insensitive lookup");
    assert_eq!(again.id, section.id);
    assert_eq!(again.name, "AI fundamentals");
}

fn token_mode(path: &std::path::Path) -> u32 {
    fs::metadata(path)
        .expect("token metadata")
        .permissions()
        .mode()
        & 0o777
}

#[test]
fn reader_settings_default_to_medium_and_round_trip() {
    let directory = tempfile::tempdir().expect("tempdir");
    let home = directory.path();

    let defaults = Config::default();
    assert_eq!(defaults.reader_font_size, ReaderFontSize::Medium);
    assert_eq!(defaults.reader_line_width, ReaderLineWidth::Medium);

    // An older document without these fields still opens with the defaults.
    fs::create_dir_all(home).expect("create home");
    fs::write(Config::path(home), r#"{"port":7000}"#).expect("write old config");
    let loaded = Config::load(home).expect("load old config");
    assert_eq!(loaded.reader_font_size, ReaderFontSize::Medium);
    assert_eq!(loaded.reader_line_width, ReaderLineWidth::Medium);

    let configured = Config {
        reader_font_size: ReaderFontSize::Large,
        reader_line_width: ReaderLineWidth::Narrow,
        ..loaded
    };
    configured.save(home).expect("save");
    let reloaded = Config::load(home).expect("reload");
    assert_eq!(reloaded.reader_font_size, ReaderFontSize::Large);
    assert_eq!(reloaded.reader_line_width, ReaderLineWidth::Narrow);

    let raw = fs::read_to_string(Config::path(home)).expect("read config");
    let document: serde_json::Value = serde_json::from_str(&raw).expect("config json");
    assert_eq!(document["reader_font_size"], "l");
    assert_eq!(document["reader_line_width"], "narrow");
}

#[test]
fn invalid_reader_settings_are_reported_and_never_reset() {
    let directory = tempfile::tempdir().expect("tempdir");
    let home = directory.path();
    fs::create_dir_all(home).expect("create home");
    let invalid = serde_json::json!({ "reader_font_size": "huge" });
    let raw = serde_json::to_vec(&invalid).expect("encode");
    fs::write(Config::path(home), &raw).expect("write invalid config");

    assert!(Config::load(home).is_err());
    let untouched = fs::read(Config::path(home)).expect("read config");
    assert_eq!(untouched, raw);
}

#[test]
fn reader_settings_step_without_leaving_their_bounds() {
    assert_eq!(ReaderFontSize::Small.next(), ReaderFontSize::Medium);
    assert_eq!(ReaderFontSize::Large.next(), ReaderFontSize::Large);
    assert_eq!(ReaderFontSize::Small.previous(), ReaderFontSize::Small);
    assert_eq!(ReaderFontSize::Medium.label(), "M");
    assert_eq!(ReaderLineWidth::Narrow.next(), ReaderLineWidth::Medium);
    assert_eq!(ReaderLineWidth::Wide.next(), ReaderLineWidth::Wide);
    assert_eq!(ReaderLineWidth::Wide.label(), "Wide");
}

#[test]
fn calendar_awareness_defaults_off_and_round_trips() {
    let directory = tempfile::tempdir().expect("tempdir");
    let home = directory.path();

    assert!(!Config::default().calendar_awareness);

    // A config written before M7 has no key and loads as off.
    fs::create_dir_all(home).expect("create home");
    fs::write(Config::path(home), r#"{"port":7000}"#).expect("write old config");
    let loaded = Config::load(home).expect("load old config");
    assert!(!loaded.calendar_awareness);
    assert!(!loaded.bench_guide_seen, "an old config shows the guide");

    let enabled = Config {
        calendar_awareness: true,
        ..loaded
    };
    enabled.save(home).expect("save");
    assert!(Config::load(home).expect("reload").calendar_awareness);

    let raw = fs::read_to_string(Config::path(home)).expect("read config");
    let document: serde_json::Value = serde_json::from_str(&raw).expect("config json");
    assert_eq!(document["calendar_awareness"], true);
}
