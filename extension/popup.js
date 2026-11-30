//! Popup controller: pairing, health, sections and save feedback.

import { apiUrlForPort, createClient } from "./api.js";
import {
  describeSaveResult,
  isSavableUrl,
  saveErrorMessage,
  sectionOptions,
} from "./capture.js";
import { createPairing, pairingCopy } from "./pairing.js";

const ORIGIN = chrome.runtime.getURL("").replace(/\/$/, "");
const PAIR_REQUEST_KEY = "pair_request";
const PAIR_WINDOW_MS = 120_000;

const tokenStore = {
  async get() {
    const { token, api_url } = await chrome.storage.local.get(["token", "api_url"]);
    return token && api_url ? { token, apiUrl: api_url } : null;
  },
  async setApproved({ token, apiUrl }) {
    await chrome.storage.local.set({ token, api_url: apiUrl });
  },
  async clear() {
    await chrome.storage.local.remove(["token", "api_url"]);
  },
};

const el = {
  subtitle: document.getElementById("subtitle"),
  statusDot: document.getElementById("status-dot"),
  pairingView: document.getElementById("pairing-view"),
  pairingTitle: document.getElementById("pairing-title"),
  pairingDetail: document.getElementById("pairing-detail"),
  pairingProgress: document.getElementById("pairing-progress"),
  progressLabel: document.getElementById("progress-label"),
  portRow: document.getElementById("port-row"),
  port: document.getElementById("port"),
  pairingAction: document.getElementById("pairing-action"),
  pairingError: document.getElementById("pairing-error"),
  connectedView: document.getElementById("connected-view"),
  connectionUrl: document.getElementById("connection-url"),
  saveInbox: document.getElementById("save-inbox"),
  sectionSelect: document.getElementById("section-select"),
  saveMessage: document.getElementById("save-message"),
  messageText: document.getElementById("message-text"),
  duplicateRow: document.getElementById("duplicate-row"),
  existingId: document.getElementById("existing-id"),
  retryHealth: document.getElementById("retry-health"),
};

let pairing = null;
let apiClient = null;
let connectedGeneration = 0;
let saving = false;
let canSave = false;
let sectionsReady = false;
let pairBaseUrl = "";
let pairCreatedAt = 0;

function setView(view) {
  el.pairingView.hidden = view !== "pairing";
  el.connectedView.hidden = view !== "connected";
}

function setDot(kind) {
  el.statusDot.className = "dot";
  if (kind) el.statusDot.classList.add(kind);
}

function resetSections() {
  sectionsReady = false;
  el.sectionSelect.replaceChildren(new Option("File into section…", ""));
  el.sectionSelect.disabled = true;
}

function renderPairing(state) {
  setView("pairing");
  const copy = pairingCopy(state);
  el.pairingTitle.textContent = copy.title;
  el.pairingDetail.textContent = copy.detail;
  el.pairingError.hidden = true;

  const waiting = state.status === "requesting" || state.status === "pending";
  el.pairingProgress.hidden = !waiting;
  if (waiting) {
    el.progressLabel.textContent =
      state.status === "requesting" ? "Contacting lestuds…" : "Approve the request in lestuds…";
  }

  el.portRow.hidden = waiting;
  el.pairingAction.hidden = waiting || !copy.action;
  if (copy.action) el.pairingAction.textContent = copy.action;

  el.subtitle.textContent =
    state.status === "pending"
      ? "Waiting for approval"
      : state.status === "requesting"
        ? "Connecting…"
        : "Capture to your local library";
  setDot(waiting ? "waiting" : state.status === "approved" ? "on" : null);
}

function renderConnected(stored) {
  setView("connected");
  setDot("on");
  el.subtitle.textContent = "Connected to your local library";
  el.connectionUrl.textContent = stored.apiUrl.replace(/^https?:\/\//, "");
  el.saveMessage.hidden = true;
  el.duplicateRow.hidden = true;
  el.existingId.textContent = "";
  el.retryHealth.hidden = true;
  canSave = false;
  el.saveInbox.disabled = true;
  el.saveInbox.textContent = "Save to Inbox";
  resetSections();
}

async function onPairingChange(state) {
  if (state.status === "approved") {
    await forgetPendingRequest();
    void enterConnected();
    return;
  }
  if (state.status === "pending") {
    await rememberPendingRequest(state);
  } else if (
    state.status === "denied" ||
    state.status === "expired" ||
    state.status === "error" ||
    state.status === "rate_limited" ||
    state.status === "unavailable"
  ) {
    await forgetPendingRequest();
  }
  renderPairing(state);
}

async function rememberPendingRequest(state) {
  if (!state.requestId || !pairBaseUrl) return;
  await chrome.storage.local.set({
    [PAIR_REQUEST_KEY]: {
      id: state.requestId,
      apiUrl: pairBaseUrl,
      createdAt: pairCreatedAt || Date.now(),
    },
  });
}

async function forgetPendingRequest() {
  await chrome.storage.local.remove(PAIR_REQUEST_KEY);
}

function isFreshPairRequest(request) {
  return Boolean(
    request &&
      typeof request.id === "string" &&
      typeof request.apiUrl === "string" &&
      Number.isFinite(request.createdAt) &&
      Date.now() - request.createdAt < PAIR_WINDOW_MS,
  );
}

async function enterConnected() {
  const generation = ++connectedGeneration;
  const stored = await tokenStore.get();
  if (!stored?.token) {
    renderPairing(pairing?.getState() ?? { status: "idle", origin: ORIGIN, needsRepair: true });
    return;
  }

  const port = portFromApiUrl(stored.apiUrl);
  if (port) {
    el.port.value = String(port);
    await chrome.storage.local.set({ pairing_port: String(port) });
  }

  apiClient = createClient({ baseUrl: stored.apiUrl, token: stored.token });
  renderConnected(stored);

  const health = await apiClient.health();
  if (generation !== connectedGeneration) return;
  if (!health.ok) {
    showMessage(
      "lestuds isn't running. Start the desktop app or `lestuds serve`, then retry.",
      true,
    );
    el.retryHealth.hidden = false;
    return;
  }

  canSave = true;
  el.saveInbox.disabled = false;
  await loadSections(generation);
}

async function loadSections(generation) {
  try {
    const sections = await apiClient.sections();
    if (generation !== connectedGeneration) return;
    resetSections();
    for (const section of sectionOptions(sections)) {
      el.sectionSelect.append(new Option(section.name, section.id));
    }
    sectionsReady = true;
    el.sectionSelect.disabled = el.sectionSelect.options.length <= 1;
  } catch (error) {
    if (generation !== connectedGeneration) return;
    if (error?.status === 401 || error?.status === 403) {
      await handleAuthFailure(error);
      return;
    }
    showMessage(saveErrorMessage(error), true);
  }
}

function showMessage(text, isError = false) {
  el.saveMessage.hidden = false;
  el.saveMessage.classList.toggle("error-text", Boolean(isError));
  el.messageText.textContent = text;
  el.duplicateRow.hidden = true;
  el.existingId.textContent = "";
}

function showDuplicate(existingItemId) {
  el.saveMessage.hidden = false;
  el.saveMessage.classList.remove("error-text");
  el.messageText.textContent = "This page is already in lestuds.";
  el.duplicateRow.hidden = false;
  el.existingId.textContent = existingItemId || "unknown id";
}

async function saveTo(sectionId, sectionName) {
  if (saving || !canSave) return;

  const tabs = await chrome.tabs.query({ active: true, currentWindow: true });
  const tab = tabs[0];
  if (!isSavableUrl(tab?.url)) {
    showMessage("This page can't be saved. Open an article and try again.", true);
    return;
  }

  saving = true;
  let saved = false;
  el.saveInbox.disabled = true;
  el.sectionSelect.disabled = true;
  el.saveInbox.textContent = "Saving…";

  try {
    const result = await chrome.runtime.sendMessage({
      type: "lestuds:save",
      tabId: tab.id,
      sectionId: sectionId || "",
    });

    if (!result) {
      throw new Error("The extension did not answer.");
    }

    if (result.ok) {
      saved = true;
      if (result.kind === "duplicate") {
        showDuplicate(result.existingItemId);
      } else {
        showMessage(
          describeSaveResult({
            kind: "created",
            sectionName: sectionId ? sectionName : "",
          }),
        );
      }
    } else if (result.code === "unauthorized" || result.code === "unpaired") {
      await handleAuthFailure({
        status: result.status || 401,
        code: "unauthorized",
        message: result.message,
      });
    } else {
      showMessage(saveErrorMessage(result), true);
    }
  } catch (error) {
    showMessage(saveErrorMessage(error), true);
  } finally {
    saving = false;
    if (!el.connectedView.hidden) {
      el.saveInbox.disabled = !canSave;
      el.saveInbox.textContent = "Save to Inbox";
      el.sectionSelect.disabled = !canSave || !sectionsReady || el.sectionSelect.options.length <= 1;
      if (saved) el.sectionSelect.value = "";
    }
  }
}

async function handleAuthFailure(error) {
  connectedGeneration += 1;
  canSave = false;
  sectionsReady = false;
  apiClient = null;
  await forgetPendingRequest();
  if (pairing) {
    await pairing.handleAuthFailure(error);
  }
  renderPairing(
    pairing?.getState() ?? { status: "idle", origin: ORIGIN, needsRepair: true },
  );
}

function portFromApiUrl(apiUrl) {
  try {
    const parsed = new URL(apiUrl);
    const port = Number(parsed.port);
    return Number.isInteger(port) && port > 0 ? port : null;
  } catch {
    return null;
  }
}

function readPort() {
  const raw = el.port.value.trim();
  const port = Number(raw);
  if (!/^\d+$/.test(raw) || !Number.isInteger(port) || port < 1 || port > 65535) {
    el.pairingError.textContent = "Use a port between 1 and 65535.";
    el.pairingError.hidden = false;
    return null;
  }
  el.pairingError.hidden = true;
  return port;
}

async function connect() {
  const port = readPort();
  if (port === null) return;

  await chrome.storage.local.set({ pairing_port: String(port) });
  await forgetPendingRequest();
  pairBaseUrl = apiUrlForPort(port);
  pairCreatedAt = Date.now();
  pairing = createPairing({
    client: createClient({ baseUrl: pairBaseUrl }),
    store: tokenStore,
    origin: ORIGIN,
    onChange: onPairingChange,
  });
  await pairing.start();
}

async function init() {
  const { pairing_port, [PAIR_REQUEST_KEY]: pendingRequest } =
    await chrome.storage.local.get(["pairing_port", PAIR_REQUEST_KEY]);
  const savedPort = Number(pairing_port);
  if (Number.isInteger(savedPort) && savedPort >= 1 && savedPort <= 65535) {
    el.port.value = String(savedPort);
  }

  const stored = await tokenStore.get();
  if (stored?.token) {
    await forgetPendingRequest();
    pairing = createPairing({
      client: createClient({ baseUrl: stored.apiUrl }),
      store: tokenStore,
      origin: ORIGIN,
      onChange: onPairingChange,
    });
    await pairing.start();
    return;
  }

  if (isFreshPairRequest(pendingRequest)) {
    pairBaseUrl = pendingRequest.apiUrl;
    pairCreatedAt = pendingRequest.createdAt;
    const pendingPort = portFromApiUrl(pendingRequest.apiUrl);
    if (pendingPort) el.port.value = String(pendingPort);
    pairing = createPairing({
      client: createClient({ baseUrl: pendingRequest.apiUrl }),
      store: tokenStore,
      origin: ORIGIN,
      onChange: onPairingChange,
    });
    await pairing.resume(pendingRequest.id);
    return;
  }

  if (pendingRequest) await forgetPendingRequest();
  pairing = createPairing({
    client: createClient({ baseUrl: apiUrlForPort(el.port.value) }),
    store: tokenStore,
    origin: ORIGIN,
    onChange: onPairingChange,
  });
  renderPairing(pairing.getState());
}

el.pairingAction.addEventListener("click", () => {
  void connect();
});

el.saveInbox.addEventListener("click", () => {
  void saveTo("", "");
});

el.sectionSelect.addEventListener("change", () => {
  const id = el.sectionSelect.value;
  if (!id) return;
  const name = el.sectionSelect.options[el.sectionSelect.selectedIndex]?.textContent ?? "";
  void saveTo(id, name);
});

el.retryHealth.addEventListener("click", () => {
  void enterConnected();
});

el.port.addEventListener("keydown", (event) => {
  if (event.key === "Enter") {
    event.preventDefault();
    void connect();
  }
});

void init();
