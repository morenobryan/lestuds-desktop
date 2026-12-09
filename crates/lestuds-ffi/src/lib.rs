//! The C ABI over the app core: four functions, JSON in and out.
//!
//! This is, with `lestuds-mobile-ffi`, one of two crates in the workspace that contain
//! `unsafe` (R1). It does
//! no logic beyond (de)serialising strings and managing the app handle's
//! lifetime; every behaviour lives in `lestuds_desktop::app`.

use std::ffi::{c_char, c_void, CStr, CString, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use lestuds_desktop::app::AppCore;
use lestuds_desktop::{sync, DesktopService};
use lestuds_store::paths;

/// Receives each pushed document; the string is owned by the callee.
pub type PushFn = extern "C" fn(context: *mut c_void, json: *mut c_char);

/// The opaque handle behind `LestudsApp *`.
pub struct LestudsApp {
    core: AppCore,
    target: Arc<Mutex<Option<PushTarget>>>,
}

struct PushTarget {
    callback: PushFn,
    context: *mut c_void,
}

// SAFETY: the Swift side guarantees `context` outlives the app and that the
// callback is thread-safe (R2); this crate only passes the pointer back to it.
unsafe impl Send for PushTarget {}

impl PushTarget {
    fn call(&self, json: String) {
        // Interior NULs cannot occur in serde_json output; if one did, drop the push.
        if let Ok(json) = CString::new(json) {
            (self.callback)(self.context, json.into_raw());
        }
    }
}

/// The bytes behind a nullable C string.
///
/// # Safety
///
/// `ptr` must be null or point to a NUL-terminated string that stays valid and
/// unmodified for `'a`.
const unsafe fn c_bytes<'a>(ptr: *const c_char) -> Option<&'a [u8]> {
    if ptr.is_null() {
        return None;
    }
    // SAFETY: non-null, and the caller guarantees a valid NUL-terminated string.
    Some(unsafe { CStr::from_ptr(ptr) }.to_bytes())
}

/// Start the app core.
///
/// A `fatal` push may arrive synchronously from inside this call, before the
/// handle is returned.
///
/// # Safety
///
/// `home` and `channel` must each be null or a valid NUL-terminated string.
/// `context` must stay valid, and `callback` callable from any thread, until
/// [`lestuds_app_stop`] returns for the returned handle.
#[no_mangle]
pub unsafe extern "C" fn lestuds_app_start(
    home: *const c_char,
    channel: *const c_char,
    callback: Option<PushFn>,
    context: *mut c_void,
) -> *mut LestudsApp {
    catch_unwind(AssertUnwindSafe(|| {
        let callback = callback?;
        // SAFETY: the caller guarantees `home` is null or a valid C string.
        let home = unsafe { c_bytes(home) }.map(|bytes| PathBuf::from(OsStr::from_bytes(bytes)));
        // SAFETY: the caller guarantees `channel` is null or a valid C string.
        let channel =
            unsafe { c_bytes(channel) }.map(|bytes| String::from_utf8_lossy(bytes).into_owned());
        let target = Arc::new(Mutex::new(Some(PushTarget { callback, context })));
        let sink_target = Arc::clone(&target);
        let core = AppCore::start(
            home,
            channel,
            Box::new(move |json| {
                // Held across the call so `stop` can wait out a push in flight.
                let guard = sink_target.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(target) = guard.as_ref() {
                    target.call(json);
                }
            }),
        );
        Some(Box::into_raw(Box::new(LestudsApp { core, target })))
    }))
    .ok()
    .flatten()
    .unwrap_or(std::ptr::null_mut())
}

/// Queue one command. Never blocks; unparseable input is ignored.
///
/// # Safety
///
/// `app` must be null or a handle from [`lestuds_app_start`] not yet stopped;
/// `command_json` must be null or a valid NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn lestuds_app_send(app: *mut LestudsApp, command_json: *const c_char) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the caller guarantees `app` is null or a live handle.
        let Some(app) = (unsafe { app.as_ref() }) else {
            return;
        };
        // SAFETY: the caller guarantees `command_json` is null or a valid C string.
        let Some(bytes) = (unsafe { c_bytes(command_json) }) else {
            return;
        };
        if let Ok(json) = String::from_utf8(bytes.to_vec()) {
            app.core.send_json(json);
        }
    }));
}

/// Flush and stop, consuming the handle. No callback begins after this returns.
///
/// Waits at most three seconds for the core's final flush (reader progress, API
/// shutdown). If that grace runs out, `stop` returns anyway and the core keeps
/// flushing on a detached thread; if the process exits first, the flush is
/// abandoned without any report. Running jobs are never waited for.
///
/// Calling contract: `send` and `stop` must be serialised by the caller (a
/// concurrent `send` and `stop`, or a second `stop`, is undefined). `stop` must
/// never be called from inside the push callback: it would deadlock on the
/// callback-target mutex.
///
/// # Safety
///
/// `app` must be null or a handle from [`lestuds_app_start`] that has not been
/// stopped; it must not be used again.
#[no_mangle]
pub unsafe extern "C" fn lestuds_app_stop(app: *mut LestudsApp) {
    if app.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: non-null, and the caller guarantees it came from `start` and
        // is consumed exactly once.
        let app = unsafe { Box::from_raw(app) };
        let LestudsApp { core, target } = *app;
        core.stop();
        // Whether the flush finished or the grace ran out, nothing is pushed
        // after this: the caller may now free the context.
        *target.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }));
}

/// Free a string received through the callback.
///
/// # Safety
///
/// `s` must be null or a string this crate handed out, not yet freed.
#[no_mangle]
pub unsafe extern "C" fn lestuds_string_free(s: *mut c_char) {
    if s.is_null() {
        return;
    }
    // SAFETY: non-null, and the caller guarantees it came from `CString::into_raw`
    // here and is freed once.
    drop(unsafe { CString::from_raw(s) });
}

/// The opaque handle behind `LestudsSync *`: its own store connection on the home, used by
/// the Mac's sync coordinator so the app core thread is never involved.
pub struct LestudsSync {
    service: DesktopService,
}

/// A JSON error envelope, for failures that have no store to answer.
fn sync_error(message: &str) -> *mut c_char {
    let body = serde_json::json!({"type": "error", "message": message}).to_string();
    CString::new(body).map_or(std::ptr::null_mut(), CString::into_raw)
}

/// Open a second store handle for sync on `home` (NULL means the default home).
///
/// Returns NULL when the database cannot be opened. The handle is independent of
/// [`lestuds_app_start`]'s core; both may be open on the same home.
///
/// # Safety
///
/// `home` must be null or a valid NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn lestuds_sync_open(home: *const c_char) -> *mut LestudsSync {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the caller guarantees `home` is null or a valid C string.
        let home = match unsafe { c_bytes(home) } {
            Some(bytes) => PathBuf::from(OsStr::from_bytes(bytes)),
            None => paths::resolve_home().ok()?,
        };
        let service = DesktopService::open(&home).ok()?;
        Some(Box::into_raw(Box::new(LestudsSync { service })))
    }))
    .ok()
    .flatten()
    .unwrap_or(std::ptr::null_mut())
}

/// Run one sync request (UTF-8 JSON) and return the answer (UTF-8 JSON), blocking until done.
///
/// Success is `{"type":"sync","response":<the sync API's response>}`; failure, including a
/// NULL handle or request, is `{"type":"error","message":"…"}`. Until the store's sync API
/// is wired the answer is always the error `sync unavailable`. Free the result with
/// [`lestuds_string_free`]. Never call it on the main thread.
///
/// # Safety
///
/// `handle` must be null or a handle from [`lestuds_sync_open`] not yet closed, and not be
/// closed while this call runs. `request_json` must be null or a valid NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn lestuds_sync_call(
    handle: *mut LestudsSync,
    request_json: *const c_char,
) -> *mut c_char {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the caller guarantees `handle` is null or a live handle.
        let Some(handle) = (unsafe { handle.as_ref() }) else {
            return sync_error("sync is not open");
        };
        // SAFETY: the caller guarantees `request_json` is null or a valid C string.
        let Some(bytes) = (unsafe { c_bytes(request_json) }) else {
            return sync_error("no request was given");
        };
        let Ok(request) = std::str::from_utf8(bytes) else {
            return sync_error("the request is not UTF-8");
        };
        CString::new(sync::call_json(handle.service.store(), request))
            .map_or_else(|_| sync_error("the answer held a NUL"), CString::into_raw)
    }))
    .unwrap_or_else(|_| sync_error("internal error"))
}

/// Release a sync handle, consuming it. NULL is a no-op.
///
/// # Safety
///
/// `handle` must be null or a handle from [`lestuds_sync_open`] that has not been closed; it
/// must not be used again, and no call may be running on it.
#[no_mangle]
pub unsafe extern "C" fn lestuds_sync_close(handle: *mut LestudsSync) {
    if handle.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: non-null, and the caller guarantees it came from `open` and is consumed once.
        drop(unsafe { Box::from_raw(handle) });
    }));
}

#[cfg(test)]
mod tests;
