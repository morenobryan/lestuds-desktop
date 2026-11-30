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

test("unavailable from a headless server says to start lestuds", async () => {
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
  assert.match(copy.detail, /Start lestuds/);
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
