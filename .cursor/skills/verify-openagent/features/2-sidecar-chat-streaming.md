# Feature: Sidecar HTTP/SSE Chat Streaming

## What it is

The Bun sidecar exposes a local HTTP server with SSE streaming endpoint at `POST /v1/chat/stream`. It authenticates requests via Bearer token, validates payload, resolves model, and streams `StreamEvent` from `@openagent/ai` as SSE frames.

## How to get to it (user POV)

1. Start the sidecar (launched by Tauri on desktop, or standalone via `bun run apps/sidecar/src/main.ts`)
2. Note the port from stdout: `{"type":"ready","host":"127.0.0.1","port":54321}`
3. Read session token from `OPENAGENT_SIDECAR_TOKEN` environment variable
4. POST to `http://127.0.0.1:<port>/v1/chat/stream` with JSON body

## Driving it with <harness>

### Verification Script

```typescript
// helpers/verify-sidecar-streaming.ts
import { describe, expect, test, beforeAll, afterAll } from "bun:test";
import { startSidecarServer } from "../apps/sidecar/src/server.ts";
import type { SidecarServerHandle } from "../apps/sidecar/src/server.ts";

let server: SidecarServerHandle;
const testToken = "test-verification-token";

beforeAll(async () => {
  server = await startSidecarServer({
    token: testToken,
    port: 0,
  });
});

afterAll(async () => {
  await server.close();
});

describe("Sidecar Chat Streaming", () => {
  test("POST /v1/chat/stream with prompt returns SSE stream", async () => {
    const response = await fetch(`${server.host}:${server.port}/v1/chat/stream`, {
      method: "POST",
      headers: {
        "Authorization": `Bearer ${testToken}`,
        "Content-Type": "application/json",
        "Origin": "http://localhost",
      },
      body: JSON.stringify({
        prompt: "Say hello",
        provider: "openai",
        model: "gpt-4o-mini",
      }),
    });

    expect(response.status).toBe(200);
    expect(response.headers.get("content-type")).toContain("text/event-stream");
    
    const reader = response.body!.getReader();
    const decoder = new TextDecoder();
    let eventCount = 0;
    let sawFinish = false;
    
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      
      const text = decoder.decode(value, { stream: true });
      const events = text.split("\n\n").filter(Boolean);
      
      for (const event of events) {
        if (event.startsWith("event:")) {
          eventCount++;
          if (event.includes("finish")) {
            sawFinish = true;
          }
        }
      }
    }
    
    expect(eventCount).toBeGreaterThan(0);
    expect(sawFinish).toBe(true);
  });

  test("POST /v1/chat/stream with messages array returns SSE stream", async () => {
    const response = await fetch(`${server.host}:${server.port}/v1/chat/stream`, {
      method: "POST",
      headers: {
        "Authorization": `Bearer ${testToken}`,
        "Content-Type": "application/json",
        "Origin": "http://localhost",
      },
      body: JSON.stringify({
        messages: [
          { role: "user", content: "First message" },
          { role: "assistant", content: "Response" },
          { role: "user", content: "Follow up" },
        ],
        provider: "openai",
        model: "gpt-4o-mini",
      }),
    });

    expect(response.status).toBe(200);
    
    const reader = response.body!.getReader();
    const decoder = new TextDecoder();
    let finishReceived = false;
    
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      
      const text = decoder.decode(value, { stream: true });
      if (text.includes('"type":"finish"')) {
        finishReceived = true;
        break;
      }
    }
    
    expect(finishReceived).toBe(true);
  });

  test("Missing Bearer token returns 401 UNAUTHORIZED", async () => {
    const response = await fetch(`${server.host}:${server.port}/v1/chat/stream`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "Origin": "http://localhost",
      },
      body: JSON.stringify({ prompt: "test" }),
    });

    expect(response.status).toBe(401);
    const body = await response.json();
    expect(body.error.code).toBe("UNAUTHORIZED");
  });

  test("Invalid Origin returns 403 FORBIDDEN_ORIGIN", async () => {
    const response = await fetch(`${server.host}:${server.port}/v1/chat/stream`, {
      method: "POST",
      headers: {
        "Authorization": `Bearer ${testToken}`,
        "Content-Type": "application/json",
        "Origin": "https://evil.com",
      },
      body: JSON.stringify({ prompt: "test" }),
    });

    expect(response.status).toBe(403);
    const body = await response.json();
    expect(body.error.code).toBe("FORBIDDEN_ORIGIN");
  });

  test("Forbidden credential field in body returns 400 FORBIDDEN_CREDENTIAL_FIELD", async () => {
    const response = await fetch(`${server.host}:${server.port}/v1/chat/stream`, {
      method: "POST",
      headers: {
        "Authorization": `Bearer ${testToken}`,
        "Content-Type": "application/json",
        "Origin": "http://localhost",
      },
      body: JSON.stringify({ prompt: "test", apiKey: "sk-bad" }),
    });

    expect(response.status).toBe(400);
    const body = await response.json();
    expect(body.error.code).toBe("FORBIDDEN_CREDENTIAL_FIELD");
  });

  test("Both prompt and messages returns 400 INVALID_REQUEST", async () => {
    const response = await fetch(`${server.host}:${server.port}/v1/chat/stream`, {
      method: "POST",
      headers: {
        "Authorization": `Bearer ${testToken}",
        "Content-Type": "application/json",
        "Origin": "http://localhost",
      },
      body: JSON.stringify({ prompt: "test", messages: [{ role: "user", content: "hi" }] }),
    });

    expect(response.status).toBe(400);
    const body = await response.json();
    expect(body.error.code).toBe("INVALID_REQUEST");
  });

  test("Client abort cancels stream cleanly", async () => {
    const controller = new AbortController();
    const response = await fetch(`${server.host}:${server.port}/v1/chat/stream`, {
      method: "POST",
      headers: {
        "Authorization": `Bearer ${testToken}`,
        "Content-Type": "application/json",
        "Origin": "http://localhost",
      },
      body: JSON.stringify({ prompt: "stream for a while" }),
      signal: controller.signal,
    });

    // Read first few events
    const reader = response.body!.getReader();
    const decoder = new TextDecoder();
    let readCount = 0;
    
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      readCount++;
      
      const text = decoder.decode(value, { stream: true });
      if (readCount >= 3 && text.includes("text-delta")) {
        controller.abort();
        break;
      }
    }

    // Should abort without throwing
    expect(readCount).toBeGreaterThanOrEqual(3);
  });
});
```

### Command Line Run

```bash
# With sidecar running on known port
TOKEN="test-verification-token"
PORT=54321

# Basic streaming test
curl -N -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -H "Origin: http://localhost" \
  -d '{"prompt":"Count to 5"}' \
  "http://127.0.0.1:$PORT/v1/chat/stream"

# Cancellation test
curl -N -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -H "Origin: http://localhost" \
  -d '{"prompt":"Stream indefinitely"}' \
  "http://127.0.0.1:$PORT/v1/chat/stream" &
CURL_PID=$!
sleep 0.2
kill -INT $CURL_PID
wait $CURL_PID 2>/dev/null
```

### Observable End State

- SSE stream emits valid events: `text-delta`, `finish` (at minimum)
- Each SSE frame is valid: `event: <type>\ndata: <json>\n\n`
- No partial or malformed frames on abort
- 401/403/400 errors with correct codes for validation failures
- Client disconnect cleanly terminates server-side processing

## Gotchas

- **Port Allocation**: Sidecar binds to port 0 (dynamic); must read from stdout handshake
- **Token Generation**: Tauri generates per-session token; for testing, use fixed `test-verification-token`
- **Model Resolution**: Requires valid provider credentials or test model; use `TestLLM.echoModel` for deterministic tests
- **SSE Frame Parsing**: Double-newline delimiter (`\n\n`); events may be split across reads
- **Abort Handling**: Server must abort on client disconnect; verify no orphaned processes

## Evidence Location

```
artifacts/sidecar-streaming/
├── stream-capture.txt       # Raw SSE output from curl
├── test-output.txt          # bun test results
├── abort-test.txt           # Cancellation behavior
└── validation-errors.txt    # 400/401/403 test results
```