#ifndef LESTUDS_MOBILE_H
#define LESTUDS_MOBILE_H

/* The C ABI of the Lestuds iPhone core (crate lestuds-mobile-ffi).
 *
 * Everything crossing it is UTF-8 JSON: a request in, a response out, in the
 * shape of the Rust `Request` and `Response` enums of crate lestuds-mobile.
 * Every call blocks until it is done, so call from a background thread, never
 * the main thread. */

#ifdef __cplusplus
extern "C" {
#endif

typedef struct LestudsMobile LestudsMobile;

/* Called when data changed outside the caller's own calls: an extraction
 * finished, or a sync call applied records. It runs on a background thread and
 * must return quickly. It may call lestuds_mobile_call. It must never call
 * lestuds_mobile_close. Several changes can coalesce into one call. */
typedef void (*lestuds_mobile_change_fn)(void *context);

/* Open the core on `home`, the app's private data directory (database and
 * config), and `shared`, the App Group container's root (the share extension's
 * captures and the widget snapshot only). Creates both directories, moves a
 * library an earlier build left in `shared` into `home` once, opens and migrates
 * the database and starts the extraction worker. `callback` may be NULL.
 * Returns NULL when `home` or `shared` is NULL or the database cannot be opened;
 * lestuds_mobile_last_error then says why.
 *
 * `context` must stay valid, and `callback` callable from any thread, until
 * lestuds_mobile_close returns for the returned handle. */
LestudsMobile *lestuds_mobile_open(const char *home,
                                   const char *shared,
                                   lestuds_mobile_change_fn callback,
                                   void *context);

/* The reason the last lestuds_mobile_open on this thread returned NULL, or NULL
 * when it succeeded. Free the string with lestuds_mobile_string_free. */
char *lestuds_mobile_last_error(void);

/* Run one request (UTF-8 JSON) and return the response (UTF-8 JSON). Never
 * returns NULL: every failure, including a NULL handle or request, is
 * {"type":"error","message":"..."}. Free the result with
 * lestuds_mobile_string_free. Safe to call from several threads at once; never
 * while lestuds_mobile_close runs on the same handle. */
char *lestuds_mobile_call(LestudsMobile *handle, const char *request_json);

/* Stop the worker and the callback, release the database and consume `handle`.
 * Waits at most three seconds for an extraction in flight. No callback runs
 * after this returns, so `context` may then be freed. NULL is a no-op. Never
 * call it from inside the change callback, and never concurrently with another
 * call on the same handle. */
void lestuds_mobile_close(LestudsMobile *handle);

/* Free a string returned by lestuds_mobile_call or lestuds_mobile_last_error.
 * NULL is a no-op. */
void lestuds_mobile_string_free(char *s);

#ifdef __cplusplus
}
#endif

#endif /* LESTUDS_MOBILE_H */
