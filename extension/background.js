//! MV3 service worker: shortcut, context menu, popup saves and the action badge.
//!
//! The token and paired `api_url` live only in `chrome.storage.local`. Saving a
//! page collects metadata through the injected content script; no article text is
//! read, sent or stored by the extension.

import { createClient } from "./api.js";
import { badgeForResult, buildCapturePayload, isSavableUrl } from "./capture.js";

const MENU_ID = "lestuds-save-link";
const BADGE_CLEAR_MS = 2500;

chrome.runtime.onInstalled.addListener(() => {
  chrome.contextMenus.create(
    {
      id: MENU_ID,
      title: "Save link to lestuds",
      contexts: ["link"],
    },
    () => {
      // Re-installing or reloading may race an existing menu id; ignore that error.
      void chrome.runtime.lastError;
    },
  );
});

chrome.commands.onCommand.addListener((command) => {
  if (command === "save-page") {
    void saveActiveTab();
  }
});

chrome.contextMenus.onClicked.addListener((info) => {
  if (info.menuItemId !== MENU_ID || !info.linkUrl) return;
  void savePayload({ url: info.linkUrl });
});

chrome.runtime.onMessage.addListener((message, _sender, sendResponse) => {
  if (message?.type !== "lestuds:save") return false;
  void saveRequested(message)
    .then(sendResponse)
    .catch((error) => {
      sendResponse({
        ok: false,
        status: 0,
        code: "error",
        message: typeof error?.message === "string" ? error.message : "could not save this page",
      });
    });
  return true;
});

async function storedAuth() {
  const { token, api_url } = await chrome.storage.local.get(["token", "api_url"]);
  if (!token || !api_url) return null;
  return { token, apiUrl: api_url };
}

async function flashBadge(result) {
  const text = badgeForResult(result);
  try {
    await chrome.action.setBadgeBackgroundColor({
      color: text === "✓" ? "#2e7d32" : "#b3261e",
    });
    await chrome.action.setBadgeText({ text });
    setTimeout(() => {
      void chrome.action.setBadgeText({ text: "" });
    }, BADGE_CLEAR_MS);
  } catch {
    // The action badge is feedback only; a save must not fail because of it.
  }
}

async function activeTab() {
  const tabs = await chrome.tabs.query({ active: true, lastFocusedWindow: true });
  return tabs[0] ?? null;
}

async function saveActiveTab(sectionId = "") {
  const tab = await activeTab();
  return saveTab(tab, sectionId);
}

async function saveRequested(message) {
  const tab = Number.isInteger(message.tabId)
    ? await chrome.tabs.get(message.tabId)
    : await activeTab();
  return saveTab(tab, typeof message.sectionId === "string" ? message.sectionId : "");
}

async function saveTab(tab, sectionId) {
  if (!isSavableUrl(tab?.url)) {
    const result = {
      ok: false,
      status: 0,
      code: "unsupported_page",
      message: "This page can't be saved.",
    };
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

  const metadata = await metadataForTab(tab);
  const payload = buildCapturePayload(metadata, { sectionId });
  return savePayload(payload);
}

async function metadataForTab(tab) {
  const fallback = {
    url: tab?.url ?? "",
    title: tab?.title ?? "",
    site: "",
  };
  if (!Number.isInteger(tab?.id) || !isSavableUrl(tab.url)) return fallback;

  try {
    await chrome.scripting.executeScript({
      target: { tabId: tab.id },
      files: ["content.js"],
    });
    const response = await chrome.tabs.sendMessage(tab.id, {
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

async function savePayload(payload) {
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

  const client = createClient({ baseUrl: auth.apiUrl, token: auth.token });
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
            status: 201,
          };
    await flashBadge(result);
    return result;
  } catch (error) {
    if (error?.status === 401 || error?.status === 403) {
      await chrome.storage.local.remove(["token", "api_url"]);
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
