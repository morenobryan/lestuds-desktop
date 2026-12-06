import assert from "node:assert/strict";
import test from "node:test";

import { MENU_ID, createBackground } from "../background.js";
import { offersUndo } from "../undo.js";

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
    run(id) {
      const timer = timers.get(id);
      if (!timer) throw new Error(`unknown timer ${id}`);
      return timer.callback();
    },
    lastId() {
      return Math.max(...timers.keys());
    },
    delays() {
      return [...timers.values()].map((timer) => timer.milliseconds);
    },
    pending() {
      return [...timers.values()].filter((timer) => !timer.cleared).length;
    },
  };
}

function fakeChrome({
  storage = {},
  tabs = [],
  metadata = null,
  runtimeId = "test-extension-id",
} = {}) {
  const data = { ...storage };
  const badgeCalls = [];
  const scriptCalls = [];
  let badgeText = "";
  const listeners = {};
  const event = (name) => ({
    addListener(callback) {
      listeners[name] = callback;
    },
  });

  const local = {
    async get(keys) {
      if (keys == null) return { ...data };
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

  const chromeApi = {
    runtime: {
      id: runtimeId,
      getURL(path) {
        return `chrome-extension://${runtimeId}/${path}`;
      },
      onInstalled: event("installed"),
      onMessage: event("message"),
      lastError: undefined,
    },
    contextMenus: {
      create(_options, callback) {
        callback?.();
      },
      onClicked: event("contextMenu"),
    },
    commands: {
      onCommand: event("command"),
    },
    storage: { local, onChanged: event("storageChanged") },
    tabs: {
      async query() {
        return tabs;
      },
      async get(id) {
        return tabs.find((tab) => tab.id === id) ?? null;
      },
      async sendMessage() {
        return metadata ? { metadata } : undefined;
      },
    },
    scripting: {
      async executeScript(details) {
        scriptCalls.push(details);
      },
    },
    action: {
      async setBadgeBackgroundColor() {},
      async setBadgeText({ text }) {
        badgeText = text;
        badgeCalls.push(text);
      },
    },
  };

  return {
    chromeApi,
    data,
    badgeCalls,
    scriptCalls,
    getBadgeText: () => badgeText,
    listeners,
  };
}

const AUTH = { token: "tok-123", api_url: "http://127.0.0.1:8765" };
const METADATA = {
  url: "https://example.com/post?utm_source=feed",
  canonicalUrl: "https://example.com/post",
  title: "Canonical title",
  byline: "Ada Lovelace",
  site: "Example",
  durationSeconds: 125,
  medium: "video",
};

function createdFetch(calls, status = 201, body = { id: "item-1" }) {
  return async (url, init) => {
    calls.push({ url, init });
    return jsonResponse(status, body);
  };
}

test("the background save handler sends injected metadata and the selected section", async () => {
  const calls = [];
  const fake = fakeChrome({
    storage: AUTH,
    tabs: [{ id: 7, url: "https://example.com/post", title: "Tab title" }],
    metadata: METADATA,
  });
  const background = createBackground({
    chromeApi: fake.chromeApi,
    fetchImpl: createdFetch(calls),
    timers: fakeTimers(),
  });

  const result = await background.saveTab(
    { id: 7, url: "https://example.com/post", title: "Tab title" },
    "section-1",
  );

  assert.equal(result.ok, true);
  assert.equal(result.kind, "created");
  assert.equal(calls.length, 1);
  assert.equal(calls[0].url, "http://127.0.0.1:8765/api/v1/items");
  assert.deepEqual(JSON.parse(calls[0].init.body), {
    url: "https://example.com/post",
    title: "Canonical title",
    byline: "Ada Lovelace",
    site: "Example",
    medium: "video",
    total_minutes: 3,
    section_id: "section-1",
  });
  assert.equal(fake.getBadgeText(), "✓");
});

test("the shortcut handler saves the active tab", async () => {
  const calls = [];
  const fake = fakeChrome({
    storage: AUTH,
    tabs: [{ id: 7, url: "https://example.com/post", title: "Tab title" }],
    metadata: METADATA,
  });
  const background = createBackground({
    chromeApi: fake.chromeApi,
    fetchImpl: createdFetch(calls),
    timers: fakeTimers(),
  });

  const result = await background.handleCommand("save-page");

  assert.equal(result.ok, true);
  assert.equal(calls.length, 1);
  const payload = JSON.parse(calls[0].init.body);
  assert.equal(payload.url, "https://example.com/post");
  assert.equal("section_id" in payload, false);
});

test("the shortcut checks auth before injecting the content script", async () => {
  const calls = [];
  const fake = fakeChrome({
    storage: {},
    tabs: [{ id: 7, url: "https://example.com/post", title: "Tab title" }],
    metadata: METADATA,
  });
  const background = createBackground({
    chromeApi: fake.chromeApi,
    fetchImpl: createdFetch(calls),
    timers: fakeTimers(),
  });

  const result = await background.handleCommand("save-page");

  assert.equal(result.ok, false);
  assert.equal(result.code, "unpaired");
  assert.equal(calls.length, 0, "an unpaired shortcut must not call the API");
  assert.equal(fake.scriptCalls.length, 0, "an unpaired shortcut must not inject the content script");
  assert.equal(fake.getBadgeText(), "!");
});

test("a duplicate save uses a neutral badge instead of a failure", async () => {
  const fake = fakeChrome({ storage: AUTH });
  const background = createBackground({
    chromeApi: fake.chromeApi,
    fetchImpl: async () =>
      jsonResponse(409, {
        error: {
          code: "duplicate",
          message: "an item with this URL already exists",
          details: { existing_item_id: "existing-id" },
        },
      }),
    timers: fakeTimers(),
  });

  const result = await background.savePayload({ url: "https://example.com/post" });
  assert.equal(result.ok, true);
  assert.equal(result.kind, "duplicate");
  assert.equal(fake.getBadgeText(), "•");
});

test("the context menu saves an http link and rejects non-http links", async () => {
  const calls = [];
  const fake = fakeChrome({ storage: AUTH });
  const background = createBackground({
    chromeApi: fake.chromeApi,
    fetchImpl: createdFetch(calls),
    timers: fakeTimers(),
  });

  const rejected = await background.handleContextMenu({
    menuItemId: MENU_ID,
    linkUrl: "mailto:ada@example.com",
  });
  assert.equal(rejected.ok, false);
  assert.equal(rejected.code, "unsupported_page");
  assert.match(rejected.message, /can't be saved/);
  assert.equal(calls.length, 0);
  assert.equal(fake.getBadgeText(), "!");

  const saved = await background.handleContextMenu({
    menuItemId: MENU_ID,
    linkUrl: "https://example.com/linked",
  });
  assert.equal(saved.ok, true);
  assert.equal(calls.length, 1);
  assert.deepEqual(JSON.parse(calls[0].init.body), { url: "https://example.com/linked" });
});

test("the message handler accepts only the popup sender", async () => {
  const calls = [];
  const runtimeId = "test-extension-id";
  const fake = fakeChrome({
    storage: AUTH,
    tabs: [{ id: 7, url: "https://example.com/post", title: "Tab title" }],
    metadata: METADATA,
    runtimeId,
  });
  const background = createBackground({
    chromeApi: fake.chromeApi,
    fetchImpl: createdFetch(calls),
    timers: fakeTimers(),
  });
  const popupSender = {
    id: runtimeId,
    url: `chrome-extension://${runtimeId}/popup.html`,
  };

  const accepted = await background.handleMessage(
    { type: "lestuds:save", tabId: 7, sectionId: "" },
    popupSender,
  );
  assert.equal(accepted.ok, true);
  assert.equal(calls.length, 1);

  const fromPage = await background.handleMessage(
    { type: "lestuds:save", tabId: 7 },
    { id: runtimeId, url: "https://example.com/post" },
  );
  assert.equal(fromPage.ok, false);
  assert.equal(fromPage.code, "forbidden_sender");
  assert.equal(calls.length, 1);

  const fromOtherExtension = await background.handleMessage(
    { type: "lestuds:save", tabId: 7 },
    { id: "other-extension", url: "chrome-extension://other-extension/popup.html" },
  );
  assert.equal(fromOtherExtension.ok, false);
  assert.equal(fromOtherExtension.code, "forbidden_sender");
  assert.equal(calls.length, 1);
});

test("401 removes the token and persists a needs-repair marker", async () => {
  const calls = [];
  const fake = fakeChrome({ storage: AUTH });
  const background = createBackground({
    chromeApi: fake.chromeApi,
    fetchImpl: async (url, init) => {
      calls.push({ url, init });
      return jsonResponse(401, {
        error: { code: "unauthorized", message: "invalid token" },
      });
    },
    timers: fakeTimers(),
  });

  const result = await background.savePayload({ url: "https://example.com/post" });

  assert.equal(result.ok, false);
  assert.equal(result.code, "unauthorized");
  assert.equal(fake.data.token, undefined);
  assert.equal(fake.data.api_url, undefined);
  assert.equal(fake.data.needs_repair, true);
  assert.equal(fake.getBadgeText(), "!");
});

test("an older badge timer cannot clear a newer badge", async () => {
  const timers = fakeTimers();
  const fake = fakeChrome({ storage: AUTH });
  const background = createBackground({
    chromeApi: fake.chromeApi,
    fetchImpl: async () => jsonResponse(201, { id: "item-1" }),
    timers,
  });

  await background.flashBadge({ kind: "created" });
  const firstTimer = timers.lastId();
  assert.equal(fake.getBadgeText(), "✓");

  await background.flashBadge({ ok: false });
  const secondTimer = timers.lastId();
  assert.equal(fake.getBadgeText(), "!");

  timers.run(firstTimer);
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(fake.getBadgeText(), "!");

  timers.run(secondTimer);
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(fake.getBadgeText(), "");
});

test("installing starts the pairing watcher and re-checks when the request changes", async () => {
  const fake = fakeChrome({
    storage: {
      pair_request: { id: "r1", apiUrl: "http://127.0.0.1:8765", createdAt: Date.now() },
    },
  });
  const calls = [];
  const background = createBackground({
    chromeApi: fake.chromeApi,
    fetchImpl: createdFetch(calls, 200, { status: "pending" }),
    timers: fakeTimers(),
  });
  background.install();
  await new Promise((resolve) => setImmediate(resolve));
  await new Promise((resolve) => setImmediate(resolve));
  assert.match(fake.getBadgeText(), /^[12]:\d\d$/);
  assert.equal(typeof fake.listeners.storageChanged, "function");

  delete fake.data.pair_request;
  fake.listeners.storageChanged({ pair_request: { oldValue: {} } }, "local");
  await new Promise((resolve) => setImmediate(resolve));
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(fake.getBadgeText(), "");
});

test("the popup save result carries the real HTTP status so Undo can tell 201 from 200", async () => {
  for (const status of [201, 200]) {
    const fake = fakeChrome({
      storage: AUTH,
      tabs: [{ id: 7, url: "https://example.com/post", title: "T" }],
      metadata: METADATA,
    });
    const background = createBackground({
      chromeApi: fake.chromeApi,
      fetchImpl: createdFetch([], status),
      timers: fakeTimers(),
    });
    const result = await background.saveTab(
      { id: 7, url: "https://example.com/post", title: "T" },
      "",
    );
    assert.equal(result.status, status);
    assert.equal(result.item.id, "item-1");
  }
});

test("a save result without a status never offers Undo", async () => {
  const fake = fakeChrome({
    storage: AUTH,
    tabs: [{ id: 7, url: "https://example.com/post", title: "T" }],
    metadata: METADATA,
  });
  const background = createBackground({
    chromeApi: fake.chromeApi,
    timers: fakeTimers(),
    clientFactory: () => ({
      save: async () => ({ kind: "created", item: { id: "item-1" } }),
    }),
  });
  const result = await background.saveTab(
    { id: 7, url: "https://example.com/post", title: "T" },
    "",
  );
  assert.equal(result.ok, true);
  assert.equal(result.status, 0);
  assert.equal(offersUndo(result), false);
});
