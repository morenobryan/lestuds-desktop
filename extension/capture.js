//! Pure capture helpers shared by the popup and the background service worker.
//!
//! These functions never touch `chrome.*` and never read page text. Metadata is
//! limited to the canonical URL, title, byline/site and a video duration.

const MEDIA = new Set(["article", "paper", "video", "book", "project", "course", "podcast"]);

/** Whether a tab URL is a normal page the extension may capture. */
export function isSavableUrl(url) {
  if (typeof url !== "string" || url.trim() === "") return false;
  try {
    const parsed = new URL(url);
    return parsed.protocol === "http:" || parsed.protocol === "https:";
  } catch {
    return false;
  }
}

function clean(value) {
  return typeof value === "string" ? value.trim() : "";
}

/**
 * Build the `POST /api/v1/items` payload from content-script metadata.
 *
 * `sectionId` is only present for an explicit lane choice; omitting it lets the
 * server apply its auto-file default or fall back to the inbox.
 */
export function buildCapturePayload(metadata = {}, { sectionId = "" } = {}) {
  const canonical = clean(metadata.canonicalUrl);
  const url = isSavableUrl(canonical) ? canonical : clean(metadata.url);
  const payload = { url };

  const title = clean(metadata.title);
  if (title) payload.title = title;

  const byline = clean(metadata.byline);
  if (byline) payload.byline = byline;

  const site = clean(metadata.site);
  if (site) payload.site = site;

  const duration = Number(metadata.durationSeconds);
  const hasDuration = Number.isFinite(duration) && duration > 0;
  const medium = clean(metadata.medium);
  payload.medium = MEDIA.has(medium) ? medium : hasDuration ? "video" : "article";
  if (hasDuration) {
    payload.total_minutes = Math.max(1, Math.ceil(duration / 60));
  }

  if (sectionId) payload.section_id = sectionId;
  return payload;
}

/** Reduce `GET /api/v1/sections` to the popup dropdown options. */
export function sectionOptions(sections) {
  if (!Array.isArray(sections)) return [];
  return sections
    .filter((section) => section && typeof section.id === "string" && typeof section.name === "string")
    .map((section) => ({ id: section.id, name: section.name }));
}

/** Copy for a capture result; a duplicate always names the existing item. */
export function describeSaveResult(result) {
  if (result?.kind === "duplicate") {
    const id = result.existingItemId || "an existing item";
    return `Already in lestuds · ${id}`;
  }
  if (result?.kind === "created") {
    return result.sectionName ? `Saved to ${result.sectionName}` : "Saved";
  }
  return "Saved";
}

/**
 * The action badge: a check for a new capture, a neutral dot for a duplicate,
 * and the attention mark only for a real failure.
 */
export function badgeForResult(result) {
  if (result?.ok === false) return "!";
  if (result?.kind === "duplicate") return "•";
  if (result?.kind === "created") return "✓";
  return "!";
}

/** Short, actionable copy for a failed save. */
export function saveErrorMessage(error) {
  const code = error?.code;
  if (code === "unauthorized" || code === "forbidden") {
    return "lestuds rejected this connection. Re-pair the extension.";
  }
  if (code === "unavailable") {
    return "lestuds isn't running. Start it and try again.";
  }
  if (code === "duplicate") {
    return "That page is already in lestuds.";
  }
  if (typeof error?.message === "string" && error.message.trim() !== "") {
    return error.message;
  }
  return "Could not save this page.";
}
