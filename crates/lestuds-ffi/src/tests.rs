//! The ABI exercised the way Swift calls it: C strings in, a callback out.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../lestuds-desktop/tests/support/mod.rs"]
mod support;

use std::collections::BTreeSet;
use std::ffi::{c_char, c_void, CStr, CString};
use std::path::Path;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use lestuds_store::config::{Channel, Config};
use serde_json::{json, Value};

use super::{
    lestuds_app_send, lestuds_app_start, lestuds_app_stop, lestuds_string_free, lestuds_sync_call,
    lestuds_sync_close, lestuds_sync_open, LestudsApp,
};

/// Everything the callback has received.
#[derive(Default)]
struct Collector {
    pushes: Mutex<Vec<Value>>,
    arrived: Condvar,
}

extern "C" fn collect(context: *mut c_void, json: *mut c_char) {
    // SAFETY: `context` is the `Collector` the test keeps alive until stop returns.
    let collector = unsafe { &*context.cast::<Collector>() };
    // SAFETY: `json` is a NUL-terminated string this crate produced with `into_raw`.
    let text = unsafe { CStr::from_ptr(json) }
        .to_string_lossy()
        .into_owned();
    // SAFETY: the callback owns `json` and frees it exactly once.
    unsafe { lestuds_string_free(json) };
    let value: Value = serde_json::from_str(&text).expect("push is JSON");
    collector.pushes.lock().unwrap().push(value);
    collector.arrived.notify_all();
}

impl Collector {
    fn context(&self) -> *mut c_void {
        std::ptr::from_ref(self).cast_mut().cast()
    }

    /// Wait for a push `accept` likes, scanning from the start each time.
    fn wait_for(&self, accept: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut pushes = self.pushes.lock().unwrap();
        loop {
            if let Some(found) = pushes.iter().find(|push| accept(push)) {
                return found.clone();
            }
            let left = deadline
                .checked_duration_since(Instant::now())
                .expect("no matching push in time");
            pushes = self.arrived.wait_timeout(pushes, left).unwrap().0;
        }
    }
}

fn c(text: &str) -> CString {
    CString::new(text).unwrap()
}

fn home_with_port_zero(dir: &Path) -> std::path::PathBuf {
    let home = dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let mut config = Config::load(&home).unwrap();
    config.port = 0;
    config.save(&home).unwrap();
    home
}

fn start(home: &Path, channel: Option<&str>, collector: &Collector) -> *mut LestudsApp {
    let home = c(home.to_str().unwrap());
    let channel = channel.map(c);
    // SAFETY: both strings outlive the call and the collector outlives the app.
    unsafe {
        lestuds_app_start(
            home.as_ptr(),
            channel
                .as_ref()
                .map_or(std::ptr::null(), |text| text.as_ptr()),
            Some(collect),
            collector.context(),
        )
    }
}

fn send(app: *mut LestudsApp, value: &Value) {
    let json = c(&value.to_string());
    // SAFETY: `app` is live and `json` is a valid C string.
    unsafe { lestuds_app_send(app, json.as_ptr()) };
}

fn stop(app: *mut LestudsApp) {
    // SAFETY: `app` came from start and is stopped once.
    unsafe { lestuds_app_stop(app) };
}

#[test]
fn start_push_send_stop_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let home = home_with_port_zero(dir.path());
    let collector = Collector::default();
    let app = start(&home, None, &collector);
    assert!(!app.is_null());

    let first = collector.wait_for(|_| true);
    assert_eq!(first["kind"], "state");

    send(app, &json!({"type": "navigate", "view": "inbox"}));
    collector.wait_for(|push| push["state"]["view"] == "inbox");
    stop(app);
}

#[test]
fn unopenable_home_pushes_fatal() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("not-a-directory");
    std::fs::write(&file, b"x").unwrap();
    let collector = Collector::default();
    let app = start(&file, None, &collector);
    assert!(!app.is_null());
    let push = collector.wait_for(|_| true);
    assert_eq!(push["kind"], "fatal", "{push}");
    stop(app);
}

#[test]
fn mismatched_channel_pushes_fatal() {
    let dir = tempfile::tempdir().unwrap();
    let home = home_with_port_zero(dir.path());
    let other = if Channel::current() == Channel::Dev {
        "stable"
    } else {
        "dev"
    };
    let collector = Collector::default();
    let app = start(&home, Some(other), &collector);
    let push = collector.wait_for(|_| true);
    assert_eq!(push["kind"], "fatal", "{push}");
    assert!(push["message"].as_str().unwrap().contains(other));
    stop(app);
}

#[test]
fn missing_callback_is_a_null_handle() {
    // SAFETY: null strings are allowed and there is no callback to call.
    let app = unsafe {
        lestuds_app_start(
            std::ptr::null(),
            std::ptr::null(),
            None,
            std::ptr::null_mut(),
        )
    };
    assert!(app.is_null());
}

#[test]
fn garbage_json_and_null_pointers_do_not_unwind() {
    let dir = tempfile::tempdir().unwrap();
    let home = home_with_port_zero(dir.path());
    let collector = Collector::default();
    let app = start(&home, None, &collector);
    collector.wait_for(|_| true);

    let invalid_utf8 = [0xff_u8, 0xfe, 0x00];
    let object = c(r#"{"type":1}"#);
    let text = c("not json");
    let empty = c("{}");
    // SAFETY (each call below): NUL-terminated strings; null `app`, null JSON,
    // and null frees are allowed by the ABI.
    // SAFETY: see above; invalid UTF-8 must be ignored, not unwind.
    unsafe { lestuds_app_send(app, invalid_utf8.as_ptr().cast()) };
    // SAFETY: see above.
    unsafe { lestuds_app_send(app, object.as_ptr()) };
    // SAFETY: see above.
    unsafe { lestuds_app_send(app, text.as_ptr()) };
    // SAFETY: see above.
    unsafe { lestuds_app_send(app, std::ptr::null()) };
    // SAFETY: see above.
    unsafe { lestuds_app_send(std::ptr::null_mut(), empty.as_ptr()) };
    // SAFETY: see above.
    unsafe { lestuds_app_stop(std::ptr::null_mut()) };
    // SAFETY: see above.
    unsafe { lestuds_string_free(std::ptr::null_mut()) };

    // Still alive after the garbage.
    send(app, &json!({"type": "navigate", "view": "inbox"}));
    collector.wait_for(|push| push["state"]["view"] == "inbox");
    stop(app);
}

#[test]
fn no_push_begins_after_stop_returns() {
    let dir = tempfile::tempdir().unwrap();
    let home = home_with_port_zero(dir.path());
    let collector = Collector::default();
    let app = start(&home, None, &collector);
    collector.wait_for(|_| true);
    stop(app);
    let count = collector.pushes.lock().unwrap().len();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(collector.pushes.lock().unwrap().len(), count);
}

/// The command shapes the flush test sends must parse into the current `Command`.
#[test]
fn reader_command_shapes_deserialize() {
    use lestuds_core::ItemId;
    use lestuds_desktop::app::Command;

    let id = ItemId::new();
    let open: Command =
        serde_json::from_value(json!({"type": "openItem", "id": id.to_string()})).unwrap();
    assert!(matches!(open, Command::OpenItem { id: parsed } if parsed == id));
    let scrolled: Command =
        serde_json::from_value(json!({"type": "readerScrolled", "fraction": 0.5})).unwrap();
    assert!(
        matches!(scrolled, Command::ReaderScrolled { fraction } if (fraction - 0.5).abs() < f64::EPSILON)
    );
}

#[test]
fn stop_without_window_closing_flushes() {
    use lestuds_core::{Item, ItemId, Medium, NewItem, Section, SectionId, SectionKind};
    use lestuds_store::Store;

    let dir = tempfile::tempdir().unwrap();
    let home = home_with_port_zero(dir.path());
    let (url, server, handle) = support::start_article_server();
    let id = ItemId::new();
    {
        let mut store = Store::open(&home.join("lestuds.db")).unwrap();
        store.migrate().unwrap();
        let lane = Section {
            id: SectionId::new(),
            name: "Study".to_owned(),
            kind: SectionKind::Evergreen,
            position: 0,
            is_focus: false,
            colour: None,
        };
        store.insert_section(&lane).unwrap();
        let item = Item::new(
            id,
            NewItem {
                url: Some(url),
                title: "The Bench Ranks".to_owned(),
                medium: Medium::Article,
                section_id: Some(lane.id),
                est_minutes: Some(5),
            },
            support::fixed_now(),
        )
        .unwrap();
        store.insert_item(&item).unwrap();
    }
    let collector = Collector::default();
    let app = start(&home, None, &collector);
    collector.wait_for(|_| true);
    send(app, &json!({"type": "openItem", "id": id.to_string()}));
    collector.wait_for(|push| push["state"]["view"] == "reader");
    send(app, &json!({"type": "readerScrolled", "fraction": 0.5}));
    stop(app);

    let store = Store::open(&home.join("lestuds.db")).unwrap();
    let progress = store.get_item(id).unwrap().unwrap().progress;
    assert!((progress - 0.5).abs() < 0.05, "{progress}");
    support::stop_server(&server, handle);
}

#[test]
fn header_declares_exactly_the_exported_symbols() {
    let header = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../apps/macos/Sources/CLestuds/include/lestuds.h"),
    )
    .expect("header");
    let declared: BTreeSet<&str> = header
        .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
        .filter(|word| word.starts_with("lestuds_"))
        .collect();
    let expected: BTreeSet<&str> = [
        "lestuds_app_start",
        "lestuds_app_send",
        "lestuds_app_stop",
        "lestuds_string_free",
        "lestuds_push_fn",
        "lestuds_sync_open",
        "lestuds_sync_call",
        "lestuds_sync_close",
    ]
    .into_iter()
    .collect();
    assert_eq!(declared, expected);
    assert!(header.contains("typedef struct LestudsApp LestudsApp;"));
    assert!(header.contains("typedef struct LestudsSync LestudsSync;"));
}

/// The sync handle's answer to one request, parsed.
fn sync_call(handle: *mut super::LestudsSync, request: &str) -> Value {
    let request = c(request);
    // SAFETY: `handle` is live (or NULL, which the contract allows) and `request` is valid.
    let raw = unsafe { lestuds_sync_call(handle, request.as_ptr()) };
    assert!(!raw.is_null());
    // SAFETY: `raw` is a NUL-terminated string this crate produced with `into_raw`.
    let text = unsafe { CStr::from_ptr(raw) }
        .to_string_lossy()
        .into_owned();
    // SAFETY: freed exactly once.
    unsafe { lestuds_string_free(raw) };
    serde_json::from_str(&text).unwrap()
}

#[test]
fn sync_handle_opens_its_own_store_and_answers_sync_calls() {
    let dir = tempfile::tempdir().unwrap();
    let home = home_with_port_zero(dir.path());
    let path = c(home.to_str().unwrap());
    // SAFETY: `path` outlives the call.
    let handle = unsafe { lestuds_sync_open(path.as_ptr()) };
    assert!(!handle.is_null());

    let answer = sync_call(handle, r#"{"call":"enable"}"#);
    assert_eq!(
        answer,
        json!({"type": "sync", "response": {"result": "ok"}})
    );
    let status = sync_call(handle, r#"{"call":"status"}"#);
    assert_eq!(status["response"]["enabled"], true);
    // Unparsable input and NULL arguments are error envelopes, never NULL.
    assert_eq!(sync_call(handle, "{")["type"], "error");
    // SAFETY: a NULL request on a live handle is allowed by the contract.
    let raw = unsafe { lestuds_sync_call(handle, std::ptr::null()) };
    assert!(!raw.is_null());
    // SAFETY: freed once.
    unsafe { lestuds_string_free(raw) };
    assert_eq!(sync_call(std::ptr::null_mut(), "{}")["type"], "error");

    // SAFETY: closed once, then NULL is a no-op.
    unsafe { lestuds_sync_close(handle) };
    // SAFETY: NULL is a no-op.
    unsafe { lestuds_sync_close(std::ptr::null_mut()) };
}

#[test]
fn sync_handle_works_beside_the_app_core() {
    let dir = tempfile::tempdir().unwrap();
    let home = home_with_port_zero(dir.path());
    let collector = Collector::default();
    let app = start(&home, None, &collector);
    assert!(!app.is_null());
    // The core's first push says its database is open and migrated; sync opens after that.
    collector.wait_for(|_| true);
    let path = c(home.to_str().unwrap());
    // SAFETY: `path` outlives the call.
    let handle = unsafe { lestuds_sync_open(path.as_ptr()) };
    assert!(!handle.is_null());
    assert_eq!(
        sync_call(handle, r#"{"call":"status"}"#)["response"]["result"],
        "status"
    );
    // SAFETY: closed once.
    unsafe { lestuds_sync_close(handle) };
    stop(app);
}
