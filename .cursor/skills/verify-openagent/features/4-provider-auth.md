# Feature: Provider Connection and Authentication

## What it is

OpenAgent supports connecting to LLM providers via API keys, OAuth PKCE, and device authorization flows. The sidecar manages provider state, credentials (stored in OS keychain via Tauri), and model discovery.

## How to get to it (user POV)

1. Open Settings → Models tab
2. Select provider from roster (OpenAI, Anthropic, Google, compatible endpoints)
3. Choose auth mode: API Key, OAuth PKCE, or Device Code
4. Enter credentials and connect
5. Model catalog auto-fetches on connection
6. Use connected provider/model in chat

## Driving it with <harness>

### Verification Script

```typescript
// helpers/verify-provider-auth.ts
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

describe("Provider Authentication", () => {
  test("List providers returns built-in roster", async () => {
    const response = await fetch(`${server.baseUrl}/v1/providers`, {
      headers: { Authorization: `Bearer ${testToken}` },
    });
    
    expect(response.status).toBe(200);
    const { providers } = await response.json();
    expect(providers.length).toBeGreaterThanOrEqual(5);
    
    const providerIds = providers.map(p => p.providerId);
    expect(providerIds).toContain("openai");
    expect(providerIds).toContain("anthropic");
    expect(providerIds).toContain("google");
  });

  test("API Key connection with valid format", async () => {
    const response = await fetch(`${server.baseUrl}/v1/providers/openai/connect`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${testToken}`,
        "Content-Type": "application/json",
      },
      body: JSON.stringify({
        authMode: "apiKey",
        apiKey: "sk-test-valid-format",
        skipValidation: true,  // For testing without real API
      }),
    });
    
    expect(response.status).toBe(200);
    const { provider } = await response.json();
    expect(provider.status).toBe("connected");
    expect(provider.authMode).toBe("apiKey");
  });

  test("API Key connection rejects empty key", async () => {
    const response = await fetch(`${server.baseUrl}/v1/providers/openai/connect`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${testToken}`,
        "Content-Type": "application/json",
      },
      body: JSON.stringify({ authMode: "apiKey", apiKey: "" }),
    });
    
    expect(response.status).toBe(400);
    const body = await response.json();
    expect(body.error.code).toBe("INVALID_REQUEST");
  });

  test("Disconnect provider resets to disconnected", async () => {
    // First connect
    await fetch(`${server.baseUrl}/v1/providers/anthropic/connect`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${testToken}`,
        "Content-Type": "application/json",
      },
      body: JSON.stringify({ authMode: "apiKey", apiKey: "sk-test", skipValidation: true }),
    });
    
    // Then disconnect
    const response = await fetch(`${server.baseUrl}/v1/providers/anthropic/disconnect`, {
      method: "POST",
      headers: { Authorization: `Bearer ${testToken}` },
    });
    
    expect(response.status).toBe(200);
    const { provider } = await response.json();
    expect(provider.status).toBe("disconnected");
    expect(provider.authMode).toBe("none");
  });

  test("Model discovery returns catalog for connected provider", async () => {
    // Connect provider first
    await fetch(`${server.baseUrl}/v1/providers/google/connect`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${testToken}`,
        "Content-Type": "application/json",
      },
      body: JSON.stringify({ authMode: "apiKey", apiKey: "test", skipValidation: true }),
    });
    
    // Fetch models
    const response = await fetch(`${server.baseUrl}/v1/providers/google/models`, {
      headers: { Authorization: `Bearer ${testToken}` },
    });
    
    expect(response.status).toBe(200);
    const { models } = await response.json();
    expect(Array.isArray(models)).toBe(true);
    expect(models.length).toBeGreaterThan(0);
    
    // Verify model shape
    const firstModel = models[0];
    expect(firstModel.id).toBeDefined();
    expect(firstModel.name).toBeDefined();
    expect(firstModel.kind).toBe("language");
  });

  test("Refresh models bypasses cache", async () => {
    const response = await fetch(`${server.baseUrl}/v1/providers/openai/models/refresh`, {
      method: "POST",
      headers: { Authorization: `Bearer ${testToken}` },
    });
    
    expect(response.status).toBe(200);
    const { models, fetchedAt } = await response.json();
    expect(models.length).toBeGreaterThan(0);
    expect(fetchedAt).toBeGreaterThan(Date.now() - 60000);
  });

  test("OAuth PKCE flow initiation", async () => {
    const response = await fetch(`${server.baseUrl}/v1/providers/anthropic/oauth/start`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${testToken}`,
        "Content-Type": "application/json",
      },
      body: JSON.stringify({
        clientId: "test-client",
        authorizeUrl: "https://console.anthropic.com/oauth/authorize",
        tokenUrl: "https://console.anthropic.com/oauth/token",
        scopes: ["user:profile"],
      }),
    });
    
    expect(response.status).toBe(200);
    const { flowId, authorizeUrl } = await response.json();
    expect(flowId).toBeDefined();
    expect(authorizeUrl).toContain("console.anthropic.com");
  });

  test("Device authorization flow initiation", async () => {
    const response = await fetch(`${server.baseUrl}/v1/providers/openai/device/start`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${testToken}`,
        "Content-Type": "application/json",
      },
      body: JSON.stringify({
        clientId: "test-client",
        deviceAuthorizationUrl: "https://api.openai.com/v1/device_authorization",
        tokenUrl: "https://api.openai.com/v1/token",
      }),
    });
    
    expect(response.status).toBe(200);
    const { flowId, userCode, verificationUrl } = await response.json();
    expect(flowId).toBeDefined();
    expect(userCode).toMatch(/^[A-Z0-9-]+$/);
  });
});
```

### Command Line Run

```bash
# With sidecar running
TOKEN="test-verification-token"
BASE="http://127.0.0.1:54321"

# Connect provider
curl -X POST -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"authMode":"apiKey","apiKey":"sk-test","skipValidation":true}' \
  "$BASE/v1/providers/openai/connect" | jq

# List providers
curl -H "Authorization: Bearer $TOKEN" "$BASE/v1/providers" | jq '.providers[] | {id: .providerId, status: .status}'

# Get models
curl -H "Authorization: Bearer $TOKEN" "$BASE/v1/providers/openai/models" | jq '.models[] | {id: .id, name: .name}'
```

### Observable End State

- Provider list includes all 5 built-in providers
- Connect with API key sets status to "connected"
- Disconnect resets status to "disconnected"
- Model discovery returns structured catalog
- OAuth/device flows return valid flow IDs and URLs
- Credentials never exposed in API responses (redacted)

## Gotchas

- **Credential Storage**: Real credentials stored in OS keychain via Tauri; test mode uses `skipValidation: true`
- **Vault Bridge**: Sidecar connects to Tauri vault for secret storage; requires running Tauri app
- **Model Discovery**: Requires live API calls; test mode returns static catalog
- **Token Rotation**: Tauri rotates vault token on each sidecar restart
- **Per-request baseURL**: Forbidden for connected providers (security)

## Evidence Location

```
artifacts/provider-auth/
├── provider-list.json       # GET /v1/providers
├── connect-response.json    # POST /connect
├── models-catalog.json      # GET /models
├── oauth-flow.json          # POST /oauth/start
└── test-output.txt          # bun test results
```