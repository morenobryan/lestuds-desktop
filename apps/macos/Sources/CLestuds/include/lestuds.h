#ifndef LESTUDS_H
#define LESTUDS_H

/* The C ABI of the Lestuds app core (crate lestuds-ffi).
 *
 * Everything crossing it is UTF-8 JSON. Rust never blocks the caller on SQLite
 * or on a running job; the callback may run on any thread and must not block. */

#ifdef __cplusplus
extern "C" {
#endif

typedef struct LestudsApp LestudsApp;

/* Receives each pushed JSON document. `json` is owned by the callee: free it
 * with lestuds_string_free. */
typedef void (*lestuds_push_fn)(void *context, char *json);

/* Start the app core. `home` and `channel` may be NULL. The callback must stay
 * valid, and `context` must outlive the app, until lestuds_app_stop returns.
 * Failures to start arrive as a `fatal` push, or as a NULL return when the
 * callback is missing or the core panicked. A `fatal` push may arrive
 * synchronously from inside this call, before the handle is returned. */
LestudsApp *lestuds_app_start(const char *home, const char *channel,
                              lestuds_push_fn callback, void *context);

/* Queue one command (UTF-8 JSON). Never blocks. NULL arguments and payloads
 * that do not parse are ignored. */
void lestuds_app_send(LestudsApp *app, const char *command_json);

/* Flush and stop, consuming `app`. Waits at most three seconds for the final
 * flush (reader progress, API shutdown), never for running jobs. If the grace
 * runs out, this returns anyway and the flush continues on a detached thread;
 * if the process exits first, the flush is abandoned silently. No callback
 * begins after this returns. NULL is a no-op.
 *
 * Calling contract: the caller must serialise lestuds_app_send and this call
 * (concurrent send and stop, or a second stop, is undefined). Never call this
 * from inside the push callback: it deadlocks. */
void lestuds_app_stop(LestudsApp *app);

/* Free a string received through the callback, or returned by lestuds_sync_call.
 * NULL is a no-op. */
void lestuds_string_free(char *s);

/* ---- Sync (the Mac's CloudKit coordinator) ----
 *
 * A second, independent store handle: the app core thread is never involved.
 * Both may be open on the same home. */
typedef struct LestudsSync LestudsSync;

/* Open a sync handle on `home` (NULL means the default home). Open it after the
 * app core's first push: both migrate the database, and a first-run race can make
 * this return NULL (retry). Returns NULL when the database cannot be opened. */
LestudsSync *lestuds_sync_open(const char *home);

/* Run one sync request (UTF-8 JSON) and return the answer (UTF-8 JSON). Blocks
 * until done: never call it on the main thread. Never returns NULL. Success is
 * {"type":"sync","response":{...}}; failure, including a NULL handle or request,
 * is {"type":"error","message":"..."}. Free the result with lestuds_string_free.
 * Never call it while lestuds_sync_close runs on the same handle. */
char *lestuds_sync_call(LestudsSync *handle, const char *request_json);

/* Release a sync handle, consuming it. NULL is a no-op. */
void lestuds_sync_close(LestudsSync *handle);

#ifdef __cplusplus
}
#endif

#endif /* LESTUDS_H */
