name: verify-openagent
description: Verification harness for OpenAgent desktop application (Tauri v2 + Bun sidecar + React/Astryx UI)

---

# Verification Skill: OpenAgent

This skill provides a reproducible way to verify the OpenAgent application using deterministic provider fixtures without requiring live API credentials. It covers SDK behavior, authenticated sidecar requests, desktop chat behavior, streaming, cancellation, and error handling.

## Surface

- **Primary**: Tauri v2 desktop application with React/Astryx UI
- **Secondary**: Bun local HTTP/SSE sidecar runtime (`apps/sidecar`)
- **Tertiary**: `@openagent/ai` SDK for AI interactions

## Prerequisites

1. **Bun runtime** (v1.1+ recommended): `curl -fsSL https://bun.sh/install | bash`
2. **Rust toolchain** (for Tauri build): `cargo install tauri-cli`
3. **Node.js dependencies installed**: Run `bun install` in repository root
4. **Tauri dependencies** (Windows): Visual Studio Build Tools with C++ workload
5. **Astryx CLI** (optional for UI verification): `bunx @astryxdesign/cli@0.7.20`

## Launch

### Starting the Application

From the repository root:

```bash
# Build and start development instance
bun run tauri dev

# Or build for production testing
bun run tauri build
```

The Tauri shell (Rust) will:
1. Launch the Bun sidecar process via `bun run apps/sidecar/src/main.ts`
2. Receive a handshake JSON line: `{"type":"ready","host":"127.0.0.1","port":<dynamic>}`
3. Read session token from `OPENAGENT_SIDECAR_TOKEN` environment variable
4. Probe `/health` endpoint for verification
5. Start the React WebView

### Ready Signal

The application is ready when:
1. Terminal shows: `[sidecar] emitting ready handshake` (from stdout)
2. Desktop window opens with "OpenAgent" title
3. No error toasts appear in UI
4. DevTools console shows no React errors

### Teardown

- **Development mode**: `Ctrl+C` in terminal to stop Tauri dev server
- **Production build**: Close window via system tray or window close button

### Starting Standalone Sidecar (for HTTP endpoint testing)

```bash
# Set test credentials via environment
export OPENAI_API_KEY="test-key"  # For fixture testing
export OPENAGENT_DEFAULT_MODEL="gpt-4o-mini"

# Start sidecar on dynamic port
bun run apps/sidecar/src/main.ts

# Sidecar emits: {"type":"ready","host":"127.0.0.1","port":<n>}
```

## Doctor

One read-only check to verify instance is worth driving:

```bash
# Check sidecar health endpoint
TOKEN=$(cat sidecar.token 2>/dev/null || echo "test-token")
PORT=8080  # or read from handshake output

curl -s -H "Authorization: Bearer $TOKEN" "http://127.0.0.1:$PORT/health" | jq '.status'
# Expected: "ok"

# Check provider status
curl -s -H "Authorization: Bearer $TOKEN" "http://127.0.0.1:$PORT/v1/providers" | jq '.providers | length'
# Expected: 0 (before auth) or count of connected providers
```

## Drive

### Verification Harness

Use the provided test harness script for programmatic verification:

```bash
# Run deterministic test suite (no live API credentials required)
bun test

# Run specific verification: SDK types
bun run typecheck

# Run linter
bun run lint
```

### Desktop Interaction via CDP

The desktop app can be driven via Chrome DevTools Protocol:

```typescript
// helpers/drive-desktop.ts
import { chromium } from "playwright";

const browser = await chromium.connectOverCDP("http://localhost:9222");
const context = browser.contexts()[0];
const page = context.pages()[0];

// Navigate to app
await page.goto("http://localhost:1420");

// Wait for UI ready
await page.waitForSelector('[role="textbox"]');

// Type and send message
await page.fill('[aria-label="Ask OpenAgent"]', 'Hello, world!');
await page.keyboard.press('Control');
await page.keyboard.press('Enter');

// Wait for response
await page.waitForSelector('text="Hello"');
const response = await page.textContent('.chat-message');
```

### Sidecar HTTP/SSE API Testing

```bash
# Authenticate and stream chat (using test token)
curl -N -H "Authorization: Bearer test-token" \
  -H "Content-Type: application/json" \
  -d '{"prompt": "Count to 3"}' \
  "http://127.0.0.1:PORT/v1/chat/stream"
```

SSE Response format:
```
event: text-delta
data: {"type":"text-delta","id":"text-0","text":"1, "}
event: text-delta
data: {"type":"text-delta","id":"text-0","text":"2, "}
event: text-delta
data: {"type":"text-delta","id":"text-0","text":"3."}
event: finish
data: {"type":"finish","finish":{"reason":"stop"},"usage":{"totalTokens":15}}
```

### SDK Behavior Verification

```typescript
// helpers/verify-sdk.ts
import { AI, ai } from "@openagent/ai";
import { TestLLM } from "@openagent/ai/testing";

// Create test client with echo provider
const testClient = AI.make();

// Verify request compilation
const request = ai.request({
  model: TestLLM.echoModel,
  prompt: "test",
});

// Execute single-turn
const response = await testClient.generate(request);
console.assert(response.message.role === "assistant");

// Verify streaming with abort
const controller = new AbortController();
const stream = testClient.stream({ model: TestLLM.echoModel, prompt: "test" });
setTimeout(() => controller.abort(), 100);
// Stream should cleanly handle abort
```

### Cancellation Behavior Verification

```bash
# Send streaming request, then cancel after 100ms
PID=$!
(sleep 0.1; kill -INT $PID) &
curl -N -H "Authorization: Bearer test-token" \
  -d '{"prompt": "streaming test"}' \
  "http://127.0.0.1:PORT/v1/chat/stream" &
wait
# Expected: Clean EOF, no partial SSE frames after abort
```

### Error Handling Verification

```bash
# Test invalid provider (should return 400)
curl -s -H "Authorization: Bearer test-token" \
  -d '{"prompt": "test", "provider": "unknown"}' \
  "http://127.0.0.1:PORT/v1/chat/stream" | jq '.error.code'
# Expected: "MODEL_NOT_CONFIGURED" or "INVALID_REQUEST"

# Test missing authentication (should return 401)
curl -s "http://127.0.0.1:PORT/v1/chat/stream" | jq '.error.code'
# Expected: "UNAUTHORIZED"
```

## Evidence

### TypeScript Typechecking

```bash
bun run typecheck
# Observable: "TypeScript checks passed" or list of type errors
# Artifact: stdout/stderr (exit code 0 = pass)
```

### Linting

```bash
bun run lint
# Observable: "Lint passed (N files checked)" or violations
# Artifact: stdout/stderr (exit code 0 = pass)
```

### Deterministic Tests

```bash
bun test --grep "verification"
# Observable: test summary with pass/fail counts
# Artifact: test output JSON (if --reporter=json specified)
```

### Rust Quality Gates

```bash
cd apps/desktop/src-tauri
cargo fmt --check
cargo clippy -- -D warnings
cargo test
# Observable: fmt check output, clippy warnings/errors, test results
# Artifact: cargo output (exit code 0 = pass)
```

### Desktop UI Verification

For UI tests using Playwright or similar:

```bash
# Record evidence:
# 1. Screenshot of chat interface after message send
# 2. Console errors logged to file
# 3. Network responses captured
# Artifacts: artifacts/ui-evidence/{screenshot.png, console.log, network.json}
```

## Known Limitations

1. **Tool Execution Sandboxing**: Tools execute in sidecar process without OS-level sandboxing
2. **Provider Credentials**: Environment variable-based credentials only; no credential manager UI in test mode
3. **Model Discovery**: Requires live API for model catalog discovery; fixture mode uses predefined models
4. **MCP Integration**: Not yet verified in this harness
5. **Multi-window State**: Each verification run must use isolated data directories
6. **Rust Build Dependency**: Windows requires Visual Studio Build Tools with C++ workload
7. **Hot Reload Limitations**: Development mode may not reflect production startup behavior exactly

## Extensibility

This skill is designed to be extended as sandbox execution, agent runs, context management, and resource accounting are implemented:

- Add new feature directories in `.cursor/skills/verify-openagent/features/`
- Extend verification script in `helpers/verify-sdk.ts`
- Add new test fixtures in `packages/ai/test/fixtures/`
- Update evidence artifacts in `artifacts/verification-output/`