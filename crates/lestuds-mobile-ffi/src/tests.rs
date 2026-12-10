//! The ABI exercised the way Swift calls it: C strings in, C strings out, a callback.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::ffi::{c_char, c_void, CStr, CString};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::{
    lestuds_mobile_call, lestuds_mobile_close, lestuds_mobile_last_error, lestuds_mobile_open,
    lestuds_mobile_string_free, LestudsMobile,
};

extern "C" fn count(context: *mut c_void) {
    // SAFETY: `context` is the `AtomicUsize` the test keeps alive until close returns.
    let counter = unsafe { &*context.cast::<AtomicUsize>() };
    counter.fetch_add(1, Ordering::SeqCst);
}

fn c(text: &str) -> CString {
    CString::new(text).unwrap()
}

fn open(home: &Path, counter: &AtomicUsize) -> *mut LestudsMobile {
    let shared = c(home.with_file_name("shared").to_str().unwrap());
    let home = c(home.to_str().unwrap());
    // SAFETY: both paths outlive the call; the counter outlives the handle.
    unsafe {
        lestuds_mobile_open(
            home.as_ptr(),
            shared.as_ptr(),
            Some(count),
            std::ptr::from_ref(counter).cast_mut().cast(),
        )
    }
}

fn take(raw: *mut c_char) -> String {
    assert!(!raw.is_null());
    // SAFETY: `raw` is a NUL-terminated string this crate produced with `into_raw`.
    let text = unsafe { CStr::from_ptr(raw) }
        .to_string_lossy()
        .into_owned();
    // SAFETY: freed exactly once.
    unsafe { lestuds_mobile_string_free(raw) };
    text
}

fn call(handle: *mut LestudsMobile, request: &Value) -> Value {
    let request = c(&request.to_string());
    // SAFETY: `handle` is live and `request` is a valid C string.
    let raw = unsafe { lestuds_mobile_call(handle, request.as_ptr()) };
    serde_json::from_str(&take(raw)).unwrap()
}

fn close(handle: *mut LestudsMobile) {
    // SAFETY: `handle` came from open and is closed once.
    unsafe { lestuds_mobile_close(handle) };
}

#[test]
fn open_call_callback_close_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let counter = AtomicUsize::new(0);
    let handle = open(&dir.path().join("home"), &counter);
    assert!(!handle.is_null());

    let settings = call(handle, &json!({"type": "settings"}));
    assert_eq!(settings["type"], "settings");
    assert_eq!(settings["reader"]["fontSize"], "m");

    let lane = call(handle, &json!({"type": "createLane", "name": "Rust"}));
    assert_eq!(lane["type"], "ok");
    // A project has nothing to fetch, so the worker settles it and calls back.
    let added = call(
        handle,
        &json!({"type": "addEntry", "title": "Side", "medium": "project", "lane": lane["id"]}),
    );
    let deadline = Instant::now() + Duration::from_secs(15);
    while counter.load(Ordering::SeqCst) == 0 {
        assert!(Instant::now() < deadline, "no change callback");
        std::thread::sleep(Duration::from_millis(20));
    }
    let item = call(handle, &json!({"type": "item", "id": added["id"]}));
    assert_eq!(item["extraction"]["status"], "manual");

    let bench = call(
        handle,
        &json!({"type": "bench", "minutes": null, "place": "desk"}),
    );
    assert_eq!(bench["rows"][0]["title"], "Side");

    close(handle);
    let after = counter.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        counter.load(Ordering::SeqCst),
        after,
        "no callback after close"
    );
}

#[test]
fn failures_are_json_errors_never_null() {
    let dir = tempfile::tempdir().unwrap();
    let counter = AtomicUsize::new(0);
    let handle = open(&dir.path().join("home"), &counter);

    // A NULL request, a NULL handle and unparsable input all answer with an error.
    // SAFETY: NULL request on a live handle is allowed by the contract.
    let raw = unsafe { lestuds_mobile_call(handle, std::ptr::null()) };
    assert_eq!(
        serde_json::from_str::<Value>(&take(raw)).unwrap()["type"],
        "error"
    );
    let request = c(r#"{"type":"settings"}"#);
    // SAFETY: NULL handle is allowed by the contract.
    let raw = unsafe { lestuds_mobile_call(std::ptr::null_mut(), request.as_ptr()) };
    assert_eq!(
        serde_json::from_str::<Value>(&take(raw)).unwrap()["type"],
        "error"
    );
    let broken = call(handle, &json!({"type": "not a request"}));
    assert_eq!(broken["type"], "error");
    assert!(broken["message"]
        .as_str()
        .unwrap()
        .starts_with("invalid request"));

    close(handle);
    // SAFETY: NULL is a no-op for close.
    unsafe { lestuds_mobile_close(std::ptr::null_mut()) };
    // SAFETY: NULL is a no-op for free.
    unsafe { lestuds_mobile_string_free(std::ptr::null_mut()) };
}

#[test]
fn open_failures_return_null_with_a_reason() {
    let counter = AtomicUsize::new(0);
    // SAFETY: NULL home and NULL shared are allowed by the contract.
    let handle = unsafe {
        lestuds_mobile_open(
            std::ptr::null(),
            std::ptr::null(),
            Some(count),
            std::ptr::null_mut(),
        )
    };
    assert!(handle.is_null());
    assert!(take(lestuds_mobile_last_error()).contains("data directory"));
    let some = c("/tmp");
    // SAFETY: a NULL shared directory alone is refused too.
    let handle = unsafe {
        lestuds_mobile_open(
            some.as_ptr(),
            std::ptr::null(),
            Some(count),
            std::ptr::null_mut(),
        )
    };
    assert!(handle.is_null());

    // A file where the directory should be cannot be opened.
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("not-a-dir");
    std::fs::write(&file, b"x").unwrap();
    let handle = open(&file, &counter);
    assert!(handle.is_null());
    assert_ne!(take(lestuds_mobile_last_error()), "");

    // A good open clears the reason.
    let handle = open(&dir.path().join("home"), &counter);
    assert!(!handle.is_null());
    assert!(lestuds_mobile_last_error().is_null());
    close(handle);
}

#[test]
fn a_null_callback_is_allowed() {
    let dir = tempfile::tempdir().unwrap();
    let home = c(dir.path().join("home").to_str().unwrap());
    let shared = c(dir.path().join("shared").to_str().unwrap());
    // SAFETY: both paths outlive the call; no callback or context.
    let handle =
        unsafe { lestuds_mobile_open(home.as_ptr(), shared.as_ptr(), None, std::ptr::null_mut()) };
    assert!(!handle.is_null());
    assert_eq!(call(handle, &json!({"type": "lanes"}))["type"], "lanes");
    close(handle);
}
