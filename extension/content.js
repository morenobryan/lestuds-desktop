//! Injected metadata collector.
//!
//! The extension deliberately does not extract or store article text. This script
//! reads only canonical-link and social/attribution metadata plus a video duration.

(() => {
  if (globalThis.__lestudsMetadataCollectorInstalled) return;
  globalThis.__lestudsMetadataCollectorInstalled = true;

  function meta(selector) {
    const element = document.querySelector(selector);
    const value = element?.getAttribute("content");
    return typeof value === "string" ? value.trim() : "";
  }

  function firstMeta(selectors) {
    for (const selector of selectors) {
      const value = meta(selector);
      if (value) return value;
    }
    return "";
  }

  function absoluteUrl(value) {
    if (!value) return "";
    try {
      return new URL(value, location.href).href;
    } catch {
      return "";
    }
  }

  function isoDuration(value) {
    const match =
      /^P(?:(\d+)D)?(?:T(?:(\d+)H)?(?:(\d+)M)?(?:(\d+(?:\.\d+)?)S)?)?$/i.exec(
        value?.trim() ?? "",
      );
    if (!match) return 0;
    const days = Number(match[1] || 0);
    const hours = Number(match[2] || 0);
    const minutes = Number(match[3] || 0);
    const seconds = Number(match[4] || 0);
    return days * 86400 + hours * 3600 + minutes * 60 + seconds;
  }

  function durationSeconds() {
    const fromMeta = Number(firstMeta([
      'meta[property="og:video:duration"]',
      'meta[property="video:duration"]',
      'meta[itemprop="duration"]',
      'meta[name="duration"]',
    ]));
    if (Number.isFinite(fromMeta) && fromMeta > 0) return fromMeta;

    const item = document.querySelector('[itemprop="duration"]');
    const content = item?.getAttribute("content") || item?.getAttribute("datetime");
    if (content) {
      const parsed = isoDuration(content);
      if (parsed > 0) return parsed;
    }

    for (const video of document.querySelectorAll("video")) {
      if (Number.isFinite(video.duration) && video.duration > 0) return video.duration;
    }
    return 0;
  }

  function collect() {
    const canonical = absoluteUrl(
      document.querySelector('link[rel="canonical"]')?.getAttribute("href"),
    );
    const duration = durationSeconds();
    const ogType = meta('meta[property="og:type"]');
    const isVideo = duration > 0 || ogType.toLowerCase().startsWith("video");
    const byline =
      firstMeta([
        'meta[name="author"]',
        'meta[property="article:author"]',
        'meta[name="twitter:creator"]',
        'meta[property="og:article:author"]',
      ]) || "";
    const site =
      firstMeta([
        'meta[property="og:site_name"]',
        'meta[name="application-name"]',
        'meta[name="twitter:site"]',
      ]) ||
      location.hostname ||
      "";

    return {
      url: location.href,
      canonicalUrl: canonical,
      title:
        firstMeta(['meta[property="og:title"]', 'meta[name="twitter:title"]']) ||
        document.title.trim(),
      byline,
      site,
      durationSeconds: duration,
      medium: isVideo ? "video" : "article",
    };
  }

  chrome.runtime.onMessage.addListener((message, _sender, sendResponse) => {
    if (message?.type !== "lestuds:collect-metadata") return false;
    sendResponse({ metadata: collect() });
    return false;
  });
})();
