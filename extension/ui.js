//! Pure popup view decisions.
//!
//! The popup owns DOM nodes; this module decides which view, label, message and
//! action the nodes should show. Keeping these rules pure makes the interaction
//! states testable without a browser.

import { describeSaveResult, saveErrorMessage } from "./capture.js";
import { pairingCopy } from "./pairing.js";
import { formatCountdown } from "./pairing_watch.js";

/** Neutral primary action; the server decides the lane when none is selected. */
export const PRIMARY_SAVE_LABEL = "Save page";
export const SAVING_LABEL = "Saving…";
export const CHANGE_CONNECTION_LABEL = "Change connection / Re-pair";
export const DUPLICATE_NOTE = "No deep link yet; use the id to find it in lestuds.";

/** Decide the first view when the popup opens. */
export function startupMode({ storedToken = false, freshPending = false, needsRepair = false } = {}) {
  if (storedToken) return { mode: "connected", needsRepair: false };
  if (freshPending) return { mode: "pending", needsRepair: false };
  return { mode: "pairing", needsRepair: Boolean(needsRepair) };
}

/**
 * Decide the pairing view from the state machine status.
 *
 * `remainingMs`, when known, turns the pending label into a countdown.
 */
export function pairingViewState(state = {}, { remainingMs = null } = {}) {
  const copy = pairingCopy(state);
  const waiting = state.status === "requesting" || state.status === "pending";
  return {
    copy,
    waiting,
    progressLabel:
      state.status === "requesting"
        ? "Contacting lestuds…"
        : state.status === "pending"
          ? Number.isFinite(remainingMs)
            ? `Approve in lestuds · ${formatCountdown(remainingMs)} left`
            : "Approve the request in lestuds…"
          : "",
    showPort: !waiting,
    showAction: !waiting && Boolean(copy.action),
    actionLabel: copy.action ?? "",
    subtitle:
      state.status === "pending"
        ? "Waiting for approval"
        : state.status === "requesting"
          ? "Connecting…"
          : "Save pages to read later",
  };
}

/** Decide the connected view, including recovery when health is unavailable. */
export function connectedViewState(stored = {}, { healthOk = true } = {}) {
  return {
    connectionUrl: String(stored.apiUrl ?? "").replace(/^https?:\/\//, ""),
    subtitle: "Save pages to read later",
    // The card's dot and label are the one connection indicator.
    connectionLabel: healthOk ? "Connected" : "Can't reach lestuds",
    connectionDot: healthOk ? "on" : "off",
    showChangeConnection: !healthOk,
    changeConnectionLabel: CHANGE_CONNECTION_LABEL,
  };
}

/** Duplicate feedback. There is no deep link yet, so the id is the durable handle. */
export function duplicateMessage(existingItemId) {
  return {
    text: "This page is already in lestuds.",
    label: "Existing item",
    id: existingItemId || "unknown id",
    note: DUPLICATE_NOTE,
  };
}

/** Resolve the selected dropdown option; the empty placeholder is not a section. */
export function sectionChoice(options, selectedIndex) {
  const option = options?.[selectedIndex] ?? null;
  if (!option) return null;
  const id = option.value ?? "";
  if (!id) return null;
  return { id, name: option.textContent ?? option.label ?? "" };
}

/** Copy for a successful capture or duplicate. */
export function saveFeedback(result, { sectionName = "" } = {}) {
  if (result?.kind === "duplicate") {
    const duplicate = duplicateMessage(result.existingItemId);
    return {
      text: duplicate.text,
      isError: false,
      duplicateId: duplicate.id,
      note: duplicate.note,
    };
  }
  return {
    text: describeSaveResult({ kind: "created", sectionName }),
    isError: false,
    duplicateId: null,
  };
}

/** Copy for a failed save. */
export function saveFailureFeedback(error) {
  return { text: saveErrorMessage(error), isError: true };
}
