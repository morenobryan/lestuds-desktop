import assert from "node:assert/strict";
import test from "node:test";

import {
  badgeForResult,
  buildCapturePayload,
  describeSaveResult,
  isSavableUrl,
  sectionOptions,
} from "../capture.js";

test("capture payload carries canonical URL, title, byline, site and video duration", () => {
  const payload = buildCapturePayload({
    url: "https://example.com/post?utm_source=feed",
    canonicalUrl: "https://example.com/post",
    title: "  A better title  ",
    byline: "Ada Lovelace",
    site: "Example",
    durationSeconds: 125,
  });

  assert.deepEqual(payload, {
    url: "https://example.com/post",
    title: "A better title",
    byline: "Ada Lovelace",
    site: "Example",
    medium: "video",
    total_minutes: 3,
  });
});

test("article payload omits unknown metadata instead of sending empty strings", () => {
  const payload = buildCapturePayload({
    url: "https://example.com/article",
    canonicalUrl: "",
    title: "",
    byline: " ",
    site: "",
  });

  assert.deepEqual(payload, {
    url: "https://example.com/article",
    medium: "article",
  });
  assert.equal("total_minutes" in payload, false);
  assert.equal("section_id" in payload, false);
});

test("an explicit section saves directly and the main button omits section_id for auto-file", () => {
  const withSection = buildCapturePayload(
    { url: "https://example.com/post", title: "Post" },
    { sectionId: "section-7" },
  );
  assert.equal(withSection.section_id, "section-7");

  const inbox = buildCapturePayload({ url: "https://example.com/post", title: "Post" });
  assert.equal("section_id" in inbox, false);
});

test("section options preserve the API order and expose id/name", () => {
  assert.deepEqual(
    sectionOptions([
      { id: "s-1", name: "AI fundamentals", kind: "evergreen", position: 0 },
      { id: "s-2", name: "Tools", kind: "fast-moving", position: 1 },
    ]),
    [
      { id: "s-1", name: "AI fundamentals" },
      { id: "s-2", name: "Tools" },
    ],
  );
});

test("duplicate copy names the existing item id", () => {
  const message = describeSaveResult({
    kind: "duplicate",
    existingItemId: "550e8400-e29b-41d4-a716-446655440000",
  });
  assert.match(message, /Already in lestuds/);
  assert.match(message, /550e8400-e29b-41d4-a716-446655440000/);
});

test("saved copy names the target only when it is known", () => {
  assert.equal(describeSaveResult({ kind: "created" }), "Saved");
  assert.equal(
    describeSaveResult({ kind: "created", sectionName: "AI fundamentals" }),
    "Saved to AI fundamentals",
  );
});

test("badge is success for a new capture, neutral for a duplicate and only failure for errors", () => {
  assert.equal(badgeForResult({ kind: "created" }), "✓");
  assert.equal(badgeForResult({ kind: "duplicate", existingItemId: "id", ok: true }), "•");
  assert.equal(badgeForResult({ ok: false, code: "unavailable" }), "!");
  assert.equal(badgeForResult({ ok: false, kind: "duplicate" }), "!");
});

test("only http and https pages are savable", () => {
  assert.equal(isSavableUrl("https://example.com"), true);
  assert.equal(isSavableUrl("http://127.0.0.1:9000/post"), true);
  assert.equal(isSavableUrl("chrome://extensions"), false);
  assert.equal(isSavableUrl("file:///tmp/page.html"), false);
  assert.equal(isSavableUrl(""), false);
});

test("course and podcast media pass through and an unknown one falls back to article", () => {
  const course = buildCapturePayload({ url: "https://www.udemy.com/course/x", medium: "course" });
  assert.equal(course.medium, "course");
  const podcast = buildCapturePayload({ url: "https://overcast.fm/+abc", medium: "podcast" });
  assert.equal(podcast.medium, "podcast");
  const unknown = buildCapturePayload({ url: "https://example.com/x", medium: "radio" });
  assert.equal(unknown.medium, "article");
});
