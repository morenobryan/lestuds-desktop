//! Pure loopback API client for the lestuds Chrome extension.
//!
//! The client knows nothing about Chrome: callers inject `fetch` and pass the
//! paired base URL and bearer token. Every failure is reduced to a stable code
//! and a short message; the token and raw response bodies never appear in errors.

/** Default loopback port used by the app and `lestuds serve`. */
export const DEFAULT_PORT = 8765;

const DEFAULT_TIMEOUT_MS = 8000;
const MAX_MESSAGE_CHARS = 280;

/** A typed API failure with a stable code and redacted message. */
export class ApiError extends Error {
  constructor({ status = 0, code = "error", message = "request failed", details = null } = {}) {
    super(message);
    this.name = "ApiError";
    this.status = status;
    this.code = code;
    this.details = details;
  }

  toJSON() {
    return {
      name: this.name,
      status: this.status,
      code: this.code,
      message: this.message,
      details: this.details,
    };
  }
}

/** Build the loopback base URL for a popup port field. Invalid values use 8765. */
export function apiUrlForPort(port) {
  const parsed = typeof port === "number" ? port : Number.parseInt(String(port), 10);
  if (!Number.isInteger(parsed) || parsed < 1 || parsed > 65535) {
    return `http://127.0.0.1:${DEFAULT_PORT}`;
  }
  return `http://127.0.0.1:${parsed}`;
}

/** Normalize a stored `api_url` by trimming whitespace and trailing slashes. */
export function normalizeBaseUrl(value) {
  if (typeof value !== "string" || value.trim() === "") {
    throw new ApiError({ code: "invalid_base_url", message: "the lestuds URL is missing" });
  }
  return value.trim().replace(/\/+$/, "");
}

function redactText(value, token) {
  let text = typeof value === "string" ? value : "";
  if (token) {
    text = text.split(token).join("[redacted]");
  }
  return text.slice(0, MAX_MESSAGE_CHARS);
}

function redactValue(value, token) {
  if (typeof value === "string") return redactText(value, token);
  if (Array.isArray(value)) return value.map((entry) => redactValue(entry, token));
  if (value && typeof value === "object") {
    return Object.fromEntries(
      Object.entries(value).map(([key, entry]) => [key, redactValue(entry, token)]),
    );
  }
  return value;
}

function fallbackCode(status) {
  if (status === 401) return "unauthorized";
  if (status === 403) return "forbidden";
  if (status === 404) return "not_found";
  if (status === 409) return "conflict";
  if (status === 410) return "gone";
  if (status === 429) return "rate_limited";
  if (status === 503) return "unavailable";
  return "request_failed";
}

function fallbackMessage(status) {
  if (status === 401) return "lestuds rejected this connection; re-pair the extension";
  if (status === 403) return "lestuds rejected this connection; re-pair the extension";
  if (status === 404) return "not found";
  if (status === 409) return "conflict";
  if (status === 410) return "gone";
  if (status === 429) return "too many requests";
  if (status === 503) return "lestuds is not available";
  return "the request failed";
}

function errorFromResponse({ status, data }, token) {
  const envelope = data && typeof data === "object" ? data.error : null;
  const code = (envelope && typeof envelope.code === "string" && envelope.code) || fallbackCode(status);
  const rawMessage =
    envelope && typeof envelope.message === "string" ? envelope.message : fallbackMessage(status);
  return new ApiError({
    status,
    code,
    message: redactText(rawMessage, token) || fallbackMessage(status),
    details: envelope?.details ? redactValue(envelope.details, token) : null,
  });
}

/**
 * Create a loopback client.
 *
 * @param {object} options
 * @param {string} [options.baseUrl] paired `api_url` (defaults to port 8765)
 * @param {string} [options.token] paired bearer token
 * @param {typeof fetch} [options.fetchImpl] injectable fetch (tests)
 * @param {number} [options.timeoutMs] per-request deadline
 */
/**
 * Build a client without throwing at a UI boundary.
 *
 * A stored `api_url` can become invalid after an import or a manual edit; the
 * popup treats a construction failure as a rejected connection and offers Re-pair.
 *
 * @param {Parameters<typeof createClient>[0]} [options]
 * @returns {{client: ReturnType<typeof createClient>, error: null} | {client: null, error: ApiError}}
 */
export function createClientResult(options = {}) {
  try {
    return { client: createClient(options), error: null };
  } catch (error) {
    return { client: null, error };
  }
}

export function createClient({
  baseUrl = apiUrlForPort(DEFAULT_PORT),
  token = "",
  fetchImpl = globalThis.fetch,
  timeoutMs = DEFAULT_TIMEOUT_MS,
} = {}) {
  const base = normalizeBaseUrl(baseUrl);
  if (typeof fetchImpl !== "function") {
    throw new ApiError({ code: "invalid_fetch", message: "fetch is unavailable" });
  }

  async function send(path, { method = "GET", body, auth = true } = {}) {
    const headers = { Accept: "application/json" };
    if (body !== undefined) headers["Content-Type"] = "application/json";
    if (auth && token) headers.Authorization = `Bearer ${token}`;

    const controller = timeoutMs > 0 ? new AbortController() : null;
    let timer = null;
    if (controller) {
      timer = globalThis.setTimeout(() => controller.abort(), timeoutMs);
    }

    let response;
    try {
      response = await fetchImpl(`${base}${path}`, {
        method,
        headers,
        body: body === undefined ? undefined : JSON.stringify(body),
        cache: "no-store",
        signal: controller?.signal,
      });
    } catch {
      throw new ApiError({
        status: 0,
        code: "unavailable",
        message: "lestuds isn't reachable",
      });
    } finally {
      if (timer !== null) globalThis.clearTimeout(timer);
    }

    let data = null;
    try {
      data = await response.json();
    } catch {
      data = null;
    }
    return { status: response.status, data };
  }

  function ensureOk(result) {
    if (result.status >= 200 && result.status < 300) return result.data;
    throw errorFromResponse(result, token);
  }

  async function health() {
    try {
      const result = await send("/api/v1/health", { auth: false });
      if (result.status >= 200 && result.status < 300 && result.data?.status === "ok") {
        return { ok: true, version: result.data.version ?? null };
      }
      return {
        ok: false,
        code: "health_failed",
        status: result.status,
        message: redactText("lestuds answered but is not healthy", token),
      };
    } catch (error) {
      if (error instanceof ApiError && error.code === "unavailable") {
        return { ok: false, code: "unavailable", message: error.message };
      }
      return {
        ok: false,
        code: "health_failed",
        message: redactText(error?.message, token) || "health check failed",
      };
    }
  }

  async function sections() {
    const data = ensureOk(await send("/api/v1/sections"));
    return Array.isArray(data) ? data : [];
  }

  async function save(payload, { force = false } = {}) {
    const path = force ? "/api/v1/items?force=true" : "/api/v1/items";
    const result = await send(path, { method: "POST", body: payload ?? {} });

    if (result.status === 409 && result.data?.error?.code === "duplicate") {
      return {
        kind: "duplicate",
        existingItemId: result.data.error.details?.existing_item_id ?? null,
      };
    }
    if (result.status >= 200 && result.status < 300) {
      return { kind: "created", status: result.status, item: result.data };
    }
    throw errorFromResponse(result, token);
  }

  /**
   * Remove an item this client just captured (the app allows it only for a
   * short window, and only while the item is untouched).
   */
  async function undoCapture(id) {
    if (typeof id !== "string" || id.trim() === "") {
      throw new ApiError({ code: "invalid_item_id", message: "no item to undo" });
    }
    return ensureOk(
      await send(`/api/v1/captures/${encodeURIComponent(id)}/undo`, {
        method: "POST",
        body: {},
      }),
    );
  }

  return {
    baseUrl: base,
    health,
    sections,
    save,
    capture: save,
    undoCapture,
    pair: {
      request({ clientName = "lestuds for Chrome" } = {}) {
        return send("/api/v1/pair/requests", {
          method: "POST",
          body: { client_name: clientName },
          auth: false,
        }).then(ensureOk);
      },
      poll(id) {
        // POST, not GET: Chrome omits `Origin` on an extension's GET to a permitted
        // host, and the app only answers a poll from the origin that created it.
        return send(`/api/v1/pair/requests/${encodeURIComponent(id)}`, {
          method: "POST",
          body: {},
          auth: false,
        }).then(ensureOk);
      },
    },
  };
}
