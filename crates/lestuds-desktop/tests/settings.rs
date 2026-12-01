//! Settings state, config mutation and token rotation, without GPUI.

#![allow(
    clippy::assert_is_empty,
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
use lestuds_core::{Section, SectionKind, UuidGen};
use lestuds_desktop::settings::{
    command_key_route, offline_settings_warning, parse_command_argv, port_note, port_saved_notice,
    remove_origin_help, remove_origin_success_notice, rotate_confirmation, rotate_success_notice,
    CommandField, CommandKeyAction, CommandKeyRoute, CommandSave, PortKeyAction, PortNote,
    SectionCommandsState, SettingsAction, SettingsError, SettingsService, SettingsState,
    SettingsUi,
};
use lestuds_desktop::{Controller, HostedApi};
use lestuds_store::config::{init, CommandSpec, Config, ReaderFontSize, ReaderLineWidth, Token};
use lestuds_store::{paths, RunKind, Store};
use time::OffsetDateTime;
use tokio::sync::RwLock;

/// Serializes tests that install the process-wide config read hook.
static CONFIG_HOOK_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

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
    let _serial = CONFIG_HOOK_LOCK
        .lock()
        .expect("serialize config hook tests");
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
        section_commands: std::collections::BTreeMap::new(),
        reader_font_size: ReaderFontSize::Medium,
        reader_line_width: ReaderLineWidth::Medium,
        calendar_awareness: false,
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

fn seeded_sections(home: &Path) -> Vec<Section> {
    let mut store = Store::open(&paths::database_path(home)).expect("store");
    store.migrate().expect("migrate");
    for name in ["Alpha", "Beta"] {
        store
            .insert_section_with_kind(name, SectionKind::FastMoving, &UuidGen)
            .expect("section");
    }
    store.list_sections().expect("sections")
}

fn named<'a>(sections: &'a [Section], name: &str) -> &'a Section {
    sections
        .iter()
        .find(|section| section.name == name)
        .expect("named section")
}

const fn command_field(section: &Section, kind: RunKind) -> CommandField {
    CommandField {
        section: section.id,
        kind,
    }
}

#[test]
fn section_commands_round_trip_refresh_and_audit() {
    let home = tempfile::tempdir().expect("tempdir");
    let sections = seeded_sections(home.path());
    let (service, _config, _token) = service(home.path());
    let alpha = named(&sections, "Alpha");

    let snapshot = block_on(service.refresh()).expect("refresh config");
    let state = SectionCommandsState::from_commands(&sections, &snapshot.section_commands);
    assert_eq!(state.rows().len(), sections.len());
    let row = state.row(alpha.id).expect("alpha row");
    assert_eq!(row.name, "Alpha");
    assert!(row.refresh_input.is_empty());
    assert!(row.audit_input.is_empty());

    let state = block_on(service.save_section_command(
        &sections,
        command_field(alpha, RunKind::Refresh),
        " /usr/bin/true --fast ",
    ))
    .expect("save refresh");
    let row = state.row(alpha.id).expect("alpha row");
    assert_eq!(row.refresh_input, "/usr/bin/true --fast");
    assert!(row.audit_input.is_empty());
    assert!(!row.is_dirty(RunKind::Refresh));
    assert!(!state.has_unsaved());

    let stored = Config::load(home.path()).expect("reload config");
    let spec = stored
        .section_commands
        .get(&alpha.id.to_string())
        .expect("stored commands");
    assert_eq!(spec.refresh, vec!["/usr/bin/true", "--fast"]);
    assert!(spec.audit.is_empty());

    let state = block_on(service.save_section_command(
        &sections,
        command_field(alpha, RunKind::Audit),
        "python3 audit.py --deep",
    ))
    .expect("save audit");
    let row = state.row(alpha.id).expect("alpha row");
    assert_eq!(row.refresh_input, "/usr/bin/true --fast");
    assert_eq!(row.audit_input, "python3 audit.py --deep");

    let snapshot = block_on(service.snapshot());
    let spec = snapshot
        .section_commands
        .get(&alpha.id.to_string())
        .expect("snapshot commands");
    assert_eq!(spec.refresh, vec!["/usr/bin/true", "--fast"]);
    assert_eq!(spec.audit, vec!["python3", "audit.py", "--deep"]);
}

#[test]
fn empty_section_command_input_clears_only_that_command() {
    let home = tempfile::tempdir().expect("tempdir");
    let sections = seeded_sections(home.path());
    let (service, _config, _token) = service(home.path());
    let alpha = named(&sections, "Alpha");

    block_on(service.save_section_command(
        &sections,
        command_field(alpha, RunKind::Refresh),
        "/usr/bin/refresh --now",
    ))
    .expect("save refresh");
    block_on(service.save_section_command(
        &sections,
        command_field(alpha, RunKind::Audit),
        "audit-tool --deep",
    ))
    .expect("save audit");

    let state = block_on(service.save_section_command(
        &sections,
        command_field(alpha, RunKind::Refresh),
        "   ",
    ))
    .expect("clear refresh");
    let row = state.row(alpha.id).expect("alpha row");
    assert!(row.refresh_input.is_empty());
    assert_eq!(row.audit_input, "audit-tool --deep");
    let stored = Config::load(home.path()).expect("reload config");
    let spec = stored
        .section_commands
        .get(&alpha.id.to_string())
        .expect("audit remains");
    assert!(spec.refresh.is_empty());
    assert_eq!(spec.audit, vec!["audit-tool", "--deep"]);

    let state =
        block_on(service.save_section_command(&sections, command_field(alpha, RunKind::Audit), ""))
            .expect("clear audit");
    let row = state.row(alpha.id).expect("alpha row");
    assert!(row.refresh_input.is_empty());
    assert!(row.audit_input.is_empty());
    let stored = Config::load(home.path()).expect("reload config");
    assert!(
        !stored.section_commands.contains_key(&alpha.id.to_string()),
        "a section with no commands must not keep an empty entry"
    );
}

#[test]
fn saving_one_section_leaves_other_commands_untouched() {
    let home = tempfile::tempdir().expect("tempdir");
    let sections = seeded_sections(home.path());
    let (service, _config, _token) = service(home.path());
    let alpha = named(&sections, "Alpha");
    let beta = named(&sections, "Beta");

    block_on(service.save_section_command(
        &sections,
        command_field(alpha, RunKind::Refresh),
        "/usr/bin/alpha-refresh",
    ))
    .expect("alpha refresh");
    block_on(service.save_section_command(
        &sections,
        command_field(alpha, RunKind::Audit),
        "alpha-audit --one",
    ))
    .expect("alpha audit");
    block_on(service.save_section_command(
        &sections,
        command_field(beta, RunKind::Refresh),
        "beta-refresh --two",
    ))
    .expect("beta refresh");

    let state = block_on(service.save_section_command(
        &sections,
        command_field(alpha, RunKind::Refresh),
        "/usr/bin/alpha-refresh --changed",
    ))
    .expect("change alpha refresh");
    let alpha_row = state.row(alpha.id).expect("alpha row");
    assert_eq!(alpha_row.refresh_input, "/usr/bin/alpha-refresh --changed");
    assert_eq!(alpha_row.audit_input, "alpha-audit --one");
    let beta_row = state.row(beta.id).expect("beta row");
    assert_eq!(beta_row.refresh_input, "beta-refresh --two");
    assert!(beta_row.audit_input.is_empty());

    let stored = Config::load(home.path()).expect("reload config");
    assert_eq!(
        stored.section_commands[&beta.id.to_string()].refresh,
        vec!["beta-refresh", "--two"]
    );
    assert_eq!(
        stored.section_commands[&alpha.id.to_string()].audit,
        vec!["alpha-audit", "--one"]
    );
}

#[test]
fn relative_executable_paths_are_rejected_without_writing() {
    let home = tempfile::tempdir().expect("tempdir");
    let sections = seeded_sections(home.path());
    let (service, _config, _token) = service(home.path());
    let alpha = named(&sections, "Alpha");
    let path = Config::path(home.path());
    let before = std::fs::read(&path).expect("read config");

    for input in ["./script.sh --flag", "bin/tool", "scripts/run"] {
        let error = block_on(service.save_section_command(
            &sections,
            command_field(alpha, RunKind::Refresh),
            input,
        ))
        .expect_err("relative paths are invalid");
        assert!(
            matches!(error, SettingsError::InvalidCommand(_)),
            "unexpected error: {error}"
        );
        assert_eq!(
            std::fs::read(&path).expect("read config"),
            before,
            "an invalid command must not rewrite config.json"
        );
    }

    let state = block_on(service.save_section_command(
        &sections,
        command_field(alpha, RunKind::Refresh),
        "bare-command --flag",
    ))
    .expect("bare executable is allowed");
    assert_eq!(
        state.row(alpha.id).expect("row").refresh_input,
        "bare-command --flag"
    );

    block_on(service.save_section_command(
        &sections,
        command_field(alpha, RunKind::Audit),
        "/usr/local/bin/audit --deep",
    ))
    .expect("absolute executable is allowed");
    assert_eq!(
        Config::load(home.path()).expect("config").section_commands[&alpha.id.to_string()].audit,
        vec!["/usr/local/bin/audit", "--deep"]
    );
}

#[test]
fn section_command_parsing_splits_on_whitespace_only() {
    assert!(parse_command_argv("  ").expect("empty").is_empty());
    assert_eq!(
        parse_command_argv("/bin/echo \"two words\"").expect("parse"),
        vec!["/bin/echo", "\"two", "words\""],
        "quotes are literal because no shell parses the input"
    );
    assert!(parse_command_argv("./relative").is_err());
    assert!(parse_command_argv("bare\t--tabbed\n--lines").is_ok());
}

#[test]
fn loading_section_commands_reads_the_current_config() {
    let home = tempfile::tempdir().expect("tempdir");
    let sections = seeded_sections(home.path());
    let (service, _config, _token) = service(home.path());
    let alpha = named(&sections, "Alpha");

    let mut config = Config::load(home.path()).expect("config");
    config.section_commands.insert(
        alpha.id.to_string(),
        CommandSpec {
            refresh: vec!["external".to_string(), "--edit".to_string()],
            audit: vec![],
        },
    );
    config.save(home.path()).expect("save external config");

    let snapshot = block_on(service.refresh()).expect("refresh config");
    let state = SectionCommandsState::from_commands(&sections, &snapshot.section_commands);
    assert_eq!(
        state.row(alpha.id).expect("alpha row").refresh_input,
        "external --edit"
    );
}

#[test]
fn concurrent_section_command_and_settings_writes_preserve_every_field() {
    let _serial = CONFIG_HOOK_LOCK
        .lock()
        .expect("serialize config hook tests");
    let home = tempfile::tempdir().expect("tempdir");
    let sections = seeded_sections(home.path());
    let (service, _config, _token) = service(home.path());
    let alpha = named(&sections, "Alpha");
    let field = command_field(alpha, RunKind::Refresh);

    // Every writer pauses after reading config and before saving. A missing
    // ConfigLock makes all three read the same old document and lose fields.
    let _hook = install_config_read_hook(|| std::thread::sleep(Duration::from_millis(60)));
    let barrier = Arc::new(Barrier::new(3));
    std::thread::scope(|scope| {
        let commands = {
            let service = service.clone();
            let sections = sections.clone();
            let barrier = Arc::clone(&barrier);
            scope.spawn(move || {
                barrier.wait();
                block_on(service.save_section_command(
                    &sections,
                    field,
                    "/usr/bin/refresh --concurrent",
                ))
                .expect("save section command");
            })
        };
        let port = {
            let service = service.clone();
            let barrier = Arc::clone(&barrier);
            scope.spawn(move || {
                barrier.wait();
                block_on(service.set_port(19235)).expect("save port");
            })
        };
        let auto_file = {
            let service = service.clone();
            let barrier = Arc::clone(&barrier);
            scope.spawn(move || {
                barrier.wait();
                block_on(service.set_auto_file(true)).expect("save auto-file");
            })
        };

        commands.join().expect("commands");
        port.join().expect("port");
        auto_file.join().expect("auto-file");
    });

    let stored = Config::load(home.path()).expect("reload config");
    assert_eq!(stored.port, 19235);
    assert!(stored.auto_file_captures);
    assert_eq!(
        stored.section_commands[&alpha.id.to_string()].refresh,
        vec!["/usr/bin/refresh", "--concurrent"]
    );
}

#[test]
fn section_commands_ui_edits_one_field_and_tracks_unsaved_changes() {
    let home = tempfile::tempdir().expect("tempdir");
    let sections = seeded_sections(home.path());
    let alpha = named(&sections, "Alpha");
    let beta = named(&sections, "Beta");
    let mut state =
        SectionCommandsState::from_commands(&sections, &Config::default().section_commands);

    assert_eq!(state.rows().len(), 2);
    assert_eq!(state.row(alpha.id).expect("alpha").name, "Alpha");
    assert_eq!(state.row(beta.id).expect("beta").name, "Beta");
    assert!(!state.has_unsaved());

    let alpha_refresh = command_field(alpha, RunKind::Refresh);
    let beta_refresh = command_field(beta, RunKind::Refresh);
    let beta_audit = command_field(beta, RunKind::Audit);
    state.begin_edit(alpha_refresh);
    assert_eq!(state.active(), Some(alpha_refresh));
    for character in "alpha-tool --flag".chars() {
        assert_eq!(
            state.input_key(&character.to_string()),
            CommandKeyAction::None
        );
    }
    assert_eq!(
        state.input_for(alpha_refresh),
        Some("alpha-tool --flag"),
        "typing edits the focused field"
    );
    assert_eq!(state.input_for(beta_refresh), Some(""));
    assert_eq!(state.input_for(beta_audit), Some(""));
    assert!(state.has_unsaved());
    assert_eq!(
        state.input_key("Enter"),
        CommandKeyAction::Save(alpha_refresh)
    );
    state.apply_saved(
        alpha_refresh,
        vec!["alpha-tool".to_string(), "--flag".to_string()],
        "Refresh command saved.",
    );
    assert_eq!(state.active(), None);
    assert!(!state.has_unsaved());
    assert_eq!(
        state.row(alpha.id).expect("alpha").notice.as_deref(),
        Some("Refresh command saved.")
    );

    state.begin_edit(beta_audit);
    assert_eq!(state.active(), Some(beta_audit));
    state.set_input(beta_audit, "beta-audit --deep");
    assert_eq!(state.input_for(beta_audit), Some("beta-audit --deep"));
    assert_eq!(
        state.input_for(alpha_refresh),
        Some("alpha-tool --flag"),
        "editing one section must not touch another"
    );
    assert!(state.row(beta.id).expect("beta").is_dirty(RunKind::Audit));
    assert!(!state
        .row(alpha.id)
        .expect("alpha")
        .is_dirty(RunKind::Refresh));
    state.apply_saved(
        alpha_refresh,
        vec!["alpha-tool".to_string(), "--flag".to_string()],
        "Refresh command saved again.",
    );
    assert!(
        state.row(beta.id).expect("beta").is_dirty(RunKind::Audit),
        "saving one field must not discard another section's unsaved edit"
    );
    assert_eq!(state.input_key("Escape"), CommandKeyAction::Cancel);
    assert_eq!(state.active(), None);

    state.set_row_error(alpha_refresh, "invalid executable");
    assert_eq!(
        state.row(alpha.id).expect("alpha").error.as_deref(),
        Some("invalid executable")
    );
    assert!(state.row(beta.id).expect("beta").error.is_none());
}

#[test]
fn invalid_section_command_sets_only_that_sections_error() {
    let home = tempfile::tempdir().expect("tempdir");
    let sections = seeded_sections(home.path());
    let (service, _config, _token) = service(home.path());
    let alpha = named(&sections, "Alpha");
    let beta = named(&sections, "Beta");
    let field = command_field(alpha, RunKind::Refresh);
    let mut state =
        SectionCommandsState::from_commands(&sections, &Config::default().section_commands);

    let error = block_on(service.save_section_command(&sections, field, "bin/tool"))
        .expect_err("relative path");
    state.set_row_error(field, error.to_string());

    assert!(state.row(alpha.id).expect("alpha").error.is_some());
    assert!(state.row(beta.id).expect("beta").error.is_none());
    assert!(!state.has_unsaved());
}

#[test]
fn settings_editors_are_mutually_exclusive_and_route_keys() {
    let home = tempfile::tempdir().expect("tempdir");
    let sections = seeded_sections(home.path());
    let alpha = named(&sections, "Alpha");
    let mut ui = SettingsUi::default();
    ui.apply_success(SettingsAction::Refresh, sample_state(8765), None);
    ui.section_commands =
        SectionCommandsState::from_commands(&sections, &Config::default().section_commands);
    let field = command_field(alpha, RunKind::Refresh);

    ui.begin_port_edit();
    assert!(ui.port_editing);
    ui.begin_command_edit(field);
    assert!(
        !ui.port_editing,
        "starting a command edit ends port editing"
    );
    assert_eq!(ui.section_commands.active(), Some(field));
    assert_eq!(
        ui.port_key("1"),
        PortKeyAction::None,
        "the port editor must not receive keys while a command field is focused"
    );
    assert_eq!(ui.section_commands.input_key("a"), CommandKeyAction::None);
    assert_eq!(ui.section_commands.input_for(field), Some("a"));

    ui.begin_port_edit();
    assert!(ui.port_editing);
    assert_eq!(
        ui.section_commands.active(),
        None,
        "starting a port edit clears the command field"
    );
    assert_eq!(
        ui.section_commands.input_key("b"),
        CommandKeyAction::None,
        "a command field must not receive keys while the port editor is focused"
    );
    ui.port_key("2");
    assert_eq!(ui.port_input, "87652");

    ui.cancel_edits();
    assert!(!ui.port_editing);
    assert_eq!(ui.section_commands.active(), None);
    assert_eq!(ui.port_input, "8765");
}

#[test]
fn unchanged_commands_are_not_reparsed_or_rewritten() {
    let home = tempfile::tempdir().expect("tempdir");
    let sections = seeded_sections(home.path());
    let alpha = named(&sections, "Alpha");

    let mut config = Config::load(home.path()).expect("config");
    config.section_commands.insert(
        alpha.id.to_string(),
        CommandSpec {
            refresh: vec!["/Users/me/My Tools/x".to_string()],
            audit: Vec::new(),
        },
    );
    let state = SectionCommandsState::from_commands(&sections, &config.section_commands);
    let row = state.row(alpha.id).expect("alpha row");
    let field = command_field(alpha, RunKind::Refresh);
    assert_eq!(row.input(RunKind::Refresh), "/Users/me/My Tools/x");
    assert!(
        row.is_lossy(RunKind::Refresh),
        "whitespace inside an argument cannot round-trip through the text field"
    );
    assert!(!row.is_dirty(RunKind::Refresh));
    assert_eq!(state.save_request(field), CommandSave::NoChange);
    assert_eq!(
        row.argv(RunKind::Refresh).to_vec(),
        vec!["/Users/me/My Tools/x".to_string()],
        "an unchanged Save must preserve the original argv"
    );

    let lossless = SectionCommandsState::from_commands(
        &sections,
        &std::collections::BTreeMap::from([(
            alpha.id.to_string(),
            CommandSpec {
                refresh: vec!["/usr/bin/tool".to_string(), "--flag".to_string()],
                audit: Vec::new(),
            },
        )]),
    );
    assert!(!lossless
        .row(alpha.id)
        .expect("lossless row")
        .is_lossy(RunKind::Refresh));
    assert_eq!(lossless.save_request(field), CommandSave::NoChange);

    let mut edited = state;
    edited.begin_edit(field);
    edited.set_input(field, "/Users/me/My Tools/y --new");
    assert_eq!(
        edited.save_request(field),
        CommandSave::Apply("/Users/me/My Tools/y --new".to_string()),
        "an explicit edit replaces the lossy stored argv"
    );
}

#[test]
fn saving_an_unchanged_lossy_command_through_the_service_is_a_no_op() {
    let home = tempfile::tempdir().expect("tempdir");
    let sections = seeded_sections(home.path());
    let (service, _config, _token) = service(home.path());
    let alpha = named(&sections, "Alpha");
    let field = command_field(alpha, RunKind::Refresh);

    let mut config = Config::load(home.path()).expect("config");
    config.section_commands.insert(
        alpha.id.to_string(),
        CommandSpec {
            refresh: vec!["/Users/me/My Tools/x".to_string()],
            audit: Vec::new(),
        },
    );
    config.save(home.path()).expect("save lossy argv");
    block_on(service.refresh()).expect("load external config");
    let path = Config::path(home.path());
    let before = std::fs::read(&path).expect("read config");

    let state = block_on(service.save_section_command(&sections, field, "/Users/me/My Tools/x"))
        .expect("unchanged save");

    assert_eq!(
        std::fs::read(&path).expect("read config"),
        before,
        "an unchanged lossy display must not rewrite config.json"
    );
    let stored = Config::load(home.path()).expect("reload config");
    assert_eq!(
        stored.section_commands[&alpha.id.to_string()].refresh,
        vec!["/Users/me/My Tools/x".to_string()],
        "the original single argument must survive"
    );
    assert_eq!(
        state
            .row(alpha.id)
            .expect("alpha row")
            .argv(RunKind::Refresh),
        ["/Users/me/My Tools/x".to_string()],
    );
}

#[test]
fn an_unchanged_invalid_command_is_not_reparsed_until_edited() {
    let home = tempfile::tempdir().expect("tempdir");
    let sections = seeded_sections(home.path());
    let (service, _config, _token) = service(home.path());
    let alpha = named(&sections, "Alpha");
    let field = command_field(alpha, RunKind::Refresh);

    let document = format!(
        r#"{{"port":8765,"section_commands":{{"{}":{{"refresh":["bin/tool"],"audit":[]}}}}}}"#,
        alpha.id
    );
    std::fs::write(Config::path(home.path()), document).expect("write external config");
    block_on(service.refresh()).expect("load external config");
    let path = Config::path(home.path());
    let before = std::fs::read(&path).expect("read config");

    let state = block_on(service.save_section_command(&sections, field, "bin/tool"))
        .expect("an unchanged field is not revalidated");
    assert_eq!(
        std::fs::read(&path).expect("read config"),
        before,
        "an unchanged command must not be rewritten"
    );
    assert_eq!(
        state
            .row(alpha.id)
            .expect("alpha row")
            .argv(RunKind::Refresh),
        ["bin/tool".to_string()]
    );

    let error = block_on(service.save_section_command(&sections, field, "bin/other"))
        .expect_err("editing to another relative path still validates");
    assert!(matches!(error, SettingsError::InvalidCommand(_)));
}

#[test]
fn applying_a_saved_command_clears_focus_and_preserves_other_edits() {
    let home = tempfile::tempdir().expect("tempdir");
    let sections = seeded_sections(home.path());
    let alpha = named(&sections, "Alpha");
    let beta = named(&sections, "Beta");
    let alpha_refresh = command_field(alpha, RunKind::Refresh);
    let beta_audit = command_field(beta, RunKind::Audit);

    let mut ui = SettingsUi::default();
    ui.apply_success(SettingsAction::Refresh, sample_state(8765), None);
    ui.section_commands =
        SectionCommandsState::from_commands(&sections, &Config::default().section_commands);
    ui.begin_command_edit(alpha_refresh);
    ui.section_commands
        .set_input(beta_audit, "unsaved beta --audit");

    ui.apply_saved_command(
        alpha_refresh,
        vec!["/usr/bin/alpha".to_string(), "--new".to_string()],
        "Refresh command saved.",
    );

    assert_eq!(ui.section_commands.active(), None);
    assert!(!ui.port_editing);
    let alpha_row = ui.section_commands.row(alpha.id).expect("alpha row");
    assert_eq!(alpha_row.refresh_input, "/usr/bin/alpha --new");
    assert!(!alpha_row.is_dirty(RunKind::Refresh));
    assert_eq!(
        alpha_row.notice.as_deref(),
        Some("Refresh command saved."),
        "the production apply path records the per-section notice"
    );
    assert_eq!(
        ui.section_commands.input_for(beta_audit),
        Some("unsaved beta --audit"),
        "saving one section must not discard another section's edit"
    );
    assert!(ui
        .section_commands
        .row(beta.id)
        .expect("beta row")
        .is_dirty(RunKind::Audit));
}

#[test]
fn command_fields_route_modifiers_and_append_pasted_text() {
    assert_eq!(
        command_key_route(false, false, false, "a"),
        CommandKeyRoute::Edit
    );
    assert_eq!(
        command_key_route(true, false, false, "v"),
        CommandKeyRoute::Paste
    );
    assert_eq!(
        command_key_route(true, false, false, "a"),
        CommandKeyRoute::Ignore,
        "Command+A must not insert a letter into the command field"
    );
    assert_eq!(
        command_key_route(false, true, false, "v"),
        CommandKeyRoute::Ignore
    );
    assert_eq!(
        command_key_route(false, false, true, "x"),
        CommandKeyRoute::Ignore
    );

    let home = tempfile::tempdir().expect("tempdir");
    let sections = seeded_sections(home.path());
    let alpha = named(&sections, "Alpha");
    let beta = named(&sections, "Beta");
    let field = command_field(alpha, RunKind::Refresh);
    let mut state =
        SectionCommandsState::from_commands(&sections, &Config::default().section_commands);
    state.begin_edit(field);
    state.append_text("echo hi\u{7}\n");
    assert_eq!(state.input_for(field), Some("echo hi"));
    assert_eq!(
        state.input_for(command_field(beta, RunKind::Refresh)),
        Some(""),
        "pasting into the focused field must not touch another section"
    );
}

#[test]
fn reader_settings_persist_under_the_shared_lock_and_reload() {
    let home = tempfile::tempdir().expect("tempdir");
    let (settings, config, _token) = service(home.path());

    let state = block_on(settings.snapshot());
    assert_eq!(state.reader_font_size, ReaderFontSize::Medium);
    assert_eq!(state.reader_line_width, ReaderLineWidth::Medium);

    let state =
        block_on(settings.set_reader_font_size(ReaderFontSize::Large)).expect("persist font size");
    assert_eq!(state.reader_font_size, ReaderFontSize::Large);
    assert_eq!(
        config.try_read().expect("live config").reader_font_size,
        ReaderFontSize::Large
    );

    let state = block_on(settings.set_reader_line_width(ReaderLineWidth::Narrow))
        .expect("persist line width");
    assert_eq!(state.reader_line_width, ReaderLineWidth::Narrow);

    let stored = Config::load(home.path()).expect("reload config");
    assert_eq!(stored.reader_font_size, ReaderFontSize::Large);
    assert_eq!(stored.reader_line_width, ReaderLineWidth::Narrow);

    // A fresh service over the same files sees both fields, so an app restart
    // keeps the typography.
    let (restarted, _, _) = service(home.path());
    let snapshot = block_on(restarted.snapshot());
    assert_eq!(snapshot.reader_font_size, ReaderFontSize::Large);
    assert_eq!(snapshot.reader_line_width, ReaderLineWidth::Narrow);
}

#[test]
fn a_new_controller_loads_persisted_reader_settings() {
    let home = tempfile::tempdir().expect("tempdir");
    let (settings, _config, _token) = service(home.path());
    block_on(settings.set_reader_font_size(ReaderFontSize::Small)).expect("persist font size");
    block_on(settings.set_reader_line_width(ReaderLineWidth::Wide)).expect("persist width");

    let controller = Controller::open(home.path()).expect("controller");
    assert_eq!(controller.reader_font_size(), ReaderFontSize::Small);
    assert_eq!(controller.reader_line_width(), ReaderLineWidth::Wide);
}

#[test]
fn a_reader_typography_save_never_rebuilds_the_command_editor() {
    use lestuds_desktop::SettingsAction;
    assert!(SettingsAction::Refresh.rebuilds_command_editor());
    assert!(!SettingsAction::ReaderTypography.rebuilds_command_editor());
    assert!(!SettingsAction::AutoFile.rebuilds_command_editor());
}

#[test]
fn calendar_awareness_persists_under_the_shared_lock_and_reload() {
    let home = tempfile::tempdir().expect("tempdir");
    let (settings, config, _token) = service(home.path());

    assert!(!block_on(settings.snapshot()).calendar_awareness);

    let state = block_on(settings.set_calendar_awareness(true)).expect("opt in");
    assert!(state.calendar_awareness);
    assert!(config.try_read().expect("live config").calendar_awareness);
    assert!(
        Config::load(home.path())
            .expect("reload")
            .calendar_awareness
    );

    let (restarted, _, _) = service(home.path());
    assert!(block_on(restarted.snapshot()).calendar_awareness);

    let state = block_on(settings.set_calendar_awareness(false)).expect("opt out");
    assert!(!state.calendar_awareness);
    assert!(
        !Config::load(home.path())
            .expect("reload")
            .calendar_awareness
    );
}

#[test]
fn a_calendar_save_never_rebuilds_the_command_editor() {
    use lestuds_desktop::SettingsAction;
    assert!(!SettingsAction::Calendar.rebuilds_command_editor());
}
