//! Pure pairing state machine for the lestuds Chrome extension.
//!
//! The popup owns the UI; this module owns the transitions. It talks to the
//! injected API client and an injected token store, so it has no `chrome.*`
//! dependency and every branch is unit-testable. A token that was stored after a
//! successful approved poll is never discarded by a later `410 pair_expired`.

/** Every status the popup can render. */
export const PAIRING_STATUSES = [
  "idle",
  "requesting",
  "pending",
  "approved",
  "denied",
  "expired",
  "unavailable",
  "rate_limited",
  "error",
];

const DEFAULT_POLL_INTERVAL_MS = 1500;
const DEFAULT_TIMERS = {
  setTimeout: (callback, milliseconds) => globalThis.setTimeout(callback, milliseconds),
  clearTimeout: (handle) => globalThis.clearTimeout(handle),
};

function errorDetails(error) {
  if (!error) return { status: 0, code: "error", message: "pairing failed" };
  return {
    status: Number.isInteger(error.status) ? error.status : 0,
    code: typeof error.code === "string" ? error.code : "error",
    message: typeof error.message === "string" ? error.message : "pairing failed",
  };
}

/**
 * Create the pairing controller.
 *
 * @param {object} options
 * @param {{pair: {request: Function, poll: Function}}} options.client API client
 * @param {{get: Function, setApproved: Function, clear: Function}} options.store token store
 * @param {string} [options.origin] exact `chrome-extension://…` origin
 * @param {string} [options.clientName] name shown in the app prompt
 * @param {number} [options.pollIntervalMs] delay between pending polls
 * @param {{setTimeout: Function, clearTimeout: Function}} [options.timers]
 * @param {(state: object) => void} [options.onChange]
 */
export function createPairing({
  client,
  store,
  origin = "",
  clientName = "lestuds for Chrome",
  pollIntervalMs = DEFAULT_POLL_INTERVAL_MS,
  timers = DEFAULT_TIMERS,
  onChange = null,
} = {}) {
  if (!client?.pair?.request || !client?.pair?.poll) {
    throw new TypeError("createPairing needs an API client with pair.request and pair.poll");
  }
  if (!store || typeof store.get !== "function") {
    throw new TypeError("createPairing needs a token store");
  }

  let state = {
    status: "idle",
    origin,
    requestId: null,
    apiUrl: null,
    error: null,
    needsRepair: false,
  };
  let timer = null;
  let timerGeneration = 0;
  let polling = false;

  function snapshot() {
    return { ...state };
  }

  function emit(patch) {
    state = { ...state, ...patch };
    if (typeof onChange === "function") {
      onChange(snapshot());
    }
    return snapshot();
  }

  function clearTimer() {
    timerGeneration += 1;
    if (timer !== null) {
      timers.clearTimeout(timer);
      timer = null;
    }
  }

  function schedulePoll() {
    clearTimer();
    const generation = timerGeneration;
    timer = timers.setTimeout(() => {
      timer = null;
      if (generation !== timerGeneration) return;
      void pollNow();
    }, pollIntervalMs);
  }

  function startFailure(error) {
    const details = errorDetails(error);
    if (details.code === "rate_limited" || details.status === 429) {
      return emit({ status: "rate_limited", error: details });
    }
    if (
      details.code === "pairing_unavailable" ||
      details.code === "unavailable" ||
      details.status === 503
    ) {
      return emit({ status: "unavailable", error: details });
    }
    return emit({ status: "error", error: details });
  }

  async function start() {
    if (state.status === "requesting" || state.status === "pending") {
      return snapshot();
    }

    clearTimer();
    emit({
      status: "requesting",
      requestId: null,
      apiUrl: null,
      error: null,
      needsRepair: false,
    });

    const stored = await store.get();
    if (stored?.token) {
      return emit({
        status: "approved",
        apiUrl: stored.apiUrl ?? state.apiUrl,
        error: null,
        needsRepair: false,
      });
    }

    try {
      const created = await client.pair.request({ clientName });
      if (!created?.id) {
        return emit({
          status: "error",
          error: { status: 0, code: "invalid_response", message: "the app did not return a request id" },
        });
      }
      emit({ status: "pending", requestId: created.id, error: null });
      schedulePoll();
      return snapshot();
    } catch (error) {
      return startFailure(error);
    }
  }

  async function storeApproved(response, stored) {
    const token = response?.token ?? stored?.token ?? "";
    const apiUrl = response?.api_url ?? stored?.apiUrl ?? state.apiUrl ?? "";
    if (!token) {
      return emit({
        status: "error",
        error: { status: 0, code: "token_missing", message: "the app approved without a token" },
      });
    }
    await store.setApproved({ token, apiUrl });
    return emit({ status: "approved", apiUrl, error: null, needsRepair: false });
  }

  async function resume(requestId) {
    if (typeof requestId !== "string" || requestId === "") return snapshot();
    clearTimer();
    emit({ status: "pending", requestId, error: null, needsRepair: false });
    schedulePoll();
    return snapshot();
  }

  async function pollNow() {
    if (polling || !state.requestId) return snapshot();
    if (state.status !== "pending" && state.status !== "approved") return snapshot();

    polling = true;
    try {
      const response = await client.pair.poll(state.requestId);
      if (response?.status === "pending") {
        emit({ status: "pending", error: null });
        schedulePoll();
        return snapshot();
      }
      if (response?.status === "approved") {
        clearTimer();
        return await storeApproved(response, await store.get());
      }
      if (response?.status === "denied") {
        clearTimer();
        return emit({ status: "denied", error: null });
      }
      if (response?.status === "expired") {
        clearTimer();
        const stored = await store.get();
        return stored?.token
          ? emit({ status: "approved", apiUrl: stored.apiUrl ?? state.apiUrl, error: null })
          : emit({ status: "expired", error: null });
      }
      clearTimer();
      return emit({
        status: "error",
        error: { status: 0, code: "invalid_response", message: "unexpected pairing status" },
      });
    } catch (error) {
      const details = errorDetails(error);
      const stored = await store.get();

      if (details.code === "pair_expired" || details.status === 410) {
        clearTimer();
        return stored?.token
          ? emit({ status: "approved", apiUrl: stored.apiUrl ?? state.apiUrl, error: null })
          : emit({ status: "expired", error: details });
      }
      if (details.code === "not_found" || details.status === 404) {
        clearTimer();
        return stored?.token
          ? emit({ status: "approved", apiUrl: stored.apiUrl ?? state.apiUrl, error: null })
          : emit({ status: "idle", requestId: null, error: null, needsRepair: false });
      }
      if (details.code === "rate_limited" || details.status === 429) {
        clearTimer();
        return emit({ status: "rate_limited", error: details });
      }
      if (
        details.code === "pairing_unavailable" ||
        details.code === "unavailable" ||
        details.status === 503
      ) {
        clearTimer();
        return emit({ status: "unavailable", error: details });
      }
      clearTimer();
      return emit({ status: "error", error: details });
    } finally {
      polling = false;
    }
  }

  async function handleAuthFailure(error) {
    clearTimer();
    await store.clear();
    return emit({
      status: "idle",
      requestId: null,
      apiUrl: null,
      error: errorDetails(error),
      needsRepair: true,
    });
  }

  function stop() {
    clearTimer();
    return snapshot();
  }

  return {
    getState: snapshot,
    start,
    resume,
    pollNow,
    handleAuthFailure,
    stop,
  };
}

/** Plain copy for each pairing state, including the next action. */
export function pairingCopy(state = {}) {
  const origin = state.origin || "this extension";
  switch (state.status) {
    case "requesting":
      return {
        title: "Connecting…",
        detail: "Asking the lestuds app to pair this extension.",
        action: null,
      };
    case "pending":
      return {
        title: "Waiting for approval",
        detail: `Approve ${origin} in lestuds. You can switch to the app; the extension keeps waiting and the toolbar icon counts down.`,
        action: null,
      };
    case "approved":
      return {
        title: "Connected",
        detail: "Pages you save go to your local lestuds library.",
        action: null,
      };
    case "denied":
      return {
        title: "Connection denied",
        detail: "Deny was chosen in lestuds. Re-pair when you are ready.",
        action: "Re-pair",
      };
    case "expired":
      return {
        title: "Pairing expired",
        detail: "The two-minute pairing window closed. Re-pair to start over.",
        action: "Re-pair",
      };
    case "unavailable":
      return {
        title: "lestuds is not running",
        detail: "Pairing needs the lestuds desktop app. Start it, then try again.",
        action: "Try again",
      };
    case "rate_limited":
      return {
        title: "Too many attempts",
        detail: "Wait a few seconds, then try again.",
        action: "Try again",
      };
    case "error":
      return {
        title: "Could not connect",
        detail: "Check the port and that lestuds is running, then try again.",
        action: "Try again",
      };
    case "idle":
    default:
      return state.needsRepair
        ? {
            title: "Re-pair lestuds",
            detail: "The saved connection is no longer valid.",
            action: "Re-pair",
          }
        : {
            title: "Connect to lestuds",
            detail: "Pair this extension with the lestuds app on this Mac.",
            action: "Connect",
          };
  }
}
