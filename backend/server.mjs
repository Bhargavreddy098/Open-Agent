import { createServer } from "node:http";
import { createHash, randomBytes, randomUUID } from "node:crypto";
import { appendFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { Readable } from "node:stream";

const MAX_BODY_BYTES = 16 * 1024 * 1024;
const MAX_USAGE_BODY_BYTES = 8 * 1024 * 1024;
const DEFAULT_PORT = 8787;
const DEFAULT_HOST = "127.0.0.1";
const DEFAULT_BIFROST_URL = "http://127.0.0.1:8080";

/** Loads server-side configuration from environment variables. */
export function loadConfig(env = process.env) {
  const port = Number.parseInt(env.PORT ?? "", 10);
  return {
    port: Number.isFinite(port) && port > 0 ? port : DEFAULT_PORT,
    host: env.HOST?.trim() || DEFAULT_HOST,
    bifrostUrl: (env.BIFROST_URL?.trim() || DEFAULT_BIFROST_URL).replace(/\/+$/, ""),
    bifrostVirtualKey: env.BIFROST_VIRTUAL_KEY?.trim() || "",
    dataDir: env.DATA_DIR?.trim() || join(process.cwd(), "data"),
    upstreamTimeoutMs: Number.parseInt(env.UPSTREAM_TIMEOUT_MS ?? "", 10) || 120_000,
  };
}

function sha256(value) {
  return createHash("sha256").update(value).digest("hex");
}

function writeJson(res, status, payload) {
  if (res.headersSent) {
    res.end();
    return;
  }
  const body = JSON.stringify(payload);
  res.writeHead(status, {
    "content-type": "application/json; charset=utf-8",
    "content-length": Buffer.byteLength(body),
    "cache-control": "no-store",
  });
  res.end(body);
}

function gatewayError(res, status, code, message, type = "gateway_error") {
  writeJson(res, status, { error: { type, code, message } });
}

function readBody(req, limit = MAX_BODY_BYTES) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    let total = 0;
    req.on("data", (chunk) => {
      total += chunk.length;
      if (total > limit) {
        reject(Object.assign(new Error("Request body too large"), { statusCode: 413 }));
        req.destroy();
        return;
      }
      chunks.push(chunk);
    });
    req.on("end", () => resolve(Buffer.concat(chunks)));
    req.on("error", reject);
  });
}

function parseJsonBuffer(buffer) {
  if (!buffer || buffer.length === 0) return null;
  try {
    return JSON.parse(buffer.toString("utf8"));
  } catch {
    return null;
  }
}

function loadTokens(dataDir) {
  const path = join(dataDir, "tokens.json");
  if (!existsSync(path)) return new Map();
  try {
    const parsed = JSON.parse(readFileSync(path, "utf8"));
    return new Map(Object.entries(parsed));
  } catch {
    return new Map();
  }
}

function saveTokens(dataDir, tokens) {
  mkdirSync(dataDir, { recursive: true });
  const path = join(dataDir, "tokens.json");
  const payload = Object.fromEntries(
    [...tokens.entries()].map(([key, record]) => [
      key,
      { deviceId: record.deviceId, createdAt: record.createdAt },
    ]),
  );
  writeFileSync(path, JSON.stringify(payload, null, 2), { mode: 0o600 });
}

function issueDeviceToken(dataDir, tokens, deviceId) {
  const raw = `oa_dev_${randomBytes(24).toString("base64url")}`;
  const now = new Date().toISOString();
  tokens.set(sha256(raw), { deviceId, createdAt: now });
  saveTokens(dataDir, tokens);
  return raw;
}

function bearerToken(req) {
  const header = req.headers.authorization;
  if (typeof header !== "string") return null;
  const match = /^Bearer\s+(.+)$/i.exec(header.trim());
  return match ? match[1].trim() : null;
}

function authenticate(req, tokens) {
  const token = bearerToken(req);
  if (!token) return null;
  const record = tokens.get(sha256(token));
  return record ? { tokenHash: sha256(token), ...record } : null;
}

function bifrostHeaders(config, extra = {}) {
  const headers = { accept: "application/json", ...extra };
  if (config.bifrostVirtualKey) {
    headers["x-bf-vk"] = config.bifrostVirtualKey;
  }
  return headers;
}

function upstreamError(status, body) {
  let message = `Managed gateway is unavailable (upstream HTTP ${status}).`;
  if (status === 401 || status === 403) {
    message = "Managed gateway credentials were rejected by the upstream service.";
  } else if (status === 404) {
    message = "The upstream gateway does not expose this endpoint.";
  } else if (status >= 500) {
    message = "The upstream managed gateway is unavailable or returned an error.";
  }
  const parsed = parseJsonBuffer(body);
  const upstreamMessage = parsed?.error?.message;
  if (typeof upstreamMessage === "string" && upstreamMessage.trim()) {
    message = `${message} ${upstreamMessage.trim().slice(0, 240)}`;
  }
  return message;
}

function usagePath(dataDir) {
  return join(dataDir, "usage.jsonl");
}

function recordUsage(dataDir, entry) {
  mkdirSync(dataDir, { recursive: true });
  appendFileSync(usagePath(dataDir), `${JSON.stringify(entry)}\n`);
}

function summarizeUsage(dataDir) {
  const entries = [];
  const path = usagePath(dataDir);
  if (existsSync(path)) {
    for (const line of readFileSync(path, "utf8").split(/\r?\n/)) {
      if (!line.trim()) continue;
      try {
        entries.push(JSON.parse(line));
      } catch {
        // Ignore a partially written line after a crash.
      }
    }
  }
  const byModel = {};
  let inputTokens = 0;
  let outputTokens = 0;
  let totalTokens = 0;
  for (const entry of entries) {
    const input = Number(entry.inputTokens ?? 0);
    const output = Number(entry.outputTokens ?? 0);
    const total = Number(entry.totalTokens ?? input + output);
    inputTokens += input;
    outputTokens += output;
    totalTokens += total;
    const model = entry.model || "unknown";
    const bucket = (byModel[model] ??= { requests: 0, inputTokens: 0, outputTokens: 0, totalTokens: 0 });
    bucket.requests += 1;
    bucket.inputTokens += input;
    bucket.outputTokens += output;
    bucket.totalTokens += total;
  }
  return {
    requests: entries.length,
    inputTokens,
    outputTokens,
    totalTokens,
    byModel,
    recent: entries.slice(-50),
  };
}

function extractUsageFromJson(payload) {
  if (!payload || typeof payload !== "object") return null;
  const usage = payload.usage ?? payload.response?.usage;
  if (!usage || typeof usage !== "object") return null;
  const input = Number(usage.prompt_tokens ?? usage.input_tokens ?? 0);
  const output = Number(usage.completion_tokens ?? usage.output_tokens ?? 0);
  return {
    inputTokens: Number.isFinite(input) ? input : 0,
    outputTokens: Number.isFinite(output) ? output : 0,
    totalTokens: Number.isFinite(Number(usage.total_tokens)) ? Number(usage.total_tokens) : input + output,
    model: typeof payload.model === "string" ? payload.model : null,
  };
}

function createStreamUsageCollector() {
  let buffer = "";
  let usage = null;
  let model = null;
  const consumeLine = (line) => {
    const trimmed = line.trim();
    if (!trimmed.startsWith("data:")) return;
    const data = trimmed.slice(5).trim();
    if (!data || data === "[DONE]") return;
    const parsed = parseJsonBuffer(Buffer.from(data));
    if (!parsed) return;
    if (typeof parsed.model === "string" && parsed.model) model = parsed.model;
    const extracted = extractUsageFromJson(parsed);
    if (extracted) {
      usage = {
        inputTokens: extracted.inputTokens,
        outputTokens: extracted.outputTokens,
        totalTokens: extracted.totalTokens,
      };
    }
  };
  return {
    push(chunk) {
      buffer += chunk.toString("utf8");
      let newline = buffer.indexOf("\n");
      while (newline >= 0) {
        consumeLine(buffer.slice(0, newline));
        buffer = buffer.slice(newline + 1);
        newline = buffer.indexOf("\n");
      }
    },
    finish() {
      if (buffer.trim()) consumeLine(buffer);
      buffer = "";
      return { usage, model };
    },
  };
}

async function checkGatewayAvailability(config) {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), 8_000);
  try {
    const response = await fetch(`${config.bifrostUrl}/v1/models`, {
      headers: bifrostHeaders(config),
      signal: controller.signal,
    });
    if (!response.ok) {
      return {
        available: false,
        status: response.status,
        message: `Bifrost returned HTTP ${response.status}`,
      };
    }
    const payload = await response.json().catch(() => null);
    const models = Array.isArray(payload?.data) ? payload.data.length : 0;
    return { available: true, status: 200, models };
  } catch {
    return { available: false, status: 0, message: "Bifrost is unreachable" };
  } finally {
    clearTimeout(timer);
  }
}

async function proxyManagedRequest(req, res, config, pathAndQuery, rawBody, requestId) {
  const startedAt = Date.now();
  const bodyJson = parseJsonBuffer(rawBody);
  const requestedModel = typeof bodyJson?.model === "string" ? bodyJson.model : null;
  const expectsStream = bodyJson?.stream === true;
  const target = `${config.bifrostUrl}/v1${pathAndQuery}`;
  const headers = bifrostHeaders(config, { "x-request-id": requestId });
  const contentType = req.headers["content-type"];
  if (typeof contentType === "string") headers["content-type"] = contentType;
  if (typeof req.headers.accept === "string") headers.accept = req.headers.accept;

  const controller = new AbortController();
  const timeout = setTimeout(() => controller.abort(), config.upstreamTimeoutMs);
  res.on("close", () => {
    if (!res.writableEnded) controller.abort();
  });

  let upstream;
  try {
    upstream = await fetch(target, {
      method: req.method,
      headers,
      body: req.method === "GET" || req.method === "HEAD" ? undefined : rawBody,
      signal: controller.signal,
    });
  } catch {
    clearTimeout(timeout);
    gatewayError(
      res,
      503,
      "upstream_unavailable",
      "The managed gateway is unavailable right now. Check that the backend gateway and Bifrost are running, then retry.",
    );
    return;
  }

  const responseType = upstream.headers.get("content-type") || "application/json";
  const isEventStream = responseType.includes("text/event-stream");
  if (!upstream.ok) {
    const errorBody = Buffer.from(await upstream.arrayBuffer().catch(() => new ArrayBuffer(0)));
    clearTimeout(timeout);
    recordUsage(config.dataDir, {
      requestId,
      timestamp: new Date().toISOString(),
      model: requestedModel,
      status: upstream.status,
      inputTokens: 0,
      outputTokens: 0,
      totalTokens: 0,
      usageMissing: true,
      durationMs: Date.now() - startedAt,
    });
    writeJson(res, upstream.status, {
      error: {
        type: "gateway_error",
        code: upstream.status === 401 || upstream.status === 403 ? "upstream_auth" : "upstream_error",
        message: upstreamError(upstream.status, errorBody),
        upstreamStatus: upstream.status,
      },
    });
    return;
  }

  const responseHeaders = {
    "content-type": responseType,
    "cache-control": "no-store",
    "x-request-id": requestId,
  };
  const contentLength = upstream.headers.get("content-length");
  if (contentLength) responseHeaders["content-length"] = contentLength;

  if (!upstream.body) {
    res.writeHead(upstream.status, responseHeaders);
    res.end();
    clearTimeout(timeout);
    recordUsage(config.dataDir, {
      requestId,
      timestamp: new Date().toISOString(),
      model: requestedModel,
      status: upstream.status,
      inputTokens: 0,
      outputTokens: 0,
      totalTokens: 0,
      usageMissing: true,
      durationMs: Date.now() - startedAt,
    });
    return;
  }

  res.writeHead(upstream.status, responseHeaders);
  const upstreamStream = Readable.fromWeb(upstream.body);
  if (isEventStream || expectsStream) {
    const collector = createStreamUsageCollector();
    upstreamStream.on("data", (chunk) => {
      collector.push(chunk);
      if (!res.write(chunk)) {
        upstreamStream.pause();
        res.once("drain", () => upstreamStream.resume());
      }
    });
    upstreamStream.on("end", () => {
      clearTimeout(timeout);
      res.end();
      const { usage, model } = collector.finish();
      recordUsage(config.dataDir, {
        requestId,
        timestamp: new Date().toISOString(),
        model: model || requestedModel,
        status: upstream.status,
        inputTokens: usage?.inputTokens ?? 0,
        outputTokens: usage?.outputTokens ?? 0,
        totalTokens: usage?.totalTokens ?? 0,
        usageMissing: !usage,
        durationMs: Date.now() - startedAt,
      });
    });
    upstreamStream.on("error", () => {
      clearTimeout(timeout);
      res.destroy();
    });
    return;
  }

  const chunks = [];
  let total = 0;
  upstreamStream.on("data", (chunk) => {
    if (total < MAX_USAGE_BODY_BYTES) chunks.push(chunk);
    total += chunk.length;
    if (!res.write(chunk)) {
      upstreamStream.pause();
      res.once("drain", () => upstreamStream.resume());
    }
  });
  upstreamStream.on("end", () => {
    clearTimeout(timeout);
    res.end();
    const payload = parseJsonBuffer(Buffer.concat(chunks));
    const extracted = extractUsageFromJson(payload);
    recordUsage(config.dataDir, {
      requestId,
      timestamp: new Date().toISOString(),
      model: extracted?.model || requestedModel,
      status: upstream.status,
      inputTokens: extracted?.inputTokens ?? 0,
      outputTokens: extracted?.outputTokens ?? 0,
      totalTokens: extracted?.totalTokens ?? 0,
      usageMissing: !extracted,
      durationMs: Date.now() - startedAt,
    });
  });
  upstreamStream.on("error", () => {
    clearTimeout(timeout);
    res.destroy();
  });
}

/** Creates the managed gateway HTTP server. */
export function createManagedGatewayServer(options = {}) {
  const config = { ...loadConfig(options.env ?? process.env), ...options.config };
  mkdirSync(config.dataDir, { recursive: true });
  const tokens = loadTokens(config.dataDir);

  const server = createServer(async (req, res) => {
    const requestId = randomUUID();
    const url = new URL(req.url ?? "/", "http://localhost");
    const path = url.pathname;

    try {
      if (req.method === "GET" && path === "/healthz") {
        writeJson(res, 200, { ok: true, service: "openagent-managed-gateway" });
        return;
      }

      if (req.method === "POST" && path === "/v1/auth/device") {
        const raw = await readBody(req);
        const payload = parseJsonBuffer(raw) ?? {};
        const deviceId = typeof payload.deviceId === "string" && payload.deviceId.trim()
          ? payload.deviceId.trim().slice(0, 128)
          : randomUUID();
        const token = issueDeviceToken(config.dataDir, tokens, deviceId);
        writeJson(res, 200, { token, tokenType: "Bearer", deviceId });
        return;
      }

      if (!path.startsWith("/v1/")) {
        gatewayError(res, 404, "not_found", "Unknown endpoint.");
        return;
      }

      const identity = authenticate(req, tokens);
      if (!identity) {
        gatewayError(res, 401, "unauthorized", "A valid device session token is required.");
        return;
      }

      if (req.method === "GET" && path === "/v1/health") {
        const gateway = await checkGatewayAvailability(config);
        writeJson(res, 200, {
          status: gateway.available ? "ok" : "degraded",
          gateway,
          requestId,
        });
        return;
      }

      if (req.method === "GET" && path === "/v1/usage") {
        writeJson(res, 200, summarizeUsage(config.dataDir));
        return;
      }

      if (req.method === "GET" && path === "/v1/models") {
        const upstream = await fetch(`${config.bifrostUrl}/v1/models`, {
          headers: bifrostHeaders(config),
        }).catch(() => null);
        if (!upstream) {
          gatewayError(
            res,
            503,
            "gateway_unavailable",
            "The managed model catalog is unavailable right now. The gateway could not reach Bifrost.",
          );
          return;
        }
        const body = Buffer.from(await upstream.arrayBuffer());
        if (!upstream.ok) {
          gatewayError(
            res,
            503,
            "gateway_unavailable",
            upstreamError(upstream.status, body),
          );
          return;
        }
        const parsed = parseJsonBuffer(body);
        if (!parsed || !Array.isArray(parsed.data)) {
          gatewayError(res, 502, "invalid_catalog", "The managed gateway returned an invalid model catalog.");
          return;
        }
        const enriched = {
          object: "list",
          data: parsed.data.map((item) => ({
            ...item,
            name: item.name || item.id,
            owned_by: item.owned_by || "openagent-managed",
          })),
        };
        const output = JSON.stringify(enriched);
        res.writeHead(200, {
          "content-type": "application/json; charset=utf-8",
          "content-length": Buffer.byteLength(output),
          "cache-control": "no-store",
        });
        res.end(output);
        return;
      }

      if (req.method === "POST" && path === "/v1/chat/completions") {
        const rawBody = await readBody(req);
        await proxyManagedRequest(req, res, config, "/chat/completions", rawBody, requestId);
        return;
      }

      if (req.method === "POST" && path === "/v1/responses") {
        const rawBody = await readBody(req);
        await proxyManagedRequest(req, res, config, "/responses", rawBody, requestId);
        return;
      }

      gatewayError(res, 404, "not_found", "The managed gateway does not support this endpoint.");
    } catch (error) {
      const status = error?.statusCode ?? 500;
      gatewayError(
        res,
        status,
        status === 413 ? "payload_too_large" : "internal_error",
        status === 413 ? "Request body is too large." : "The managed gateway could not complete the request.",
      );
    }
  });

  return { server, config };
}

const isDirectRun = process.argv[1] && import.meta.url === new URL(`file://${process.argv[1]}`).href;
if (isDirectRun) {
  const { server, config } = createManagedGatewayServer();
  server.listen(config.port, config.host, () => {
    console.log(`managed gateway listening on http://${config.host}:${config.port}`);
  });
}
