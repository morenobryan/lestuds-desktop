//! Settings state, config mutation and token rotation, without GPUI.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::sync::Arc;

use lestuds_api::ConfigLock;
use lestuds_desktop::settings::{SettingsError, SettingsService, SettingsState};
use lestuds_desktop::{Controller, HostedApi};
use lestuds_store::config::{init, Config, Token};
use time::OffsetDateTime;
use tokio::sync::RwLock;

fn block_on<F: std::future::Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
        .block_on(future)
}

fn service(home: &Path) -> (SettingsService, Arc<RwLock<Config>>, Arc<RwLock<Token>>) {
    let (config, token) = init(home).expect("init config and token");
    let config = Arc::new(RwLock::new(config));
    let token = Arc::new(RwLock::new(token));
    let lock: ConfigLock = Arc::new(tokio::sync::Mutex::new(()));
    let service = SettingsService::new(
        home.to_path_buf(),
        Arc::clone(&config),
        Arc::clone(&token),
        lock,
    );
    (service, config, token)
}

fn token_tail(token: &str) -> String {
    let mut chars: Vec<char> = token.chars().collect();
    let start = chars.len().saturating_sub(4);
    chars.drain(..start);
    chars.into_iter().collect()
}

fn capture(addr: SocketAddr, token: &str, body: &str) -> u16 {
    let mut stream = TcpStream::connect(addr).expect("connect API");
    let request = format!(
        "POST /api/v1/items HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream
        .write_all(request.as_bytes())
        .expect("write capture request");
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .expect("read capture response");
    response
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|status| status.parse().ok())
        .expect("HTTP status")
}

#[test]
fn the_snapshot_exposes_only_the_last_four_token_characters() {
    let home = tempfile::tempdir().expect("tempdir");
    let (service, _config, token) = service(home.path());
    let full = token.try_read().expect("token").expose().to_string();

    let state = block_on(service.snapshot());
    assert_eq!(state.token_tail, token_tail(&full));
    assert_eq!(state.token_tail.len(), 4);
    assert_ne!(state.token_tail, full);

    let debug = format!("{state:?}");
    assert!(!debug.contains(&full), "snapshot debug leaked the token");
    assert_eq!(
        SettingsState::from_config(&Config::default(), &full).token_tail,
        token_tail(&full)
    );
}

#[test]
fn set_port_rejects_zero_without_writing_and_accepts_a_valid_port() {
    let home = tempfile::tempdir().expect("tempdir");
    let (service, _config, _token) = service(home.path());
    let path = Config::path(home.path());
    let before = std::fs::read(&path).expect("read config");

    let error = block_on(service.set_port(0)).expect_err("zero is not a port");
    assert!(matches!(error, SettingsError::InvalidPort));
    assert_eq!(
        std::fs::read(&path).expect("read config"),
        before,
        "an invalid port must not rewrite config.json"
    );

    let state = block_on(service.set_port(18765)).expect("valid port");
    assert_eq!(state.port, 18765);
    let stored = Config::load(home.path()).expect("reload config");
    assert_eq!(stored.port, 18765);
}

#[test]
fn remove_origin_persists_and_updates_the_live_snapshot() {
    let home = tempfile::tempdir().expect("tempdir");
    let (service, config, _token) = service(home.path());
    let first = "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let second = "chrome-extension://bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    {
        let mut live = config.try_write().expect("config");
        live.paired_origins = vec![first.to_string(), second.to_string()];
        live.save(home.path()).expect("save config");
    }

    let state = block_on(service.remove_origin(first)).expect("remove origin");
    assert_eq!(state.paired_origins, vec![second.to_string()]);

    let live = config.try_read().expect("config");
    assert_eq!(live.paired_origins, vec![second.to_string()]);
    let stored = Config::load(home.path()).expect("reload config");
    assert_eq!(stored.paired_origins, vec![second.to_string()]);
}

#[test]
fn set_auto_file_persists_and_is_visible_in_the_snapshot() {
    let home = tempfile::tempdir().expect("tempdir");
    let (service, _config, _token) = service(home.path());

    let state = block_on(service.set_auto_file(true)).expect("enable auto-file");
    assert!(state.auto_file);
    assert!(
        Config::load(home.path())
            .expect("reload")
            .auto_file_captures
    );

    let state = block_on(service.set_auto_file(false)).expect("disable auto-file");
    assert!(!state.auto_file);
    assert!(
        !Config::load(home.path())
            .expect("reload")
            .auto_file_captures
    );
}

#[test]
fn rotate_token_requires_confirmation_then_swaps_the_live_token() {
    let home = tempfile::tempdir().expect("tempdir");
    let (service, _config, token) = service(home.path());
    let old = token.try_read().expect("token").expose().to_string();

    let error = block_on(service.rotate_token(false)).expect_err("confirmation is required");
    assert!(matches!(error, SettingsError::ConfirmationRequired));
    assert_eq!(
        token.try_read().expect("token").expose(),
        old,
        "an unconfirmed rotation must not change the live token"
    );

    let state = block_on(service.rotate_token(true)).expect("rotate token");
    let current = token.try_read().expect("token").expose().to_string();
    assert_ne!(current, old);
    assert_eq!(state.token_tail, token_tail(&current));

    let stored = std::fs::read_to_string(Token::path(home.path())).expect("token file");
    assert_eq!(stored, current, "the new token must be on disk");

    let clipboard = block_on(service.token_for_clipboard());
    assert_eq!(clipboard, current);
    let debug = format!("{state:?}");
    assert!(!debug.contains(&current), "snapshot debug leaked the token");
}

#[test]
fn settings_pairing_and_capture_writers_preserve_every_field() {
    let home = tempfile::tempdir().expect("tempdir");
    let controller = Controller::open(home.path()).expect("controller");
    let mut config = Config::load(home.path()).expect("config");
    config.port = 0;
    config.save(home.path()).expect("save port");
    let mut hosted = HostedApi::start(home.path(), controller.store());
    let addr = hosted.addr().expect("API running");
    let settings = hosted.settings().expect("settings service").clone();
    let pairing = hosted.pairing().expect("pairing manager").clone();
    let token = Token::load_or_create(home.path())
        .expect("token")
        .expose()
        .to_string();
    let origin = "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let request = pairing
        .request(origin, "Chrome", OffsetDateTime::now_utc())
        .expect("pair request");

    std::thread::scope(|scope| {
        let approval = scope.spawn(|| {
            block_on(pairing.approve(&request.id, OffsetDateTime::now_utc())).expect("approve");
        });
        let capture = scope.spawn(|| {
            let status = capture(
                addr,
                &token,
                r#"{"url":"https://example.com/settings-concurrent","title":"Settings concurrent","section_name":"Concurrent Lane"}"#,
            );
            assert_eq!(status, 201);
        });
        let writes = scope.spawn(|| {
            block_on(async {
                settings.set_auto_file(true).await?;
                settings.set_port(19234).await?;
                Ok::<_, SettingsError>(())
            })
            .expect("settings writes");
        });

        approval.join().expect("approval");
        capture.join().expect("capture");
        writes.join().expect("settings");
    });

    let stored = Config::load(home.path()).expect("reload config");
    assert_eq!(stored.port, 19234);
    assert!(stored.auto_file_captures);
    assert!(stored.paired_origins.iter().any(|paired| paired == origin));
    assert!(
        stored.default_section_id.is_some(),
        "the capture default must survive the other writers"
    );
    hosted.shutdown();
}

#[test]
fn refresh_reloads_a_config_changed_outside_the_service() {
    let home = tempfile::tempdir().expect("tempdir");
    let (service, _config, _token) = service(home.path());

    let mut changed = Config::load(home.path()).expect("config");
    changed.auto_file_captures = true;
    changed.port = 19001;
    changed
        .paired_origins
        .push("chrome-extension://cccccccccccccccccccccccccccccccc".to_string());
    changed.save(home.path()).expect("save externally");

    let state = block_on(service.refresh()).expect("refresh settings");
    assert_eq!(state.port, 19001);
    assert!(state.auto_file);
    assert_eq!(
        state.paired_origins,
        vec!["chrome-extension://cccccccccccccccccccccccccccccccc".to_string()]
    );
}
