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

/* Free a string received through the callback. NULL is a no-op. */
void lestuds_string_free(char *s);

#ifdef __cplusplus
}
#endif

#endif /* LESTUDS_H */
