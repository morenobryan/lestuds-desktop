import assert from "node:assert/strict";
import test from "node:test";

import { ApiError, createClient } from "../api.js";
import {
  UNDONE_MESSAGE,
  UNDO_REFUSED_MESSAGE,
  UNDO_WINDOW_MS,
  createUndo,
  offersUndo,
} from "../undo.js";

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
  const pending = new Map();
  let next = 1;
  return {
    setTimeout(callback, ms) {
      pending.set(next, { callback, ms });
      return next++;
    },
    clearTimeout(handle) {
      pending.delete(handle);
    },
    pending,
    fire() {
      for (const [handle, { callback }] of [...pending]) {
        pending.delete(handle);
        callback();
      }
    },
  };
}

function fakeView() {
  const log = [];
  return {
    log,
    show: (windowMs) => log.push(["show", windowMs]),
    hide: () => log.push(["hide"]),
    setBusy: (busy) => log.push(["busy", busy]),
    message: (text, isError) => log.push(["message", text, isError]),
  };
}

const created = { ok: true, kind: "created", status: 201, item: { id: "item-1" } };

test("undo is offered only for a save that created the item (HTTP 201)", () => {
  assert.equal(offersUndo(created), true);
  assert.equal(offersUndo({ ...created, status: 200 }), false);
  assert.equal(offersUndo({ ok: true, kind: "duplicate", status: 409, existingItemId: "x" }), false);
  assert.equal(offersUndo({ ok: false, status: 0, code: "error" }), false);
  assert.equal(offersUndo({ ...created, item: {} }), false);
  assert.equal(offersUndo(null), false);
});

test("offer shows the button for ten seconds, then hides it and keeps the message", () => {
  const timers = fakeTimers();
  const view = fakeView();
  const undo = createUndo({ timers, view, getClient: () => null });

  assert.equal(UNDO_WINDOW_MS, 10000);
  assert.equal(undo.offer({ ...created, status: 200 }), false);
  assert.deepEqual(view.log, []);

  assert.equal(undo.offer(created), true);
  assert.deepEqual(view.log, [["show", 10000]]);
  assert.equal([...timers.pending.values()][0].ms, 10000);

  timers.fire();
  assert.deepEqual(view.log.at(-1), ["hide"]);
  assert.equal(view.log.some((entry) => entry[0] === "message"), false);
});

test("run posts to the undo endpoint and replaces the message on success", async () => {
  const calls = [];
  const client = createClient({
    baseUrl: "http://127.0.0.1:8765",
    token: "tok-1",
    fetchImpl: async (url, init) => {
      calls.push({ url, init });
      return jsonResponse(200, { deleted: "item-1" });
    },
  });
  const timers = fakeTimers();
  const view = fakeView();
  const undo = createUndo({ timers, view, getClient: () => client });
  undo.offer(created);
  await undo.run();

  assert.equal(calls.length, 1);
  assert.equal(calls[0].url, "http://127.0.0.1:8765/api/v1/captures/item-1/undo");
  assert.equal(calls[0].init.method, "POST");
  assert.equal(calls[0].init.headers.Authorization, "Bearer tok-1");
  assert.equal(calls[0].init.headers["Content-Type"], "application/json");
  assert.equal(calls[0].init.body, "{}");
  assert.equal(UNDONE_MESSAGE, "Removed. Nothing was saved.");
  assert.deepEqual(view.log.slice(1), [
    ["busy", true],
    ["hide"],
    ["message", UNDONE_MESSAGE, false],
  ]);
  assert.equal(timers.pending.size, 0);
});

test("a second click while the request is in flight does nothing", async () => {
  let release;
  let count = 0;
  const client = {
    undoCapture: () => {
      count += 1;
      return new Promise((resolve) => {
        release = resolve;
      });
    },
  };
  const undo = createUndo({ timers: fakeTimers(), view: fakeView(), getClient: () => client });
  undo.offer(created);
  const first = undo.run();
  await undo.run();
  release({ deleted: "item-1" });
  await first;
  assert.equal(count, 1);
});

test("the window expiring mid-request does not hide the button before it settles", async () => {
  let release;
  const client = {
    undoCapture: () =>
      new Promise((resolve, reject) => {
        release = reject;
      }),
  };
  const timers = fakeTimers();
  const view = fakeView();
  const undo = createUndo({ timers, view, getClient: () => client });
  undo.offer(created);
  const running = undo.run();
  timers.fire();
  assert.equal(view.log.some((entry) => entry[0] === "hide"), false);
  release(new ApiError({ status: 409, code: "undo_unavailable", message: "x" }));
  await running;
  assert.deepEqual(view.log.at(-1), ["message", UNDO_REFUSED_MESSAGE, true]);
});

test("a 409 undo_unavailable says plainly it was already changed", async () => {
  const client = createClient({
    baseUrl: "http://127.0.0.1:8765",
    token: "tok-1",
    fetchImpl: async () =>
      jsonResponse(409, { error: { code: "undo_unavailable", message: "item was touched" } }),
  });
  const view = fakeView();
  const undo = createUndo({ timers: fakeTimers(), view, getClient: () => client });
  undo.offer(created);
  await undo.run();
  assert.equal(UNDO_REFUSED_MESSAGE, "Couldn't undo: it was already changed");
  assert.deepEqual(view.log.slice(-2), [["hide"], ["message", UNDO_REFUSED_MESSAGE, true]]);
});

test("auth failures go to the pairing recovery, other failures use the save error copy", async () => {
  const auth = [];
  const view = fakeView();
  const authClient = {
    undoCapture: async () => {
      throw new ApiError({ status: 401, code: "unauthorized", message: "no" });
    },
  };
  const undo = createUndo({
    timers: fakeTimers(),
    view,
    getClient: () => authClient,
    onAuthFailure: async (error) => auth.push(error.status),
  });
  undo.offer(created);
  await undo.run();
  assert.deepEqual(auth, [401]);
  assert.equal(view.log.some((entry) => entry[0] === "message"), false);

  const view2 = fakeView();
  const down = {
    undoCapture: async () => {
      throw new ApiError({ status: 0, code: "unavailable", message: "lestuds isn't reachable" });
    },
  };
  const undo2 = createUndo({ timers: fakeTimers(), view: view2, getClient: () => down });
  undo2.offer(created);
  await undo2.run();
  assert.deepEqual(view2.log.at(-1), [
    "message",
    "lestuds isn't running. Start it and try again.",
    true,
  ]);
});

test("dismiss clears the window so a new save starts clean", () => {
  const timers = fakeTimers();
  const view = fakeView();
  const undo = createUndo({ timers, view, getClient: () => null });
  undo.offer(created);
  undo.dismiss();
  assert.equal(timers.pending.size, 0);
  assert.deepEqual(view.log.at(-1), ["hide"]);
});

test("undoCapture validates its id and never puts the token in the URL", async () => {
  const urls = [];
  const client = createClient({
    baseUrl: "http://127.0.0.1:8765",
    token: "secret-token",
    fetchImpl: async (url) => {
      urls.push(url);
      return jsonResponse(200, { deleted: "a/b" });
    },
  });
  await client.undoCapture("a/b");
  assert.equal(urls[0], "http://127.0.0.1:8765/api/v1/captures/a%2Fb/undo");
  assert.equal(urls[0].includes("secret-token"), false);
  await assert.rejects(() => client.undoCapture(""), (error) => error.code === "invalid_item_id");
});

test("undoCapture surfaces refusals and 400s as typed errors", async () => {
  const replies = [
    jsonResponse(409, { error: { code: "undo_unavailable", message: "too old" } }),
    jsonResponse(400, { error: { code: "invalid_item_id", message: "bad id" } }),
    jsonResponse(403, { error: { code: "forbidden", message: "no" } }),
  ];
  const client = createClient({
    baseUrl: "http://127.0.0.1:8765",
    token: "t",
    fetchImpl: async () => replies.shift(),
  });
  await assert.rejects(() => client.undoCapture("i"), (e) => e.status === 409 && e.code === "undo_unavailable");
  await assert.rejects(() => client.undoCapture("i"), (e) => e.status === 400 && e.code === "invalid_item_id");
  await assert.rejects(() => client.undoCapture("i"), (e) => e.status === 403);
});

test("save reports the HTTP status so only a 201 counts as created", async () => {
  const replies = [jsonResponse(201, { id: "n" }), jsonResponse(200, { id: "old" })];
  const client = createClient({
    baseUrl: "http://127.0.0.1:8765",
    token: "t",
    fetchImpl: async () => replies.shift(),
  });
  assert.equal((await client.save({ url: "https://e.com" })).status, 201);
  assert.equal((await client.save({ url: "https://e.com" }, { force: true })).status, 200);
});

test("popup markup has a real Undo button, a polite live region and a decorative countdown", async () => {
  const { readFileSync } = await import("node:fs");
  const html = readFileSync(new URL("../popup.html", import.meta.url), "utf8");
  assert.match(html, /<button id="undo-button"[^>]*type="button"/);
  assert.match(html, /id="message-text" role="status" aria-live="polite"/);
  assert.match(html, /id="undo-bar"[^>]*aria-hidden="true"/);
  const css = readFileSync(new URL("../popup.css", import.meta.url), "utf8");
  assert.match(css, /prefers-reduced-motion/);
});

test("a stale undo completing after a newer save leaves the new offer and message alone", async () => {
  for (const outcome of ["success", "refused"]) {
    let settle;
    const client = {
      undoCapture: () =>
        new Promise((resolve, reject) => {
          settle =
            outcome === "success"
              ? resolve
              : () => reject(new ApiError({ status: 409, code: "undo_unavailable", message: "x" }));
        }),
    };
    const timers = fakeTimers();
    const view = fakeView();
    const undo = createUndo({ timers, view, getClient: () => client });
    undo.offer(created);
    const stale = undo.run();

    // The user saves another page while the first undo is still in flight.
    undo.dismiss();
    assert.equal(undo.offer({ ...created, item: { id: "item-2" } }), true);
    view.log.length = 0;

    settle({ deleted: "item-1" });
    await stale;
    assert.deepEqual(view.log, [], `${outcome}: the stale completion touched the view`);
    assert.equal(timers.pending.size, 1, "the new offer keeps its timer");

    // The new offer still undoes its own item.
    const calls = [];
    const next = createUndo({
      timers: fakeTimers(),
      view: fakeView(),
      getClient: () => ({ undoCapture: async (id) => calls.push(id) }),
    });
    next.offer({ ...created, item: { id: "item-2" } });
    await next.run();
    assert.deepEqual(calls, ["item-2"]);
  }
});

test("the new offer can run its own undo while an older request is still in flight", async () => {
  const calls = [];
  let release;
  const client = {
    undoCapture: (id) => {
      calls.push(id);
      return id === "item-1"
        ? new Promise((resolve) => {
            release = resolve;
          })
        : Promise.resolve({});
    },
  };
  const view = fakeView();
  const undo = createUndo({ timers: fakeTimers(), view, getClient: () => client });
  undo.offer(created);
  const stale = undo.run();
  undo.dismiss();
  undo.offer({ ...created, item: { id: "item-2" } });
  await undo.run();
  assert.deepEqual(calls, ["item-1", "item-2"]);
  assert.deepEqual(view.log.at(-1), ["message", UNDONE_MESSAGE, false]);
  release({});
  await stale;
  assert.deepEqual(view.log.at(-1), ["message", UNDONE_MESSAGE, false]);
});

test("a stale undo rejected with 401 or 403 still prompts to re-pair and leaves the new offer alone", async () => {
  for (const status of [401, 403]) {
    let settle;
    const client = {
      undoCapture: () =>
        new Promise((_resolve, reject) => {
          settle = () => reject(new ApiError({ status, code: "unauthorized", message: "no" }));
        }),
    };
    const auth = [];
    const timers = fakeTimers();
    const view = fakeView();
    const undo = createUndo({
      timers,
      view,
      getClient: () => client,
      onAuthFailure: async (error) => auth.push(error.status),
    });
    undo.offer(created);
    const stale = undo.run();
    undo.dismiss();
    assert.equal(undo.offer({ ...created, item: { id: "item-2" } }), true);
    view.log.length = 0;

    settle();
    await stale;
    assert.deepEqual(auth, [status], `${status}: re-pair prompt`);
    assert.deepEqual(view.log, [], `${status}: the view is untouched`);
    assert.equal(timers.pending.size, 1, "the new offer keeps its timer");
  }
});

test("a stale non-auth failure does not prompt to re-pair", async () => {
  let settle;
  const client = {
    undoCapture: () =>
      new Promise((_resolve, reject) => {
        settle = () => reject(new ApiError({ status: 409, code: "undo_unavailable", message: "x" }));
      }),
  };
  const auth = [];
  const undo = createUndo({
    timers: fakeTimers(),
    view: fakeView(),
    getClient: () => client,
    onAuthFailure: async (error) => auth.push(error.status),
  });
  undo.offer(created);
  const stale = undo.run();
  undo.dismiss();
  settle();
  await stale;
  assert.deepEqual(auth, []);
});
