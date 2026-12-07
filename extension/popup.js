//! Popup controller: pairing, health, sections and save feedback.

import { apiUrlForPort, createClientResult } from "./api.js";
import {
  isSavableUrl,
  saveErrorMessage,
  sectionOptions,
} from "./capture.js";
import { createPairing } from "./pairing.js";
import {
  PAIR_REQUEST_KEY,
  createTokenStore,
  pairingRemainingMs,
} from "./pairing_watch.js";
import { createUndo } from "./undo.js";
import {
  PRIMARY_SAVE_LABEL,
  SAVING_LABEL,
  connectedViewState,
  duplicateMessage,
  pairingViewState,
  saveFailureFeedback,
  saveFeedback,
  sectionChoice,
  startupMode,
} from "./ui.js";

const ORIGIN = chrome.runtime.getURL("").replace(/\/$/, "");
const tokenStore = createTokenStore(chrome.storage.local);

const el = {
  subtitle: document.getElementById("subtitle"),
  connectionDot: document.getElementById("connection-dot"),
  connectionLabel: document.getElementById("connection-label"),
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
  duplicateNote: document.getElementById("duplicate-note"),
  undoRow: document.getElementById("undo-row"),
  undoButton: document.getElementById("undo-button"),
  undoHint: document.getElementById("undo-hint"),
  undoBar: document.getElementById("undo-bar"),
  retryHealth: document.getElementById("retry-health"),
  changeConnection: document.getElementById("change-connection"),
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

/** The connected card's indicator: its dot and its label say the same thing. */
function setConnection(view) {
  el.connectionDot.className = "dot";
  if (view.connectionDot === "on") el.connectionDot.classList.add("on");
  el.connectionLabel.textContent = view.connectionLabel;
}

function resetSections() {
  sectionsReady = false;
  el.sectionSelect.replaceChildren(new Option("File into section…", ""));
  el.sectionSelect.disabled = true;
}

let countdownTimer = null;

function pairingRemaining(state) {
  if (state.status !== "pending" || !pairCreatedAt) return null;
  return pairingRemainingMs(
    { id: state.requestId ?? "", apiUrl: pairBaseUrl, createdAt: pairCreatedAt },
    Date.now(),
  );
}

/** Re-render the pending label every second while a request is waiting. */
function syncCountdown(state) {
  const waiting = state.status === "pending" && pairCreatedAt;
  if (waiting && countdownTimer === null) {
    countdownTimer = setInterval(() => {
      const current = pairing?.getState();
      if (current?.status === "pending") renderPairing(current);
    }, 1000);
  } else if (!waiting && countdownTimer !== null) {
    clearInterval(countdownTimer);
    countdownTimer = null;
  }
}

function renderPairing(state) {
  setView("pairing");
  syncCountdown(state);
  const view = pairingViewState(state, { remainingMs: pairingRemaining(state) });
  el.pairingTitle.textContent = view.copy.title;
  el.pairingDetail.textContent = view.copy.detail;
  el.pairingError.hidden = true;

  el.pairingProgress.hidden = !view.waiting;
  if (view.waiting) el.progressLabel.textContent = view.progressLabel;

  el.portRow.hidden = !view.showPort;
  el.pairingAction.hidden = !view.showAction;
  if (view.showAction) el.pairingAction.textContent = view.actionLabel;

  el.subtitle.textContent = view.subtitle;
}

function renderConnected(stored) {
  const view = connectedViewState(stored, { healthOk: true });
  setView("connected");
  setConnection(view);
  el.subtitle.textContent = view.subtitle;
  el.connectionUrl.textContent = view.connectionUrl;
  el.saveMessage.hidden = true;
  el.duplicateRow.hidden = true;
  el.existingId.textContent = "";
  el.duplicateNote.hidden = true;
  el.duplicateNote.textContent = "";
  el.retryHealth.hidden = true;
  el.changeConnection.hidden = !view.showChangeConnection;
  el.changeConnection.textContent = view.changeConnectionLabel;
  canSave = false;
  el.saveInbox.disabled = true;
  el.saveInbox.textContent = PRIMARY_SAVE_LABEL;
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
      pairingRemainingMs(request, Date.now()) > 0,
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

  const connection = createClientResult({ baseUrl: stored.apiUrl, token: stored.token });
  if (!connection.client) {
    await handleAuthFailure(
      connection.error ?? {
        status: 0,
        code: "invalid_base_url",
        message: "the saved lestuds URL is invalid",
      },
    );
    return;
  }
  apiClient = connection.client;
  renderConnected(stored);

  const health = await apiClient.health();
  if (generation !== connectedGeneration) return;
  if (!health.ok) {
    const view = connectedViewState(stored, { healthOk: false });
    el.subtitle.textContent = view.subtitle;
    setConnection(view);
    el.changeConnection.hidden = !view.showChangeConnection;
    el.changeConnection.textContent = view.changeConnectionLabel;
    showMessage(
      "lestuds isn't running. Start the desktop app, then retry or change the connection.",
      true,
    );
    el.retryHealth.hidden = false;
    return;
  }

  el.changeConnection.hidden = true;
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

const undo = createUndo({
  timers: {
    setTimeout: (callback, ms) => globalThis.setTimeout(callback, ms),
    clearTimeout: (handle) => globalThis.clearTimeout(handle),
  },
  getClient: () => apiClient,
  onAuthFailure: (error) => handleAuthFailure(error),
  view: {
    show(ms) {
      el.undoButton.disabled = false;
      el.undoRow.hidden = false;
      el.undoHint.textContent = `Available for ${Math.round(ms / 1000)} seconds`;
      el.undoBar.style.setProperty("--undo-ms", `${ms}ms`);
      el.undoBar.classList.remove("running");
      void el.undoBar.offsetWidth; // restart the drain animation
      el.undoBar.classList.add("running");
    },
    hide() {
      el.undoRow.hidden = true;
      el.undoBar.classList.remove("running");
    },
    setBusy(busy) {
      el.undoButton.disabled = busy;
    },
    message: (text, isError) => showMessage(text, isError),
  },
});
el.undoButton.addEventListener("click", () => void undo.run());

function showMessage(text, isError = false) {
  el.saveMessage.hidden = false;
  el.saveMessage.classList.toggle("error-text", Boolean(isError));
  el.messageText.textContent = text;
  el.duplicateRow.hidden = true;
  el.existingId.textContent = "";
  el.duplicateNote.hidden = true;
  el.duplicateNote.textContent = "";
}

function showDuplicate(existingItemId) {
  const duplicate = duplicateMessage(existingItemId);
  el.saveMessage.hidden = false;
  el.saveMessage.classList.remove("error-text");
  el.messageText.textContent = duplicate.text;
  el.duplicateRow.hidden = false;
  el.existingId.textContent = duplicate.id;
  el.duplicateNote.hidden = false;
  el.duplicateNote.textContent = duplicate.note;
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
  undo.dismiss();
  let saved = false;
  el.saveInbox.disabled = true;
  el.sectionSelect.disabled = true;
  el.saveInbox.textContent = SAVING_LABEL;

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
        const feedback = saveFeedback(result, {
          sectionName: sectionId ? sectionName : "",
        });
        showMessage(feedback.text, feedback.isError);
        undo.offer(result);
      }
    } else if (result.code === "unauthorized" || result.code === "unpaired") {
      await handleAuthFailure({
        status: result.status || 401,
        code: "unauthorized",
        message: result.message,
      });
    } else {
      showMessage(saveFailureFeedback(result).text, true);
    }
  } catch (error) {
    showMessage(saveFailureFeedback(error).text, true);
  } finally {
    saving = false;
    if (!el.connectedView.hidden) {
      el.saveInbox.disabled = !canSave;
      el.saveInbox.textContent = PRIMARY_SAVE_LABEL;
      el.sectionSelect.disabled = !canSave || !sectionsReady || el.sectionSelect.options.length <= 1;
      if (saved) el.sectionSelect.value = "";
    }
  }
}

async function handleAuthFailure(error) {
  undo.dismiss();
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
  const connection = createClientResult({ baseUrl: pairBaseUrl });
  if (!connection.client) {
    await tokenStore.clear();
    renderPairing({ status: "idle", origin: ORIGIN, needsRepair: true });
    return;
  }
  pairing = createPairing({
    client: connection.client,
    store: tokenStore,
    origin: ORIGIN,
    onChange: onPairingChange,
  });
  await pairing.start();
}

/** Build a pairing controller, or `null` when the stored URL cannot form a client. */
function pairingFor(baseUrl) {
  const connection = createClientResult({ baseUrl });
  if (!connection.client) return null;
  return createPairing({
    client: connection.client,
    store: tokenStore,
    origin: ORIGIN,
    onChange: onPairingChange,
  });
}

async function init() {
  const {
    pairing_port,
    [PAIR_REQUEST_KEY]: pendingRequest,
    needs_repair: needsRepair,
  } = await chrome.storage.local.get(["pairing_port", PAIR_REQUEST_KEY, "needs_repair"]);
  const savedPort = Number(pairing_port);
  if (Number.isInteger(savedPort) && savedPort >= 1 && savedPort <= 65535) {
    el.port.value = String(savedPort);
  }

  const stored = await tokenStore.get();
  const mode = startupMode({
    storedToken: Boolean(stored?.token),
    freshPending: isFreshPairRequest(pendingRequest),
    needsRepair: Boolean(needsRepair),
  });

  if (mode.mode === "connected") {
    await forgetPendingRequest();
    await chrome.storage.local.remove("needs_repair");
    pairing = pairingFor(stored.apiUrl);
    if (!pairing) {
      // A stored URL that cannot form a client is a rejected connection: clear
      // the token and open the Re-pair prompt instead of throwing during init.
      await tokenStore.clear();
      renderPairing({ status: "idle", origin: ORIGIN, needsRepair: true });
      return;
    }
    await pairing.start();
    return;
  }

  if (mode.mode === "pending") {
    pairBaseUrl = pendingRequest.apiUrl;
    pairCreatedAt = pendingRequest.createdAt;
    const pendingPort = portFromApiUrl(pendingRequest.apiUrl);
    if (pendingPort) el.port.value = String(pendingPort);
    pairing = pairingFor(pendingRequest.apiUrl);
    if (!pairing) {
      await forgetPendingRequest();
      renderPairing({ status: "idle", origin: ORIGIN, needsRepair: true });
      return;
    }
    await pairing.resume(pendingRequest.id);
    return;
  }

  if (pendingRequest) await forgetPendingRequest();
  pairing = pairingFor(apiUrlForPort(el.port.value));
  if (!pairing) {
    renderPairing({ status: "idle", origin: ORIGIN, needsRepair: true });
    return;
  }
  renderPairing({ ...pairing.getState(), needsRepair: mode.needsRepair });
}

async function beginChangeConnection() {
  await handleAuthFailure({
    status: 0,
    code: "manual_repair",
    message: "Change the connection and pair again.",
  });
}

el.pairingAction.addEventListener("click", () => {
  void connect();
});

el.saveInbox.addEventListener("click", () => {
  void saveTo("", "");
});

el.sectionSelect.addEventListener("change", () => {
  const choice = sectionChoice(el.sectionSelect.options, el.sectionSelect.selectedIndex);
  if (!choice) return;
  void saveTo(choice.id, choice.name);
});

el.retryHealth.addEventListener("click", () => {
  void enterConnected();
});

el.changeConnection.addEventListener("click", () => {
  void beginChangeConnection();
});

el.port.addEventListener("keydown", (event) => {
  if (event.key === "Enter") {
    event.preventDefault();
    void connect();
  }
});

void init();
