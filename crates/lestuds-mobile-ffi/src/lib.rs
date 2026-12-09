//! The C ABI over the iPhone core: four functions, JSON in and out.
//!
//! This is, with `lestuds-ffi`, one of the two crates in the workspace that contain
//! `unsafe` (R1). It does no logic beyond converting strings and managing the handle's
//! lifetime; every behaviour lives in `lestuds_mobile`. The JSON contract is
//! `lestuds_mobile::{Request, Response}`.
//!
//! The functions are blocking. Call them from a background thread, never the main
//! thread. `lestuds_mobile_call` may run on several threads at once; `lestuds_mobile_close`
//! must not overlap any other call on the same handle.

use std::cell::RefCell;
use std::ffi::{c_char, c_void, CStr, CString, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;

use lestuds_mobile::MobileCore;

/// Called when data changed outside the caller's own calls.
///
/// That is an extraction finishing, or a sync call applying records. It runs on a
/// background thread and must return quickly, without calling `lestuds_mobile_close`.
/// Calling `lestuds_mobile_call` from inside it is allowed.
pub type ChangeFn = extern "C" fn(context: *mut c_void);

/// The opaque handle behind `LestudsMobile *`.
pub struct LestudsMobile {
    core: MobileCore,
}

struct ChangeTarget {
    callback: Option<ChangeFn>,
    context: *mut c_void,
}

// SAFETY: the Swift side guarantees `context` outlives the handle and that the callback is
// thread-safe; this crate only passes the pointer back to it.
unsafe impl Send for ChangeTarget {}
// SAFETY: as above, the pointer is never dereferenced here and the callback is thread-safe.
unsafe impl Sync for ChangeTarget {}

impl ChangeTarget {
    fn fire(&self) {
        if let Some(callback) = self.callback {
            callback(self.context);
        }
    }
}

thread_local! {
    static LAST_ERROR: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn set_last_error(message: Option<String>) {
    LAST_ERROR.with(|slot| *slot.borrow_mut() = message);
}

/// A JSON error response, for failures that have no core to answer.
fn error_json(message: &str) -> *mut c_char {
    let body = serde_json::json!({"type": "error", "message": message}).to_string();
    CString::new(body).map_or(std::ptr::null_mut(), CString::into_raw)
}

/// Open the core on `home` and `shared`.
///
/// `home` is the app's private data directory, which holds the database. `shared` is the App
/// Group container's root, which holds only the extensions' captures and the widget snapshot.
/// A library an earlier build left in `shared` moves to `home` once.
///
/// Returns NULL when `home` or `shared` is NULL or not a usable directory, or the database
/// cannot be opened; [`lestuds_mobile_last_error`] then says why. `callback` may be NULL.
///
/// # Safety
///
/// `home` and `shared` must each be null or a valid NUL-terminated string. `context` must stay
/// valid, and `callback` callable from any thread, until [`lestuds_mobile_close`] returns for
/// the returned handle.
#[no_mangle]
pub unsafe extern "C" fn lestuds_mobile_open(
    home: *const c_char,
    shared: *const c_char,
    callback: Option<ChangeFn>,
    context: *mut c_void,
) -> *mut LestudsMobile {
    catch_unwind(AssertUnwindSafe(|| {
        set_last_error(None);
        if home.is_null() || shared.is_null() {
            set_last_error(Some("no data directory was given".to_owned()));
            return None;
        }
        // SAFETY: non-null, and the caller guarantees a valid NUL-terminated string.
        let home = unsafe { CStr::from_ptr(home) }.to_bytes();
        // SAFETY: as above.
        let shared = unsafe { CStr::from_ptr(shared) }.to_bytes();
        let home = PathBuf::from(OsStr::from_bytes(home));
        let shared = PathBuf::from(OsStr::from_bytes(shared));
        let target = ChangeTarget { callback, context };
        match MobileCore::open(home, shared, Box::new(move || target.fire())) {
            Ok(core) => Some(Box::into_raw(Box::new(LestudsMobile { core }))),
            Err(error) => {
                set_last_error(Some(error.to_string()));
                None
            }
        }
    }))
    .ok()
    .flatten()
    .unwrap_or(std::ptr::null_mut())
}

/// The reason the last [`lestuds_mobile_open`] on this thread returned NULL, or NULL when
/// the last open succeeded. Free the string with [`lestuds_mobile_string_free`].
#[no_mangle]
pub extern "C" fn lestuds_mobile_last_error() -> *mut c_char {
    catch_unwind(|| {
        LAST_ERROR
            .with(|slot| slot.borrow().clone())
            .and_then(|message| CString::new(message).ok())
            .map_or(std::ptr::null_mut(), CString::into_raw)
    })
    .unwrap_or(std::ptr::null_mut())
}

/// Run one request and return the response, both UTF-8 JSON. Blocks until done.
///
/// Never returns NULL for a live handle: failures, including a NULL or unreadable
/// request, are `{"type":"error","message":"…"}` responses. The caller frees the string
/// with [`lestuds_mobile_string_free`].
///
/// # Safety
///
/// `handle` must be null or a handle from [`lestuds_mobile_open`] not yet closed, and not
/// be closed while this call runs. `request_json` must be null or a valid NUL-terminated
/// string.
#[no_mangle]
pub unsafe extern "C" fn lestuds_mobile_call(
    handle: *mut LestudsMobile,
    request_json: *const c_char,
) -> *mut c_char {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the caller guarantees `handle` is null or a live handle.
        let Some(handle) = (unsafe { handle.as_ref() }) else {
            return error_json("the core is not open");
        };
        if request_json.is_null() {
            return error_json("no request was given");
        }
        // SAFETY: non-null, and the caller guarantees a valid NUL-terminated string.
        let bytes = unsafe { CStr::from_ptr(request_json) }.to_bytes();
        let Ok(request) = std::str::from_utf8(bytes) else {
            return error_json("the request is not UTF-8");
        };
        CString::new(handle.core.call_json(request))
            .map_or_else(|_| error_json("the response held a NUL"), CString::into_raw)
    }))
    .unwrap_or_else(|_| error_json("internal error"))
}

/// Stop the worker and the callback, then release the database, consuming the handle.
///
/// Waits at most three seconds for an extraction in flight. No callback runs after this
/// returns, so the context may be freed. NULL is a no-op.
///
/// Calling contract: no other call may use `handle` while this runs, and it must never be
/// called from inside the change callback (it would wait for itself).
///
/// # Safety
///
/// `handle` must be null or a handle from [`lestuds_mobile_open`] that has not been
/// closed; it must not be used again.
#[no_mangle]
pub unsafe extern "C" fn lestuds_mobile_close(handle: *mut LestudsMobile) {
    if handle.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: non-null, and the caller guarantees it came from `open` and is consumed
        // exactly once.
        let handle = unsafe { Box::from_raw(handle) };
        handle.core.close();
    }));
}

/// Free a string returned by [`lestuds_mobile_call`] or [`lestuds_mobile_last_error`].
///
/// # Safety
///
/// `s` must be null or a string this crate handed out, not yet freed.
#[no_mangle]
pub unsafe extern "C" fn lestuds_mobile_string_free(s: *mut c_char) {
    if s.is_null() {
        return;
    }
    // SAFETY: non-null, and the caller guarantees it came from `CString::into_raw` here
    // and is freed once.
    drop(unsafe { CString::from_raw(s) });
}

#[cfg(test)]
mod tests;
