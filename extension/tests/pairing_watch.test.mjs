import assert from "node:assert/strict";
import test from "node:test";

import {
  PAIR_REQUEST_KEY,
  PAIR_WINDOW_MS,
  createPairingWatch,
  createTokenStore,
  formatCountdown,
  pairingRemainingMs,
} from "../pairing_watch.js";

const ORIGIN = "chrome-extension://abcdefghijklmnopabcdefghijklmnop";
const API = "http://127.0.0.1:8765";

function jsonResponse(status, body) {
  return {
    ok: status >= 200 && status < 300,
    status,
    async json() {
      return body;
    },
  };
}

function fakeTimers() {
  let next = 0;
  const timers = new Map();
  return {
    setTimeout(callback, milliseconds) {
      const id = ++next;
      timers.set(id, { callback, milliseconds, cleared: false });
      return id;
    },
    clearTimeout(id) {
      const timer = timers.get(id);
      if (timer) timer.cleared = true;
    },
    /** Run every live timer with this delay once, in creation order. */
    async fire(milliseconds) {
      const due = [...timers.entries()].filter(
        ([, timer]) => !timer.cleared && timer.milliseconds === milliseconds,
      );
      for (const [id, timer] of due) {
        timers.delete(id);
        await timer.callback();
      }
      await flush();
    },
    live() {
      return [...timers.values()].filter((timer) => !timer.cleared).length;
    },
    /** Live poll (1.5 s) and countdown (1 s) timers. */
    ticking() {
      return [...timers.values()].filter(
        (timer) => !timer.cleared && (timer.milliseconds === 1_000 || timer.milliseconds === 1_500),
      ).length;
    },
  };
}

async function flush() {
  for (let i = 0; i < 10; i += 1) await new Promise((resolve) => setImmediate(resolve));
}

function fakeChrome(storage = {}) {
  const data = { ...storage };
  const badges = [];
  const local = {
    async get(keys) {
      const list = Array.isArray(keys) ? keys : [keys];
      return Object.fromEntries(list.filter((key) => key in data).map((key) => [key, data[key]]));
    },
    async set(values) {
      Object.assign(data, values);
    },
    async remove(keys) {
      for (const key of Array.isArray(keys) ? keys : [keys]) delete data[key];
    },
  };
  return {
    data,
    badges,
    chromeApi: {
      storage: { local },
      action: {
        async setBadgeText({ text }) {
          badges.push(text);
        },
        async setBadgeBackgroundColor() {},
      },
    },
  };
}

function pollFetch(responses) {
  const calls = [];
  const fetchImpl = async (url, init) => {
    calls.push({ url, init });
    const next = responses.length > 1 ? responses.shift() : responses[0];
    return jsonResponse(next.status, next.body);
  };
  return { calls, fetchImpl };
}

test("the countdown formats remaining time as m:ss, rounding up", () => {
  assert.equal(formatCountdown(120_000), "2:00");
  assert.equal(formatCountdown(119_001), "2:00");
  assert.equal(formatCountdown(61_000), "1:01");
  assert.equal(formatCountdown(9_500), "0:10");
  assert.equal(formatCountdown(0), "0:00");
  assert.equal(formatCountdown(-5), "0:00");
});

test("remaining time counts down from the request's creation", () => {
  const request = { id: "r1", apiUrl: API, createdAt: 1_000 };
  assert.equal(PAIR_WINDOW_MS, 120_000);
  assert.equal(pairingRemainingMs(request, 1_000), 120_000);
  assert.equal(pairingRemainingMs(request, 31_000), 90_000);
  assert.equal(pairingRemainingMs(request, 500_000), 0);
  assert.equal(pairingRemainingMs(null, 1_000), 0);
  assert.equal(pairingRemainingMs({ id: "r1", apiUrl: API }, 1_000), 0);
});

test("the token store writes the token and clears the repair flag", async () => {
  const { chromeApi, data } = fakeChrome({ needs_repair: true });
  const store = createTokenStore(chromeApi.storage.local);
  assert.equal(await store.get(), null);
  await store.setApproved({ token: "t", apiUrl: API });
  assert.deepEqual(await store.get(), { token: "t", apiUrl: API });
  assert.equal(data.needs_repair, undefined);
});

test("the watcher keeps polling with the popup closed and stores the approval", async () => {
  let now = 10_000;
  const { chromeApi, data, badges } = fakeChrome({
    [PAIR_REQUEST_KEY]: { id: "r1", apiUrl: API, createdAt: now },
  });
  const timers = fakeTimers();
  const { calls, fetchImpl } = pollFetch([
    { status: 200, body: { status: "pending" } },
    { status: 200, body: { status: "approved", token: "secret", api_url: API } },
  ]);
  const watch = createPairingWatch({ chromeApi, fetchImpl, timers, now: () => now });

  await watch.check();
  assert.equal(badges.at(-1), "2:00");

  now += 1_500;
  await timers.fire(1_000);
  assert.equal(badges.at(-1), "1:59");
  await timers.fire(1_500);
  assert.equal(calls.length, 1);
  assert.match(calls[0].url, /\/api\/v1\/pair\/requests\/r1$/);
  assert.equal(data.token, undefined);

  await timers.fire(1_500);
  assert.equal(data.token, "secret");
  assert.equal(data.api_url, API);
  assert.equal(data[PAIR_REQUEST_KEY], undefined);
  assert.equal(badges.at(-1), "✓");
  assert.equal(watch.isWatching(), false);
});

test("a second check for the same request does not start a second poller", async () => {
  const now = 10_000;
  const { chromeApi } = fakeChrome({
    [PAIR_REQUEST_KEY]: { id: "r1", apiUrl: API, createdAt: now },
  });
  const timers = fakeTimers();
  const { fetchImpl } = pollFetch([{ status: 200, body: { status: "pending" } }]);
  const watch = createPairingWatch({ chromeApi, fetchImpl, timers, now: () => now });
  await watch.check();
  const live = timers.live();
  await watch.check();
  assert.equal(timers.live(), live);
});

test("a stale request is dropped without polling", async () => {
  const { chromeApi, data, badges } = fakeChrome({
    [PAIR_REQUEST_KEY]: { id: "r1", apiUrl: API, createdAt: 0 },
  });
  const timers = fakeTimers();
  const { calls, fetchImpl } = pollFetch([{ status: 200, body: { status: "pending" } }]);
  const watch = createPairingWatch({ chromeApi, fetchImpl, timers, now: () => 500_000 });
  await watch.check();
  assert.equal(calls.length, 0);
  assert.equal(data[PAIR_REQUEST_KEY], undefined);
  assert.deepEqual(badges, []);
});

test("expiry clears the request and flags the badge", async () => {
  const now = 10_000;
  const { chromeApi, data, badges } = fakeChrome({
    [PAIR_REQUEST_KEY]: { id: "r1", apiUrl: API, createdAt: now },
  });
  const timers = fakeTimers();
  const { fetchImpl } = pollFetch([
    { status: 410, body: { error: { code: "pair_expired", message: "expired" } } },
  ]);
  const watch = createPairingWatch({ chromeApi, fetchImpl, timers, now: () => now });
  await watch.check();
  await timers.fire(1_500);
  assert.equal(data[PAIR_REQUEST_KEY], undefined);
  assert.equal(data.token, undefined);
  assert.equal(badges.at(-1), "!");
  assert.equal(watch.isWatching(), false);
  assert.equal(timers.ticking(), 0);
});

test("a request removed elsewhere stops the watcher and clears the countdown", async () => {
  const now = 10_000;
  const { chromeApi, data, badges } = fakeChrome({
    [PAIR_REQUEST_KEY]: { id: "r1", apiUrl: API, createdAt: now },
  });
  const timers = fakeTimers();
  const { fetchImpl } = pollFetch([{ status: 200, body: { status: "pending" } }]);
  const watch = createPairingWatch({ chromeApi, fetchImpl, timers, now: () => now });
  await watch.check();
  delete data[PAIR_REQUEST_KEY];
  await watch.check();
  assert.equal(watch.isWatching(), false);
  assert.equal(badges.at(-1), "");
  assert.equal(timers.ticking(), 0);
});

test("a stored token from the popup is kept when the watcher sees expiry", async () => {
  const now = 10_000;
  const { chromeApi, data, badges } = fakeChrome({
    [PAIR_REQUEST_KEY]: { id: "r1", apiUrl: API, createdAt: now },
    token: "kept",
    api_url: API,
  });
  const timers = fakeTimers();
  const { fetchImpl } = pollFetch([
    { status: 410, body: { error: { code: "pair_expired", message: "expired" } } },
  ]);
  const watch = createPairingWatch({ chromeApi, fetchImpl, timers, now: () => now });
  await watch.check();
  assert.equal(data.token, "kept");
  assert.equal(data[PAIR_REQUEST_KEY], undefined);
  assert.notEqual(badges.at(-1), "!");
});
