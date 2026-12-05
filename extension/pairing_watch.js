//! Background pairing watcher and the shared pairing countdown.
//!
//! Chrome closes the action popup as soon as focus leaves the browser, which is
//! exactly when the user switches to lestuds to click Allow. The popup's poller
//! dies with it, so the service worker keeps polling the stored request here,
//! stores the approved token itself, and counts down on the toolbar badge so the
//! remaining time stays visible while the popup is closed.

import { createClientResult } from "./api.js";
import { createPairing } from "./pairing.js";

/** `chrome.storage.local` key for the request the popup started. */
export const PAIR_REQUEST_KEY = "pair_request";
/** Mirrors the app's `PAIRING_WINDOW` (120 s); the server stays the authority. */
export const PAIR_WINDOW_MS = 120_000;

const TICK_MS = 1_000;
const RESULT_BADGE_MS = 4_000;
const COUNTDOWN_COLOR = "#5d8df5";
const SUCCESS_COLOR = "#2e7d32";
const FAILURE_COLOR = "#b3261e";

const DEFAULT_TIMERS = {
  setTimeout: (callback, milliseconds) => globalThis.setTimeout(callback, milliseconds),
  clearTimeout: (handle) => globalThis.clearTimeout(handle),
};

/** Milliseconds left in a stored request's window; 0 when stale or malformed. */
export function pairingRemainingMs(request, now) {
  if (
    !request ||
    typeof request.id !== "string" ||
    typeof request.apiUrl !== "string" ||
    !Number.isFinite(request.createdAt)
  ) {
    return 0;
  }
  return Math.max(0, request.createdAt + PAIR_WINDOW_MS - now);
}

/** `m:ss`, rounding up so the display reaches 0:00 only when time is up. */
export function formatCountdown(milliseconds) {
  const seconds = Math.max(0, Math.ceil(milliseconds / 1000));
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
}

/** Token persistence shared by the popup and the background watcher. */
export function createTokenStore(local) {
  return {
    async get() {
      const { token, api_url } = await local.get(["token", "api_url"]);
      return token && api_url ? { token, apiUrl: api_url } : null;
    },
    async setApproved({ token, apiUrl }) {
      await local.set({ token, api_url: apiUrl });
      await local.remove("needs_repair");
    },
    async clear() {
      await local.remove(["token", "api_url"]);
      await local.set({ needs_repair: true });
    },
  };
}

/**
 * Watch the stored pairing request from the service worker.
 *
 * `check()` is idempotent: call it at startup and whenever the stored request
 * changes. It starts one poller per request id and stops when the request is gone.
 *
 * @param {object} options
 * @param {object} options.chromeApi `chrome` or a test double (storage.local, action)
 * @param {typeof fetch} [options.fetchImpl]
 * @param {{setTimeout: Function, clearTimeout: Function}} [options.timers]
 * @param {() => number} [options.now]
 */
export function createPairingWatch({
  chromeApi,
  fetchImpl = globalThis.fetch,
  timers = DEFAULT_TIMERS,
  now = () => Date.now(),
} = {}) {
  const local = chromeApi.storage.local;
  const store = createTokenStore(local);
  let active = null;
  let tick = null;
  let badgeClear = null;

  async function badge(text, color) {
    try {
      if (color) await chromeApi.action.setBadgeBackgroundColor({ color });
      await chromeApi.action.setBadgeText({ text });
    } catch {
      // The badge is feedback only.
    }
  }

  function stopTick() {
    if (tick !== null) {
      timers.clearTimeout(tick);
      tick = null;
    }
  }

  function cancelBadgeClear() {
    if (badgeClear !== null) {
      timers.clearTimeout(badgeClear);
      badgeClear = null;
    }
  }

  function scheduleTick(request) {
    stopTick();
    tick = timers.setTimeout(() => {
      tick = null;
      if (active?.request.id !== request.id) return undefined;
      return showCountdown(request);
    }, TICK_MS);
  }

  async function showCountdown(request) {
    await badge(formatCountdown(pairingRemainingMs(request, now())), COUNTDOWN_COLOR);
    if (active?.request.id === request.id) scheduleTick(request);
  }

  async function finish(text, color) {
    const finished = active;
    active = null;
    stopTick();
    finished?.pairing.stop();
    await local.remove(PAIR_REQUEST_KEY);
    await badge(text, color);
    cancelBadgeClear();
    badgeClear = timers.setTimeout(() => {
      badgeClear = null;
      if (active === null) void badge("");
    }, RESULT_BADGE_MS);
  }

  function onChange(state) {
    switch (state.status) {
      case "approved":
        return finish("✓", SUCCESS_COLOR);
      case "denied":
      case "expired":
      case "error":
      case "unavailable":
      case "rate_limited":
      case "idle":
        return finish("!", FAILURE_COLOR);
      default:
        return undefined;
    }
  }

  async function stopActive() {
    if (!active) return;
    active.pairing.stop();
    active = null;
    stopTick();
    await badge("");
  }

  async function check() {
    const { [PAIR_REQUEST_KEY]: request } = await local.get([PAIR_REQUEST_KEY]);

    if (!request) {
      await stopActive();
      return;
    }
    if (active?.request.id === request.id) return;
    await stopActive();

    if (pairingRemainingMs(request, now()) === 0 || (await store.get())?.token) {
      await local.remove(PAIR_REQUEST_KEY);
      return;
    }

    const connection = createClientResult({ baseUrl: request.apiUrl, fetchImpl });
    if (!connection.client) {
      await local.remove(PAIR_REQUEST_KEY);
      return;
    }

    const pairing = createPairing({
      client: connection.client,
      store,
      timers,
      onChange: (state) => {
        if (active?.pairing === pairing) void onChange(state);
      },
    });
    active = { request, pairing };
    cancelBadgeClear();
    await showCountdown(request);
    await pairing.resume(request.id);
  }

  return {
    check,
    isWatching: () => active !== null,
  };
}
