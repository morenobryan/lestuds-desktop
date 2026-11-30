//! Settings state, config mutation and token rotation, without GPUI.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::{Arc, Barrier};
use std::time::Duration;

use lestuds_api::{install_config_read_hook, ConfigLock};
use lestuds_desktop::settings::{
    offline_settings_warning, port_note, port_saved_notice, remove_origin_help,
    remove_origin_success_notice, rotate_confirmation, rotate_success_notice, PortKeyAction,
    PortNote, SettingsAction, SettingsError, SettingsService, SettingsState, SettingsUi,
};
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

    // Every writer pauses after reading config and before saving. A missing
    // ConfigLock makes all three read the same old document and lose fields.
    let _hook = install_config_read_hook(|| std::thread::sleep(Duration::from_millis(60)));
    let barrier = Arc::new(Barrier::new(3));
    std::thread::scope(|scope| {
        let approval = {
            let barrier = Arc::clone(&barrier);
            scope.spawn(move || {
                barrier.wait();
                block_on(pairing.approve(&request.id, OffsetDateTime::now_utc())).expect("approve");
            })
        };
        let capture = {
            let barrier = Arc::clone(&barrier);
            scope.spawn(move || {
                barrier.wait();
                let status = capture(
                    addr,
                    &token,
                    r#"{"url":"https://example.com/settings-concurrent","title":"Settings concurrent","section_name":"Concurrent Lane"}"#,
                );
                assert_eq!(status, 201);
            })
        };
        let writes = {
            let barrier = Arc::clone(&barrier);
            scope.spawn(move || {
                barrier.wait();
                block_on(async {
                    settings.set_auto_file(true).await?;
                    settings.set_port(19234).await?;
                    Ok::<_, SettingsError>(())
                })
                .expect("settings writes");
            })
        };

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

fn sample_state(port: u16) -> SettingsState {
    SettingsState {
        port,
        token_tail: "abcd".to_string(),
        paired_origins: vec!["chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string()],
        auto_file: false,
        default_section: None,
    }
}

#[test]
fn port_editor_keys_validate_and_commit_without_gpui() {
    let mut ui = SettingsUi::default();
    ui.apply_success(SettingsAction::Refresh, sample_state(8765), None);
    ui.begin_port_edit();
    assert_eq!(ui.port_input, "8765");

    ui.port_input.clear();
    for key in ["1", "8", "7", "6", "5"] {
        assert_eq!(ui.port_key(key), PortKeyAction::None);
    }
    assert_eq!(ui.port_key("Enter"), PortKeyAction::Save(18765));

    ui.begin_port_edit();
    ui.port_input.clear();
    ui.port_key("0");
    assert_eq!(ui.port_key("Enter"), PortKeyAction::Invalid);
    assert!(ui.port_editing, "an invalid port must keep the editor open");
    assert!(ui
        .error
        .as_deref()
        .is_some_and(|error| error.contains("1 and 65535")));

    assert_eq!(ui.port_key("Escape"), PortKeyAction::Cancel);
    assert!(!ui.port_editing);
    assert_eq!(ui.port_input, "8765");
}

#[test]
fn an_unrelated_completion_does_not_reset_other_controls() {
    let mut ui = SettingsUi::default();
    ui.apply_success(SettingsAction::Refresh, sample_state(8765), None);
    ui.begin_port_edit();
    ui.request_rotate();
    ui.apply_success(
        SettingsAction::AutoFile,
        sample_state(8765),
        Some("toggle saved"),
    );
    assert!(ui.port_editing, "auto-file must not cancel port editing");
    assert!(
        ui.confirm_rotate,
        "auto-file must not cancel rotate confirmation"
    );
    assert_eq!(ui.port_input, "8765");

    ui.apply_success(SettingsAction::Rotate, sample_state(8765), Some("rotated"));
    assert!(!ui.confirm_rotate, "rotate owns its confirmation reset");

    ui.apply_success(SettingsAction::Port, sample_state(9000), Some("port saved"));
    assert!(!ui.port_editing, "the port action owns the editor reset");
    assert_eq!(ui.port_input, "9000");
}

#[test]
fn a_failure_clears_a_stale_success_notice() {
    let mut ui = SettingsUi::default();
    ui.apply_success(SettingsAction::AutoFile, sample_state(8765), Some("saved"));
    assert!(ui.notice.is_some());
    ui.apply_failure("save failed");
    assert!(
        ui.notice.is_none(),
        "a failure must not leave a success banner"
    );
    assert_eq!(ui.error.as_deref(), Some("save failed"));
}

#[test]
fn settings_actions_expose_only_valid_targets() {
    let mut ui = SettingsUi::default();
    assert!(ui.auto_file_target().is_none());
    assert!(!ui.can_copy());
    ui.apply_success(SettingsAction::Refresh, sample_state(8765), None);
    assert_eq!(ui.auto_file_target(), Some(true));
    assert!(ui.can_copy());
    assert_eq!(
        ui.remove_origin_target("chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
        Some("chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string())
    );
    assert!(ui
        .remove_origin_target("chrome-extension://bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")
        .is_none());
    ui.apply_copy_success("Token copied to the clipboard.");
    assert_eq!(ui.notice.as_deref(), Some("Token copied to the clipboard."));
    assert!(ui.error.is_none());
}

#[test]
fn port_messaging_distinguishes_running_conflict_and_unavailable() {
    assert_eq!(port_note(8765, Some(8765)), PortNote::RunningSame);
    assert_eq!(port_note(9000, Some(8765)), PortNote::RestartRequired);
    assert_eq!(port_note(8765, None), PortNote::Unavailable);
    assert!(!SettingsService::port_requires_restart(8765, None));
    assert!(!SettingsService::port_requires_restart(8765, Some(8765)));
    assert!(SettingsService::port_requires_restart(9000, Some(8765)));
    assert!(!port_saved_notice(8765, Some(8765)).contains("Restart"));
    assert!(port_saved_notice(9000, Some(8765)).contains("Restart"));
    assert!(!port_saved_notice(8765, None).contains("already uses"));
    assert!(offline_settings_warning(true).is_none());
    let warning = offline_settings_warning(false).expect("offline warning");
    assert!(warning.contains("lestuds serve"));
    assert!(warning.contains("token"));
    assert!(warning.contains("origins"));
    assert!(warning.contains("config.json"));
}

#[test]
fn offline_copy_scopes_rotate_and_remove_to_this_process() {
    assert!(!rotate_confirmation(true).contains("separate"));
    assert!(rotate_confirmation(false).contains("separate"));
    assert!(rotate_confirmation(false).contains("restarts"));
    assert!(!remove_origin_help(true).contains("disk"));
    assert!(remove_origin_help(false).contains("disk"));
    assert!(remove_origin_help(false).contains("restarts"));
    assert!(rotate_success_notice(false).contains("keeps its old token"));
    assert!(!rotate_success_notice(true).contains("keeps its old token"));
    assert!(remove_origin_success_notice(false).contains("keeps its old origins"));
    assert!(!remove_origin_success_notice(true).contains("keeps its old origins"));
}

#[test]
fn refresh_reports_a_load_error_not_a_save_error() {
    let home = tempfile::tempdir().expect("tempdir");
    let (service, _config, _token) = service(home.path());
    std::fs::write(Config::path(home.path()), b"{ not json").expect("invalid config");

    let error = block_on(service.refresh()).expect_err("invalid config must fail");
    assert!(matches!(error, SettingsError::Load(_)));
    assert!(error.to_string().contains("load"), "error: {error}");
}

#[test]
fn a_failed_rotation_keeps_disk_and_live_tokens_equal() {
    let home = tempfile::tempdir().expect("tempdir");
    let (service, _config, token) = service(home.path());
    let old = token.try_read().expect("token").expose().to_string();
    let permissions = std::fs::metadata(home.path())
        .expect("home metadata")
        .permissions();
    let mut readonly = permissions.clone();
    readonly.set_mode(0o555);
    std::fs::set_permissions(home.path(), readonly).expect("make home read-only");

    let result = block_on(service.rotate_token(true));
    std::fs::set_permissions(home.path(), permissions).expect("restore home permissions");

    assert!(result.is_err(), "a protected write must not report success");
    assert_eq!(
        token.try_read().expect("token").expose(),
        old,
        "the live token must not change when the write fails"
    );
    assert_eq!(
        std::fs::read_to_string(Token::path(home.path())).expect("token file"),
        old,
        "disk and live tokens must agree after a failed rotation"
    );
}

#[test]
fn desktop_triage_remembers_the_last_section_in_config() {
    let home = tempfile::tempdir().expect("tempdir");
    let mut controller = Controller::open(home.path()).expect("controller");
    let (config, token) = init(home.path()).expect("init");
    let config = Arc::new(RwLock::new(config));
    let token = Arc::new(RwLock::new(token));
    let lock: ConfigLock = Arc::new(tokio::sync::Mutex::new(()));
    let settings = SettingsService::new(
        home.path().to_path_buf(),
        Arc::clone(&config),
        Arc::clone(&token),
        lock,
    );
    controller.set_settings(Some(settings));

    let now = OffsetDateTime::now_utc();
    controller
        .capture("https://example.test/triage-default", now)
        .expect("capture");
    let item = controller.inbox().first().expect("inbox item").id;
    controller
        .triage(item, "Study", Some(9), now)
        .expect("triage");

    let stored = Config::load(home.path()).expect("reload config");
    let expected = controller
        .sections()
        .iter()
        .find(|section| section.name == "Study")
        .expect("Study section")
        .id;
    assert_eq!(stored.default_section_id, Some(expected));
}
