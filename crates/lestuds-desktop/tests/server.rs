//! App hosting fallback and change-inbox forwarding, without GPUI.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::net::TcpListener;
use std::thread;
use std::time::{Duration, Instant};

use lestuds_api::{ChangeEvent, ChangeKind};
use lestuds_desktop::server::{ChangeInbox, HostedApi, ServerState};
use lestuds_desktop::Controller;
use lestuds_store::config::Config;
use tokio::sync::broadcast;

fn wait_until(mut condition: impl FnMut() -> bool, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    condition()
}

#[test]
fn change_inbox_forwards_events_and_stays_quiet_without_them() {
    let (events, receiver) = broadcast::channel(8);
    let inbox = ChangeInbox::spawn(receiver).expect("change inbox");

    thread::sleep(Duration::from_millis(120));
    assert!(
        !inbox.take_pending(),
        "no event must mean no scheduled refresh"
    );

    events
        .send(ChangeEvent::new(ChangeKind::Captured))
        .expect("send event");
    assert!(
        wait_until(|| inbox.has_pending(), Duration::from_secs(2)),
        "the std thread must forward a broadcast into the queue"
    );
    assert!(
        inbox.take_pending(),
        "the first drain schedules one refresh"
    );
    assert!(!inbox.take_pending(), "a drain clears the debounced flag");

    events
        .send(ChangeEvent::new(ChangeKind::Extracted))
        .expect("send second event");
    assert!(wait_until(|| inbox.has_pending(), Duration::from_secs(2)));
    assert!(inbox.take_pending());
}

#[test]
fn occupied_port_reports_unavailable_and_leaves_the_controller_usable() {
    let home = tempfile::tempdir().expect("tempdir");
    let controller = Controller::open(home.path()).expect("controller opens");
    let blocker = TcpListener::bind(("127.0.0.1", 0)).expect("blocker");
    let port = blocker.local_addr().expect("addr").port();
    let mut config = Config::load(home.path()).expect("config");
    config.port = port;
    config.save(home.path()).expect("save config");

    let mut hosted = HostedApi::start(home.path(), controller.store());
    match hosted.state() {
        ServerState::Unavailable(message) => {
            assert!(
                message.contains("API unavailable (port in use)"),
                "message: {message}"
            );
        }
        ServerState::Running(_) => panic!("the occupied port must not bind"),
    }
    assert!(
        controller.inbox().is_empty(),
        "the study loop must keep working without the API"
    );
    hosted.shutdown();
    drop(blocker);
}

#[test]
fn a_free_port_starts_a_running_server() {
    let home = tempfile::tempdir().expect("tempdir");
    let controller = Controller::open(home.path()).expect("controller opens");
    let mut config = Config::load(home.path()).expect("config");
    config.port = 0;
    config.save(home.path()).expect("save config");

    let hosted = HostedApi::start(home.path(), controller.store());
    assert!(matches!(hosted.state(), ServerState::Running(_)));
    assert!(hosted.status_message().is_none());
    assert!(hosted.addr().is_some());
}
