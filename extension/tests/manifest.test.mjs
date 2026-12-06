import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const manifest = JSON.parse(
  readFileSync(new URL("../manifest.json", import.meta.url), "utf8"),
);

test("manifest is MV3 with the capture permissions and loopback hosts", () => {
  assert.equal(manifest.manifest_version, 3);
  assert.deepEqual(manifest.permissions, [
    "activeTab",
    "scripting",
    "storage",
    "contextMenus",
  ]);
  assert.deepEqual(manifest.host_permissions, [
    "http://127.0.0.1/*",
    "http://localhost/*",
  ]);
});

test("manifest exposes the popup, module service worker and shortcut", () => {
  assert.equal(manifest.action.default_popup, "popup.html");
  assert.equal(manifest.background.service_worker, "background.js");
  assert.equal(manifest.background.type, "module");
  assert.equal(manifest.commands["save-page"].suggested_key.default, "Ctrl+Shift+L");
  assert.equal(manifest.commands["save-page"].suggested_key.mac, "Command+Shift+L");
});

test("the extension does not declare broad page access or a content-script text grab", () => {
  assert.equal(manifest.content_scripts, undefined);
  assert.equal(manifest.host_permissions.includes("<all_urls>"), false);
  const content = readFileSync(new URL("../content.js", import.meta.url), "utf8");
  assert.doesNotMatch(content, /innerText|textContent|outerHTML/);
});

test("manifest references icon files that exist on disk", () => {
  for (const size of ["16", "32", "48", "128"]) {
    const path = manifest.icons[size];
    assert.equal(path, `icons/icon-${size}.png`);
    const bytes = readFileSync(new URL(`../${path}`, import.meta.url));
    assert.equal(bytes.subarray(1, 4).toString(), "PNG");
    assert.equal(bytes.readUInt32BE(16), Number(size), `${path} width`);
    assert.equal(bytes.readUInt32BE(20), Number(size), `${path} height`);
  }
  assert.deepEqual(Object.keys(manifest.action.default_icon), ["16", "32", "48"]);
  for (const path of Object.values(manifest.action.default_icon)) {
    assert.doesNotThrow(() => readFileSync(new URL(`../${path}`, import.meta.url)));
  }
  assert.equal(manifest.action.default_popup, "popup.html");
  assert.equal(manifest.action.default_title, "Save to lestuds");
});
