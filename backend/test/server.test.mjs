import assert from "node:assert/strict";
import { createServer } from "node:http";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { createManagedGatewayServer } from "../server.mjs";

function listen(server) {
  return new Promise((resolve) => {
    server.listen(0, "127.0.0.1", () => {
      const address = server.address();
      resolve(`http://127.0.0.1:${address.port}`);
    });
  });
}

function close(server) {
  return new Promise((resolve) => server.close(resolve));
}

function makeTempDir() {
  return mkdtempSync(join(tmpdir(), "openagent-gateway-test-"));
}

async function startMockBifrost(handler) {
  const server = createServer(handler);
  const url = await listen(server);
  return { server, url };
}

async function startGateway({ bifrostUrl, dataDir }) {
  const { server } = createManagedGatewayServer({
    config: {
      dataDir,
      bifrostUrl,
      bifrostVirtualKey: "sk-bf-server-secret",
      port: 0,
      host: "127.0.0.1",
    },
  });
  const url = await listen(server);
  return { server, url };
}

async function enroll(url) {
  const response = await fetch(`${url}/v1/auth/device`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ deviceId: "desktop-test-device" }),
  });
  assert.equal(response.status, 200);
  const payload = await response.json();
  assert.equal(typeof payload.token, "string");
  assert.ok(payload.token.length > 10);
  return payload.token;
}

test("requires device authentication and never exposes the upstream virtual key", async () => {
  const dataDir = makeTempDir();
  const seenKeys = [];
  const mock = await startMockBifrost((req, res) => {
    seenKeys.push(req.headers["x-bf-vk"]);
    res.writeHead(200, { "content-type": "application/json" });
    res.end(JSON.stringify({ object: "list", data: [{ id: "openai/gpt-4o-mini" }] }));
  });
  const gateway = await startGateway({ bifrostUrl: mock.url, dataDir });

  const unauthorized = await fetch(`${gateway.url}/v1/models`);
  assert.equal(unauthorized.status, 401);
  assert.equal((await unauthorized.json()).error.code, "unauthorized");

  const token = await enroll(gateway.url);
  const authorized = await fetch(`${gateway.url}/v1/models`, {
    headers: { authorization: `Bearer ${token}` },
  });
  assert.equal(authorized.status, 200);
  const body = await authorized.text();
  assert.match(body, /openai\/gpt-4o-mini/);
  assert.doesNotMatch(body, /sk-bf-server-secret/);
  assert.deepEqual(seenKeys, ["sk-bf-server-secret"]);

  const tokensOnDisk = await (await import("node:fs/promises")).readFile(join(dataDir, "tokens.json"), "utf8");
  assert.doesNotMatch(tokensOnDisk, new RegExp(token));

  await close(gateway.server);
  await close(mock.server);
  rmSync(dataDir, { recursive: true, force: true });
});

test("proxies streaming chat completions and records usage server-side", async () => {
  const dataDir = makeTempDir();
  const mock = await startMockBifrost((req, res) => {
    if (req.url === "/v1/chat/completions") {
      res.writeHead(200, { "content-type": "text/event-stream" });
      res.write(
        `data: ${JSON.stringify({
          id: "chatcmpl-1",
          model: "openai/gpt-4o-mini",
          choices: [{ delta: { content: "hello" } }],
        })}\n\n`,
      );
      res.write(
        `data: ${JSON.stringify({
          id: "chatcmpl-1",
          model: "openai/gpt-4o-mini",
          choices: [{ delta: {}, finish_reason: "stop" }],
          usage: { prompt_tokens: 12, completion_tokens: 7, total_tokens: 19 },
        })}\n\n`,
      );
      res.end("data: [DONE]\n\n");
      return;
    }
    res.writeHead(404);
    res.end();
  });
  const gateway = await startGateway({ bifrostUrl: mock.url, dataDir });
  const token = await enroll(gateway.url);

  const response = await fetch(`${gateway.url}/v1/chat/completions`, {
    method: "POST",
    headers: {
      authorization: `Bearer ${token}`,
      "content-type": "application/json",
    },
    body: JSON.stringify({
      model: "openai/gpt-4o-mini",
      stream: true,
      messages: [{ role: "user", content: "hi" }],
    }),
  });
  assert.equal(response.status, 200);
  assert.match(response.headers.get("content-type"), /text\/event-stream/);
  const streamed = await response.text();
  assert.match(streamed, /"content":"hello"/);
  assert.match(streamed, /\[DONE\]/);

  await new Promise((resolve) => setTimeout(resolve, 50));
  const usageResponse = await fetch(`${gateway.url}/v1/usage`, {
    headers: { authorization: `Bearer ${token}` },
  });
  assert.equal(usageResponse.status, 200);
  const usage = await usageResponse.json();
  assert.equal(usage.requests, 1);
  assert.equal(usage.inputTokens, 12);
  assert.equal(usage.outputTokens, 7);
  assert.equal(usage.totalTokens, 19);
  assert.equal(usage.byModel["openai/gpt-4o-mini"].requests, 1);

  await close(gateway.server);
  await close(mock.server);
  rmSync(dataDir, { recursive: true, force: true });
});

test("reports unavailable gateway and degraded health without leaking internals", async () => {
  const dataDir = makeTempDir();
  const deadUrl = "http://127.0.0.1:1";
  const gateway = await startGateway({ bifrostUrl: deadUrl, dataDir });
  const token = await enroll(gateway.url);

  const models = await fetch(`${gateway.url}/v1/models`, {
    headers: { authorization: `Bearer ${token}` },
  });
  assert.equal(models.status, 503);
  const body = await models.json();
  assert.equal(body.error.code, "gateway_unavailable");
  assert.doesNotMatch(JSON.stringify(body), /sk-bf-server-secret/);

  const health = await fetch(`${gateway.url}/v1/health`, {
    headers: { authorization: `Bearer ${token}` },
  });
  assert.equal(health.status, 200);
  const healthBody = await health.json();
  assert.equal(healthBody.status, "degraded");
  assert.equal(healthBody.gateway.available, false);

  const chat = await fetch(`${gateway.url}/v1/chat/completions`, {
    method: "POST",
    headers: {
      authorization: `Bearer ${token}`,
      "content-type": "application/json",
    },
    body: JSON.stringify({ model: "openai/gpt-4o-mini", messages: [] }),
  });
  assert.equal(chat.status, 503);
  assert.equal((await chat.json()).error.code, "upstream_unavailable");

  await close(gateway.server);
  rmSync(dataDir, { recursive: true, force: true });
});
