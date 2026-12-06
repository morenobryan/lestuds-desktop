//! Popup Undo after a save that created an item.
//!
//! The controller is DOM-free: the popup supplies a small `view` and the client,
//! tests supply fakes. Undo is offered only when the capture returned HTTP 201
//! (the item was newly created); a matched or duplicate item is never removed.

import { saveErrorMessage } from "./capture.js";

/** How long the Undo button stays after a save. */
export const UNDO_WINDOW_MS = 10_000;
export const UNDO_LABEL = "Undo";
export const UNDONE_MESSAGE = "Removed. Nothing was saved.";
export const UNDO_REFUSED_MESSAGE = "Couldn't undo: it was already changed";

/** True only for a save result that created a new item. */
export function offersUndo(result) {
  return Boolean(
    result?.ok &&
      result.kind === "created" &&
      result.status === 201 &&
      typeof result.item?.id === "string" &&
      result.item.id !== "",
  );
}

/**
 * @param {object} options
 * @param {{setTimeout: Function, clearTimeout: Function}} options.timers
 * @param {{show(ms: number): void, hide(): void, setBusy(b: boolean): void,
 *   message(text: string, isError: boolean): void}} options.view
 * @param {() => ({undoCapture(id: string): Promise<unknown>} | null)} options.getClient
 * @param {(error: unknown) => Promise<void>} [options.onAuthFailure]
 */
export function createUndo({
  timers,
  view,
  getClient,
  onAuthFailure = async () => {},
  windowMs = UNDO_WINDOW_MS,
}) {
  let itemId = null;
  let timer = null;
  let busy = false;
  // Bumped whenever the offer changes (a new offer, or a dismissal). A request
  // started under an older value is stale: it must not touch the newer offer.
  let generation = 0;

  function clearTimer() {
    if (timer !== null) {
      timers.clearTimeout(timer);
      timer = null;
    }
  }

  function dismiss() {
    clearTimer();
    generation += 1;
    busy = false;
    if (itemId !== null) view.hide();
    itemId = null;
  }

  function offer(result) {
    dismiss();
    if (!offersUndo(result)) return false;
    itemId = result.item.id;
    view.show(windowMs);
    timer = timers.setTimeout(() => {
      timer = null;
      // A request already in flight settles the button itself.
      if (busy) return;
      dismiss();
    }, windowMs);
    return true;
  }

  async function run() {
    if (busy || itemId === null) return;
    const client = getClient();
    if (!client) return;
    const id = itemId;
    const mine = generation;
    const current = () => mine === generation;
    busy = true;
    clearTimer();
    view.setBusy(true);
    try {
      await client.undoCapture(id);
      // The user saved again (or the offer went away) while this was in flight:
      // the newer offer and message are not this request's to overwrite.
      if (!current()) return;
      dismiss();
      view.message(UNDONE_MESSAGE, false);
    } catch (error) {
      const authFailure = error?.status === 401 || error?.status === 403;
      if (!current()) {
        // A stale request owns neither the offer nor the message, but a rejected
        // token is a fact about the pairing, not about this offer: still prompt
        // the user to re-pair. (A stale success needs nothing: the item is gone
        // and the newer offer is for a different item.)
        if (authFailure) await onAuthFailure(error);
        return;
      }
      dismiss();
      if (authFailure) {
        await onAuthFailure(error);
      } else if (error?.code === "undo_unavailable") {
        view.message(UNDO_REFUSED_MESSAGE, true);
      } else {
        view.message(saveErrorMessage(error), true);
      }
    } finally {
      if (current()) busy = false;
    }
  }

  return { offer, dismiss, run };
}
