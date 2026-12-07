import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

import {
  CHANGE_CONNECTION_LABEL,
  PRIMARY_SAVE_LABEL,
  connectedViewState,
  duplicateMessage,
  pairingViewState,
  saveFailureFeedback,
  saveFeedback,
  sectionChoice,
  startupMode,
} from "../ui.js";

const ORIGIN = "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

test("pairing view state hides the port and action while waiting", () => {
  const pending = pairingViewState({ status: "pending", origin: ORIGIN });
  assert.equal(pending.waiting, true);
  assert.equal(pending.showPort, false);
  assert.equal(pending.showAction, false);
  assert.match(pending.copy.detail, new RegExp(ORIGIN));

  const requesting = pairingViewState({ status: "requesting", origin: ORIGIN });
  assert.equal(requesting.progressLabel, "Contacting lestuds…");

});

test("pairing view state offers the next action outside the wait", () => {
  const idle = pairingViewState({ status: "idle", origin: ORIGIN });
  assert.equal(idle.showPort, true);
  assert.equal(idle.showAction, true);
  assert.equal(idle.actionLabel, "Connect");

  const denied = pairingViewState({ status: "denied", origin: ORIGIN });
  assert.equal(denied.actionLabel, "Re-pair");

  const repaired = pairingViewState({ status: "idle", origin: ORIGIN, needsRepair: true });
  assert.equal(repaired.copy.action, "Re-pair");
});

test("startup mode opens a rejected connection in Re-pair", () => {
  assert.deepEqual(startupMode({ storedToken: true, needsRepair: true }), {
    mode: "connected",
    needsRepair: false,
  });
  assert.deepEqual(startupMode({ storedToken: false, needsRepair: true }), {
    mode: "pairing",
    needsRepair: true,
  });
  assert.deepEqual(startupMode({ freshPending: true, needsRepair: true }), {
    mode: "pending",
    needsRepair: false,
  });
  assert.deepEqual(startupMode(), { mode: "pairing", needsRepair: false });
});

test("connected view state reveals a change-connection affordance when unreachable", () => {
  const stored = { apiUrl: "http://127.0.0.1:18765", token: "tok" };

  const healthy = connectedViewState(stored, { healthOk: true });
  assert.equal(healthy.connectionUrl, "127.0.0.1:18765");
  assert.equal(healthy.showChangeConnection, false);

  const unreachable = connectedViewState(stored, { healthOk: false });
  assert.equal(unreachable.showChangeConnection, true);
  assert.equal(unreachable.changeConnectionLabel, CHANGE_CONNECTION_LABEL);
  assert.match(unreachable.changeConnectionLabel, /Change connection/);
});

test("duplicate feedback names the existing id and documents no deep link", () => {
  const duplicate = duplicateMessage("existing-id");
  assert.equal(duplicate.id, "existing-id");
  assert.match(duplicate.text, /already in lestuds/);
  assert.match(duplicate.note, /No deep link/);
});

test("section dropdown choice ignores the placeholder and returns id/name", () => {
  const options = [
    { value: "", textContent: "File into section…" },
    { value: "sec-1", textContent: "AI fundamentals" },
  ];

  assert.equal(sectionChoice(options, 0), null);
  assert.deepEqual(sectionChoice(options, 1), { id: "sec-1", name: "AI fundamentals" });
  assert.equal(sectionChoice(options, 9), null);
  assert.equal(sectionChoice(undefined, 0), null);
});

test("save feedback is neutral and section-aware", () => {
  assert.equal(PRIMARY_SAVE_LABEL, "Save page");

  assert.deepEqual(saveFeedback({ kind: "created" }), {
    text: "Saved",
    isError: false,
    duplicateId: null,
  });
  assert.deepEqual(saveFeedback({ kind: "created" }, { sectionName: "AI fundamentals" }), {
    text: "Saved to AI fundamentals",
    isError: false,
    duplicateId: null,
  });
  assert.deepEqual(saveFeedback({ kind: "duplicate", existingItemId: "id-1" }), {
    text: "This page is already in lestuds.",
    isError: false,
    duplicateId: "id-1",
    note: "No deep link yet; use the id to find it in lestuds.",
  });
});

test("save failures keep actionable copy", () => {
  assert.deepEqual(saveFailureFeedback({ code: "unavailable", message: "offline" }), {
    text: "lestuds isn't running. Start it and try again.",
    isError: true,
  });
});

test("popup catches client construction failures into the Re-pair view", () => {
  const popup = readFileSync(new URL("../popup.js", import.meta.url), "utf8");
  assert.match(popup, /createClientResult/);
  assert.doesNotMatch(
    popup,
    /\bcreateClient\(/,
    "the popup must not call the throwing constructor directly",
  );
  assert.match(popup, /needsRepair: true/, "a failed client opens Re-pair");
});

test("disabled select styling is present", () => {
  const css = readFileSync(new URL("../popup.css", import.meta.url), "utf8");
  assert.match(css, /select:disabled\s*\{/);
  assert.match(css, /select:disabled[^{]*\{[^}]*not-allowed/s);
});

test("pending shows the time left to approve", () => {
  const view = pairingViewState({ status: "pending", origin: ORIGIN }, { remainingMs: 91_200 });
  assert.equal(view.progressLabel, "Approve in lestuds · 1:32 left");
  const unknown = pairingViewState({ status: "pending", origin: ORIGIN });
  assert.equal(unknown.progressLabel, "Approve the request in lestuds…");
});

test("the connected card is the one indicator and turns off when the app is unreachable", () => {
  const ok = connectedViewState({ apiUrl: "http://127.0.0.1:8765" }, { healthOk: true });
  assert.equal(ok.connectionLabel, "Connected");
  assert.equal(ok.connectionDot, "on");
  assert.equal(ok.connectionUrl, "127.0.0.1:8765");
  const down = connectedViewState({ apiUrl: "http://127.0.0.1:8765" }, { healthOk: false });
  assert.equal(down.connectionLabel, "Can't reach lestuds");
  assert.equal(down.connectionDot, "off");
  assert.equal(down.showChangeConnection, true);
  assert.doesNotMatch(ok.subtitle + down.subtitle, /local/i);
});
