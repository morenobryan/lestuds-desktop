import assert from "node:assert/strict";
import test from "node:test";

import {
  ApiError,
  apiUrlForPort,
  createClient,
  createClientResult,
} from "../api.js";

function jsonResponse(status, body) {
  return {
    ok: status >= 200 && status < 300,
    status,
    async json() {
      return body;
    },
  };
}

function errorEnvelope(code, message, details) {
  return { error: { code, message, ...(details ? { details } : {}) } };
}

test("apiUrlForPort uses loopback and the default port", () => {
  assert.equal(apiUrlForPort(8765), "http://127.0.0.1:8765");
  assert.equal(apiUrlForPort("9123"), "http://127.0.0.1:9123");
  assert.equal(apiUrlForPort(0), "http://127.0.0.1:8765");
  assert.equal(apiUrlForPort(70000), "http://127.0.0.1:8765");
  assert.equal(apiUrlForPort("nope"), "http://127.0.0.1:8765");
});

test("an invalid stored URL is caught for the Re-pair path instead of throwing", () => {
  const broken = createClientResult({ baseUrl: "   " });
  assert.equal(broken.client, null);
  assert.ok(broken.error instanceof ApiError);
  assert.equal(broken.error.code, "invalid_base_url");

  const valid = createClientResult({
    baseUrl: "http://127.0.0.1:8765",
    fetchImpl: async () => jsonResponse(200, { status: "ok" }),
  });
  assert.ok(valid.client);
  assert.equal(valid.error, null);
});

test("health is unauthenticated and reports an unreachable app without throwing", async () => {
  const calls = [];
  const client = createClient({
    baseUrl: "http://127.0.0.1:8765/",
    token: "secret-token",
    fetchImpl: async (url, init) => {
      calls.push({ url, init });
      throw new Error("connect ECONNREFUSED");
    },
  });

  const health = await client.health();

  assert.deepEqual(health, {
    ok: false,
    code: "unavailable",
    message: "lestuds isn't reachable",
  });
  assert.equal(calls[0].url, "http://127.0.0.1:8765/api/v1/health");
  assert.equal(calls[0].init.headers.Authorization, undefined);
  assert.doesNotMatch(JSON.stringify(health), /secret-token/);
});

test("health reports a non-200 response as unavailable", async () => {
  const client = createClient({
    baseUrl: "http://127.0.0.1:8765",
    fetchImpl: async () => jsonResponse(500, errorEnvelope("internal", "boom")),
  });

  const health = await client.health();
  assert.equal(health.ok, false);
  assert.equal(health.code, "health_failed");
  assert.equal(health.status, 500);
});

test("authenticated calls send the bearer token and JSON body", async () => {
  const calls = [];
  const client = createClient({
    baseUrl: "http://127.0.0.1:8765",
    token: "tok-123",
    fetchImpl: async (url, init) => {
      calls.push({ url, init });
      return jsonResponse(200, []);
    },
  });

  await client.sections();

  assert.equal(calls[0].url, "http://127.0.0.1:8765/api/v1/sections");
  assert.equal(calls[0].init.headers.Authorization, "Bearer tok-123");
  assert.equal(calls[0].init.headers["Content-Type"], undefined);
});

test("pair requests are JSON and never carry the token", async () => {
  const calls = [];
  const client = createClient({
    baseUrl: "http://127.0.0.1:8765",
    token: "tok-123",
    fetchImpl: async (url, init) => {
      calls.push({ url, init });
      return jsonResponse(200, { id: "req-1", status: "pending" });
    },
  });

  const created = await client.pair.request({ clientName: "lestuds for Chrome" });

  assert.deepEqual(created, { id: "req-1", status: "pending" });
  assert.equal(calls[0].url, "http://127.0.0.1:8765/api/v1/pair/requests");
  assert.equal(calls[0].init.method, "POST");
  assert.equal(calls[0].init.headers["Content-Type"], "application/json");
  assert.equal(calls[0].init.headers.Authorization, undefined);
  assert.deepEqual(JSON.parse(calls[0].init.body), { client_name: "lestuds for Chrome" });
});

test("pair polling returns approved credentials and maps 410 to pair_expired", async () => {
  const replies = [
    jsonResponse(200, {
      status: "approved",
      token: "paired-token",
      api_url: "http://127.0.0.1:8765",
    }),
    jsonResponse(410, errorEnvelope("pair_expired", "the pairing request expired")),
  ];
  const client = createClient({
    baseUrl: "http://127.0.0.1:8765",
    fetchImpl: async () => replies.shift(),
  });

  const approved = await client.pair.poll("req-1");
  assert.deepEqual(approved, {
    status: "approved",
    token: "paired-token",
    api_url: "http://127.0.0.1:8765",
  });

  await assert.rejects(client.pair.poll("req-1"), (error) => {
    assert.ok(error instanceof ApiError);
    assert.equal(error.status, 410);
    assert.equal(error.code, "pair_expired");
    return true;
  });
});

test("pair polling uses POST so Chrome sends the extension Origin", async () => {
  const calls = [];
  const client = createClient({
    baseUrl: "http://127.0.0.1:8765",
    fetchImpl: async (url, init) => {
      calls.push({ url, init });
      return jsonResponse(200, { status: "pending" });
    },
  });
  await client.pair.poll("req 1");
  assert.equal(calls[0].url, "http://127.0.0.1:8765/api/v1/pair/requests/req%201");
  assert.equal(calls[0].init.method, "POST");
  assert.equal(calls[0].init.headers["Content-Type"], "application/json");
  assert.equal(calls[0].init.headers.Authorization, undefined);
});

test("save returns created items and surfaces duplicate details", async () => {
  const calls = [];
  const replies = [
    jsonResponse(201, { id: "new-id", title: "Saved" }),
    jsonResponse(
      409,
      errorEnvelope("duplicate", "an item with this URL already exists", {
        existing_item_id: "existing-id",
      }),
    ),
  ];
  const client = createClient({
    baseUrl: "http://127.0.0.1:8765",
    token: "tok-123",
    fetchImpl: async (url, init) => {
      calls.push({ url, init });
      return replies.shift();
    },
  });

  const created = await client.save({
    url: "https://example.com/post",
    title: "Saved",
    section_id: "sec-1",
  });
  assert.equal(created.kind, "created");
  assert.equal(created.item.id, "new-id");
  assert.equal(calls[0].init.method, "POST");
  assert.equal(calls[0].url, "http://127.0.0.1:8765/api/v1/items");

  const duplicate = await client.save({ url: "https://example.com/post" });
  assert.equal(duplicate.kind, "duplicate");
  assert.equal(duplicate.existingItemId, "existing-id");
});

test("a forced duplicate is a normal created-style result", async () => {
  const client = createClient({
    baseUrl: "http://127.0.0.1:8765",
    token: "tok-123",
    fetchImpl: async () => jsonResponse(200, { id: "existing-id" }),
  });

  const result = await client.save({ url: "https://example.com/post" }, { force: true });
  assert.equal(result.kind, "created");
  assert.equal(result.item.id, "existing-id");
});

test("401 becomes a redacted unauthorized error", async () => {
  const client = createClient({
    baseUrl: "http://127.0.0.1:8765",
    token: "super-secret",
    fetchImpl: async () =>
      jsonResponse(401, errorEnvelope("unauthorized", "invalid token super-secret")),
  });

  await assert.rejects(client.sections(), (error) => {
    assert.ok(error instanceof ApiError);
    assert.equal(error.status, 401);
    assert.equal(error.code, "unauthorized");
    assert.doesNotMatch(String(error.message), /super-secret/);
    assert.doesNotMatch(JSON.stringify(error.toJSON()), /super-secret/);
    return true;
  });
});

test("non-JSON failures never echo the response body", async () => {
  const client = createClient({
    baseUrl: "http://127.0.0.1:8765",
    token: "tok-123",
    fetchImpl: async () => ({
      ok: false,
      status: 502,
      async json() {
        throw new Error("not json");
      },
    }),
  });

  await assert.rejects(client.sections(), (error) => {
    assert.equal(error.status, 502);
    assert.equal(error.code, "request_failed");
    assert.doesNotMatch(String(error.message), /not json/);
    return true;
  });
});
