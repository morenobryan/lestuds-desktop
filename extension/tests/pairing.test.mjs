import assert from "node:assert/strict";
import test from "node:test";

import { ApiError } from "../api.js";
import { createPairing, pairingCopy, PAIRING_STATUSES } from "../pairing.js";

const ORIGIN = "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

function memoryStore(initial = null) {
  let value = initial;
  return {
    async get() {
      return value;
    },
    async setApproved({ token, apiUrl }) {
      value = { token, apiUrl };
    },
    async clear() {
      value = null;
    },
    peek() {
      return value;
    },
  };
}

function fakeClient({ request, poll }) {
  return {
    pair: {
      request: request ?? (async () => ({ id: "req-1", status: "pending" })),
      poll: poll ?? (async () => ({ status: "pending" })),
    },
  };
}

const timers = {
  setTimeout: () => 1,
  clearTimeout: () => {},
};

function controllableTimers() {
  let next = 0;
  const entries = new Map();
  return {
    setTimeout(callback, milliseconds) {
      const id = ++next;
      entries.set(id, { callback, milliseconds, cleared: false });
      return id;
    },
    clearTimeout(id) {
      const entry = entries.get(id);
      if (entry) entry.cleared = true;
    },
    run(id) {
      const entry = entries.get(id);
      if (!entry) throw new Error(`unknown timer ${id}`);
      entry.cleared = true;
      return entry.callback();
    },
    lastId() {
      return Math.max(...entries.keys());
    },
    pending() {
      return [...entries.values()].filter((entry) => !entry.cleared);
    },
  };
}

function tick() {
  return new Promise((resolve) => setImmediate(resolve));
}

function machineFor(client, store, overrides = {}) {
  return createPairing({
    client,
    store,
    origin: ORIGIN,
    timers,
    pollIntervalMs: 10,
    ...overrides,
  });
}

function apiError(status, code, message = "nope") {
  return new ApiError({ status, code, message });
}

test("the state machine exposes the full status vocabulary", () => {
  assert.deepEqual(PAIRING_STATUSES, [
    "idle",
    "requesting",
    "pending",
    "approved",
    "denied",
    "expired",
    "unavailable",
    "rate_limited",
    "error",
  ]);
});

test("idle starts unpaired and resumes an already stored token", async () => {
  const store = memoryStore();
  const machine = machineFor(fakeClient({}), store);

  assert.equal(machine.getState().status, "idle");
  assert.equal(pairingCopy(machine.getState()).action, "Connect");

  await machine.start();
  assert.equal(machine.getState().status, "pending");

  const stored = memoryStore({ token: "tok", apiUrl: "http://127.0.0.1:8765" });
  const resumed = machineFor(fakeClient({}), stored);
  await resumed.start();
  assert.equal(resumed.getState().status, "approved");
  assert.deepEqual(stored.peek(), { token: "tok", apiUrl: "http://127.0.0.1:8765" });
});

test("requesting is visible while the pair request is in flight", async () => {
  let release;
  const pendingRequest = new Promise((resolve) => {
    release = resolve;
  });
  const machine = machineFor(
    fakeClient({ request: () => pendingRequest }),
    memoryStore(),
  );

  const started = machine.start();
  assert.equal(machine.getState().status, "requesting");

  release({ id: "req-1", status: "pending" });
  await started;
  assert.equal(machine.getState().status, "pending");
  assert.equal(machine.getState().requestId, "req-1");
});

test("pending copy names the exact extension origin", async () => {
  const machine = machineFor(fakeClient({}), memoryStore());
  await machine.start();

  const copy = pairingCopy(machine.getState());
  assert.equal(copy.title, "Waiting for approval");
  assert.match(copy.detail, /keeps waiting/);
  assert.match(copy.detail, new RegExp(ORIGIN));
});

test("resuming an existing request polls the approved token", async () => {
  const store = memoryStore();
  const machine = machineFor(
    fakeClient({
      poll: async () => ({
        status: "approved",
        token: "resumed-token",
        api_url: "http://127.0.0.1:8765",
      }),
    }),
    store,
  );

  await machine.resume("req-resumed");
  assert.equal(machine.getState().status, "pending");
  assert.equal(machine.getState().requestId, "req-resumed");

  await machine.pollNow();
  assert.equal(machine.getState().status, "approved");
  assert.equal(store.peek().token, "resumed-token");
});

test("approved stores the token and api_url", async () => {
  const store = memoryStore();
  const machine = machineFor(
    fakeClient({
      poll: async () => ({
        status: "approved",
        token: "approved-token",
        api_url: "http://127.0.0.1:9123",
      }),
    }),
    store,
  );

  await machine.start();
  await machine.pollNow();

  assert.equal(machine.getState().status, "approved");
  assert.deepEqual(store.peek(), {
    token: "approved-token",
    apiUrl: "http://127.0.0.1:9123",
  });
  assert.match(pairingCopy(machine.getState()).title, /Connected/);
});

test("approved polls redeliver the token", async () => {
  const store = memoryStore();
  let token = "first-token";
  const machine = machineFor(
    fakeClient({
      poll: async () => ({
        status: "approved",
        token,
        api_url: "http://127.0.0.1:8765",
      }),
    }),
    store,
  );

  await machine.start();
  await machine.pollNow();
  assert.equal(store.peek().token, "first-token");

  token = "second-token";
  await machine.pollNow();
  assert.equal(machine.getState().status, "approved");
  assert.equal(store.peek().token, "second-token");
});

test("a later 410 after approval keeps the stored token", async () => {
  const store = memoryStore();
  let reply = {
    status: "approved",
    token: "kept-token",
    api_url: "http://127.0.0.1:8765",
  };
  const machine = machineFor(
    fakeClient({
      poll: async () => {
        if (reply) {
          const value = reply;
          reply = null;
          return value;
        }
        throw apiError(410, "pair_expired", "the pairing request expired");
      },
    }),
    store,
  );

  await machine.start();
  await machine.pollNow();
  assert.equal(store.peek().token, "kept-token");

  await machine.pollNow();
  assert.equal(machine.getState().status, "approved");
  assert.equal(store.peek().token, "kept-token");
});

test("denied stops without storing a token", async () => {
  const store = memoryStore();
  const machine = machineFor(
    fakeClient({ poll: async () => ({ status: "denied" }) }),
    store,
  );

  await machine.start();
  await machine.pollNow();

  assert.equal(machine.getState().status, "denied");
  assert.equal(store.peek(), null);
  assert.equal(pairingCopy(machine.getState()).action, "Re-pair");
});

test("expired is reached before approval and offers a re-pair", async () => {
  const store = memoryStore();
  const machine = machineFor(
    fakeClient({
      poll: async () => {
        throw apiError(410, "pair_expired");
      },
    }),
    store,
  );

  await machine.start();
  await machine.pollNow();

  assert.equal(machine.getState().status, "expired");
  assert.equal(store.peek(), null);
  assert.equal(pairingCopy(machine.getState()).action, "Re-pair");
});

test("unavailable from a headless server says pairing needs the desktop app", async () => {
  const machine = machineFor(
    fakeClient({
      request: async () => {
        throw apiError(503, "pairing_unavailable");
      },
    }),
    memoryStore(),
  );

  await machine.start();
  assert.equal(machine.getState().status, "unavailable");
  const copy = pairingCopy(machine.getState());
  assert.match(copy.detail, /desktop app/);
  assert.doesNotMatch(copy.detail, /serve/);
  assert.equal(copy.action, "Try again");
});

test("rate limiting offers a short wait", async () => {
  const machine = machineFor(
    fakeClient({
      request: async () => {
        throw apiError(429, "rate_limited");
      },
    }),
    memoryStore(),
  );

  await machine.start();
  assert.equal(machine.getState().status, "rate_limited");
  const copy = pairingCopy(machine.getState());
  assert.match(copy.title, /Too many/);
  assert.match(copy.detail, /Wait/);
});

test("unexpected failures land in error with a port hint", async () => {
  const machine = machineFor(
    fakeClient({
      request: async () => {
        throw apiError(500, "internal", "internal failure");
      },
    }),
    memoryStore(),
  );

  await machine.start();
  assert.equal(machine.getState().status, "error");
  assert.match(pairingCopy(machine.getState()).detail, /port/);
});

test("poll-time unavailable and rate limiting update the copy", async () => {
  const unavailable = machineFor(
    fakeClient({
      poll: async () => {
        throw apiError(503, "pairing_unavailable");
      },
    }),
    memoryStore(),
  );
  await unavailable.start();
  await unavailable.pollNow();
  assert.equal(unavailable.getState().status, "unavailable");

  const limited = machineFor(
    fakeClient({
      poll: async () => {
        throw apiError(429, "rate_limited");
      },
    }),
    memoryStore(),
  );
  await limited.start();
  await limited.pollNow();
  assert.equal(limited.getState().status, "rate_limited");
});

test("401 and 403 clear the token and ask for a re-pair", async () => {
  for (const status of [401, 403]) {
    const store = memoryStore({ token: "old", apiUrl: "http://127.0.0.1:8765" });
    const machine = machineFor(fakeClient({}), store);
    await machine.start();
    assert.equal(machine.getState().status, "approved");

    await machine.handleAuthFailure(apiError(status, status === 401 ? "unauthorized" : "forbidden"));

    assert.equal(store.peek(), null);
    assert.equal(machine.getState().status, "idle");
    assert.equal(machine.getState().needsRepair, true);
    assert.equal(pairingCopy(machine.getState()).action, "Re-pair");
  }
});

test("a missing request with no stored token returns to idle", async () => {
  const machine = machineFor(
    fakeClient({
      poll: async () => {
        throw apiError(404, "not_found");
      },
    }),
    memoryStore(),
  );

  await machine.start();
  await machine.pollNow();

  assert.equal(machine.getState().status, "idle");
  assert.equal(machine.getState().needsRepair, false);
});

test("a pending poll is scheduled with the configured backoff and runs once", async () => {
  const fakeTimers = controllableTimers();
  let polls = 0;
  const machine = createPairing({
    client: fakeClient({
      poll: async () => {
        polls += 1;
        return { status: "pending" };
      },
    }),
    store: memoryStore(),
    origin: ORIGIN,
    timers: fakeTimers,
    pollIntervalMs: 250,
  });

  await machine.start();
  assert.equal(fakeTimers.pending().length, 1);
  assert.equal(fakeTimers.pending()[0].milliseconds, 250);

  fakeTimers.run(fakeTimers.lastId());
  await tick();
  assert.equal(polls, 1);
  assert.equal(fakeTimers.pending().length, 1);
});

test("stopping invalidates a scheduled poll generation", async () => {
  const fakeTimers = controllableTimers();
  let polls = 0;
  const machine = createPairing({
    client: fakeClient({
      poll: async () => {
        polls += 1;
        return { status: "pending" };
      },
    }),
    store: memoryStore(),
    origin: ORIGIN,
    timers: fakeTimers,
    pollIntervalMs: 50,
  });

  await machine.start();
  const timer = fakeTimers.lastId();
  machine.stop();

  fakeTimers.run(timer);
  await tick();
  assert.equal(polls, 0);
  assert.equal(fakeTimers.pending().length, 0);
});

test("a scheduled poll does not duplicate one already in flight", async () => {
  const fakeTimers = controllableTimers();
  let polls = 0;
  let release;
  const inFlight = new Promise((resolve) => {
    release = resolve;
  });
  const machine = createPairing({
    client: fakeClient({
      poll: async () => {
        polls += 1;
        return inFlight;
      },
    }),
    store: memoryStore(),
    origin: ORIGIN,
    timers: fakeTimers,
    pollIntervalMs: 50,
  });

  await machine.start();
  const scheduled = fakeTimers.lastId();

  const manual = machine.pollNow();
  fakeTimers.run(scheduled);
  await tick();
  assert.equal(polls, 1);

  release({ status: "pending" });
  await manual;
  await tick();
  assert.equal(polls, 1);
  assert.equal(fakeTimers.pending().length, 1);

  fakeTimers.run(fakeTimers.lastId());
  await tick();
  assert.equal(polls, 2);
});

test("denied stops scheduling further polls", async () => {
  const fakeTimers = controllableTimers();
  let polls = 0;
  const machine = createPairing({
    client: fakeClient({
      poll: async () => {
        polls += 1;
        return { status: "denied" };
      },
    }),
    store: memoryStore(),
    origin: ORIGIN,
    timers: fakeTimers,
    pollIntervalMs: 50,
  });

  await machine.start();
  fakeTimers.run(fakeTimers.lastId());
  await tick();

  assert.equal(machine.getState().status, "denied");
  assert.equal(polls, 1);
  assert.equal(fakeTimers.pending().length, 0);
});

test("expired stops scheduling further polls", async () => {
  const fakeTimers = controllableTimers();
  let polls = 0;
  const machine = createPairing({
    client: fakeClient({
      poll: async () => {
        polls += 1;
        throw apiError(410, "pair_expired");
      },
    }),
    store: memoryStore(),
    origin: ORIGIN,
    timers: fakeTimers,
    pollIntervalMs: 50,
  });

  await machine.start();
  fakeTimers.run(fakeTimers.lastId());
  await tick();

  assert.equal(machine.getState().status, "expired");
  assert.equal(polls, 1);
  assert.equal(fakeTimers.pending().length, 0);
});

test("resuming a stored pending id schedules its first poll", async () => {
  const fakeTimers = controllableTimers();
  const polled = [];
  const machine = createPairing({
    client: fakeClient({
      poll: async (id) => {
        polled.push(id);
        return { status: "pending" };
      },
    }),
    store: memoryStore(),
    origin: ORIGIN,
    timers: fakeTimers,
    pollIntervalMs: 50,
  });

  await machine.resume("stored-request");
  assert.equal(fakeTimers.pending().length, 1);

  fakeTimers.run(fakeTimers.lastId());
  await tick();
  assert.deepEqual(polled, ["stored-request"]);
});
