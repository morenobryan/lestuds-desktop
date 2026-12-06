//! MV3 service worker: shortcut, context menu, popup saves, the action badge and
//! the pairing watcher that keeps polling after Chrome closes the popup.
//!
//! The token and paired `api_url` live only in `chrome.storage.local`. Saving a
//! page collects metadata through the injected content script; no article text is
//! read, sent or stored by the extension.
//!
//! The handlers are created inside [`createBackground`] so Node tests can drive
//! them with a fake `chrome` object and an injected `fetch`.

import { createClient } from "./api.js";
import { badgeForResult, buildCapturePayload, isSavableUrl } from "./capture.js";
import { PAIR_REQUEST_KEY, createPairingWatch } from "./pairing_watch.js";

export const MENU_ID = "lestuds-save-link";
export const BADGE_CLEAR_MS = 2500;
export const NEEDS_REPAIR_KEY = "needs_repair";

const DEFAULT_TIMERS = {
  setTimeout: (callback, milliseconds) => globalThis.setTimeout(callback, milliseconds),
  clearTimeout: (handle) => globalThis.clearTimeout(handle),
};

/** Only the extension's own popup may ask the background to save a tab. */
export function isPopupSender(sender, runtimeId, popupUrl) {
  if (!sender || sender.id !== runtimeId || typeof sender.url !== "string") return false;
  return (
    sender.url === popupUrl ||
    sender.url.startsWith(`${popupUrl}?`) ||
    sender.url.startsWith(`${popupUrl}#`)
  );
}

/**
 * Build the background handlers around an injected `chrome` surface.
 *
 * @param {object} options
 * @param {object} options.chromeApi the real `chrome` or a test double
 * @param {typeof fetch} [options.fetchImpl] injectable fetch
 * @param {{setTimeout: Function, clearTimeout: Function}} [options.timers]
 */
export function createBackground({
  chromeApi,
  fetchImpl = globalThis.fetch,
  timers = DEFAULT_TIMERS,
  clientFactory = createClient,
} = {}) {
  if (!chromeApi?.runtime?.id) {
    throw new TypeError("createBackground needs a chrome runtime");
  }

  const runtimeId = chromeApi.runtime.id;
  const popupUrl = chromeApi.runtime.getURL("popup.html");
  let badgeTimer = null;
  let badgeGeneration = 0;
  const pairingWatch = createPairingWatch({ chromeApi, fetchImpl, timers });

  async function storedAuth() {
    const { token, api_url } = await chromeApi.storage.local.get(["token", "api_url"]);
    if (!token || !api_url) return null;
    return { token, apiUrl: api_url };
  }

  async function markNeedsRepair() {
    await chromeApi.storage.local.remove(["token", "api_url"]);
    await chromeApi.storage.local.set({ [NEEDS_REPAIR_KEY]: true });
  }

  async function flashBadge(result) {
    const text = badgeForResult(result);
    const generation = ++badgeGeneration;
    if (badgeTimer !== null) {
      timers.clearTimeout(badgeTimer);
      badgeTimer = null;
    }
    try {
      const color = text === "✓" ? "#2e7d32" : text === "•" ? "#5f6368" : "#b3261e";
      await chromeApi.action.setBadgeBackgroundColor({ color });
      await chromeApi.action.setBadgeText({ text });
      badgeTimer = timers.setTimeout(() => {
        if (generation !== badgeGeneration) return;
        badgeTimer = null;
        void chromeApi.action.setBadgeText({ text: "" });
      }, BADGE_CLEAR_MS);
    } catch {
      // The action badge is feedback only; a save must not fail because of it.
    }
  }

  async function activeTab() {
    const tabs = await chromeApi.tabs.query({ active: true, lastFocusedWindow: true });
    return tabs[0] ?? null;
  }

  async function metadataForTab(tab) {
    const fallback = {
      url: tab?.url ?? "",
      title: tab?.title ?? "",
      site: "",
    };
    if (!Number.isInteger(tab?.id) || !isSavableUrl(tab.url)) return fallback;

    try {
      await chromeApi.scripting.executeScript({
        target: { tabId: tab.id },
        files: ["content.js"],
      });
      const response = await chromeApi.tabs.sendMessage(tab.id, {
        type: "lestuds:collect-metadata",
      });
      if (response?.metadata) {
        return {
          ...response.metadata,
          url: tab.url,
          title: response.metadata.title || tab.title || "",
        };
      }
    } catch {
      // Restricted pages, navigations and races fall back to the tab's own fields.
    }
    return fallback;
  }

  function unsupportedPage() {
    return {
      ok: false,
      status: 0,
      code: "unsupported_page",
      message: "This page can't be saved. Open an http or https page and try again.",
    };
  }

  function unsupportedLink() {
    return {
      ok: false,
      status: 0,
      code: "unsupported_page",
      message: "This link can't be saved. Only http and https links work.",
    };
  }

  async function savePayload(payload) {
    if (!isSavableUrl(payload?.url)) {
      const result = unsupportedLink();
      await flashBadge(result);
      return result;
    }

    const auth = await storedAuth();
    if (!auth) {
      const result = {
        ok: false,
        status: 0,
        code: "unpaired",
        message: "Connect the extension in the lestuds popup.",
      };
      await flashBadge(result);
      return result;
    }

    const client = clientFactory({
      baseUrl: auth.apiUrl,
      token: auth.token,
      fetchImpl,
    });
    try {
      const saved = await client.save(payload);
      const result =
        saved.kind === "duplicate"
          ? {
              ok: true,
              kind: "duplicate",
              existingItemId: saved.existingItemId,
              status: 409,
            }
          : {
              ok: true,
              kind: "created",
              item: saved.item,
              // A missing status must not offer Undo: only an observed 201 does.
              status: Number.isInteger(saved.status) ? saved.status : 0,
            };
      await flashBadge(result);
      return result;
    } catch (error) {
      if (error?.status === 401 || error?.status === 403) {
        await markNeedsRepair();
        const result = {
          ok: false,
          status: error.status,
          code: "unauthorized",
          message: "lestuds rejected this connection. Re-pair the extension.",
        };
        await flashBadge(result);
        return result;
      }
      const result = {
        ok: false,
        status: Number.isInteger(error?.status) ? error.status : 0,
        code: typeof error?.code === "string" ? error.code : "error",
        message:
          typeof error?.message === "string" ? error.message : "Could not save this page.",
      };
      await flashBadge(result);
      return result;
    }
  }

  async function saveTab(tab, sectionId) {
    if (!isSavableUrl(tab?.url)) {
      const result = unsupportedPage();
      await flashBadge(result);
      return result;
    }

    const metadata = await metadataForTab(tab);
    const payload = buildCapturePayload(metadata, { sectionId });
    return savePayload(payload);
  }

  async function saveActiveTab(sectionId = "") {
    const tab = await activeTab();
    return saveTab(tab, sectionId);
  }

  async function handleMessage(message, sender) {
    if (message?.type !== "lestuds:save") return undefined;
    if (!isPopupSender(sender, runtimeId, popupUrl)) {
      const result = {
        ok: false,
        status: 0,
        code: "forbidden_sender",
        message: "Only the lestuds popup can request a save.",
      };
      await flashBadge(result);
      return result;
    }

    const tab = Number.isInteger(message.tabId)
      ? await chromeApi.tabs.get(message.tabId)
      : await activeTab();
    return saveTab(tab, typeof message.sectionId === "string" ? message.sectionId : "");
  }

  async function handleContextMenu(info) {
    if (info?.menuItemId !== MENU_ID) return undefined;
    if (!info.linkUrl) {
      const result = unsupportedLink();
      await flashBadge(result);
      return result;
    }
    return savePayload({ url: info.linkUrl });
  }

  async function handleCommand(command) {
    if (command !== "save-page") return undefined;
    // Check auth before injecting the content script: an unpaired shortcut must
    // not script the current page or race a pairing prompt.
    const auth = await storedAuth();
    if (!auth) {
      const result = {
        ok: false,
        status: 0,
        code: "unpaired",
        message: "Connect the extension in the lestuds popup.",
      };
      await flashBadge(result);
      return result;
    }
    return saveActiveTab();
  }

  function install() {
    chromeApi.runtime.onInstalled.addListener(() => {
      chromeApi.contextMenus.create(
        {
          id: MENU_ID,
          title: "Save link to lestuds",
          contexts: ["link"],
        },
        () => {
          // Re-installing or reloading may race an existing menu id; ignore that error.
          void chromeApi.runtime.lastError;
        },
      );
    });

    // The popup stores the pending request; a stored request (including one that
    // survived a service-worker restart) is polled here until it resolves.
    chromeApi.storage.onChanged.addListener((changes, area) => {
      if (area === "local" && PAIR_REQUEST_KEY in changes) void pairingWatch.check();
    });
    void pairingWatch.check();

    chromeApi.commands.onCommand.addListener((command) => {
      void handleCommand(command);
    });

    chromeApi.contextMenus.onClicked.addListener((info) => {
      void handleContextMenu(info);
    });

    chromeApi.runtime.onMessage.addListener((message, sender, sendResponse) => {
      if (message?.type !== "lestuds:save") return false;
      void handleMessage(message, sender)
        .then(sendResponse)
        .catch((error) => {
          sendResponse({
            ok: false,
            status: 0,
            code: "error",
            message:
              typeof error?.message === "string" ? error.message : "could not save this page",
          });
        });
      return true;
    });
  }

  return {
    install,
    savePayload,
    saveTab,
    saveActiveTab,
    handleMessage,
    handleContextMenu,
    handleCommand,
    flashBadge,
    isPopupSender: (sender) => isPopupSender(sender, runtimeId, popupUrl),
  };
}

if (typeof chrome !== "undefined" && chrome?.runtime?.id) {
  createBackground({ chromeApi: chrome }).install();
}
