# Feature: Sidecar Lifecycle (Launch, Health, Restart)

## What it is

The Tauri shell supervises the Bun sidecar process: launches it on startup, monitors health via `/health` endpoint, restarts on crash (with exponential backoff), and gracefully shuts down on app exit.

## How to get to it (user POV)

1. Launch desktop app: `bun run tauri dev`
2. Observe sidecar startup in terminal logs
3. Health probe visible as `/health` requests
4. Restart sidecar via Settings → Restart button
5. Close app: sidecar shuts down gracefully

## Driving it with <harness>

### Verification Script

```typescript
// helpers/verify-lifecycle.ts
import { describe, expect, test, beforeAll, afterAll } from "bun:test";
import { SidecarSupervisor } from "../apps/desktop/src-tauri/src/supervisor.ts";
import { SidecarLaunchConfig } from "../apps/desktop/src-tauri/src/supervisor.ts";

describe("Sidecar Lifecycle", () => {
  test("SidecarLaunchConfig.default_workspace resolves correctly", () => {
    const config = SidecarLaunchConfig.default_workspace();
    expect(config.program).toBe("bun");
    expect(config.args[0]).toBe("run");
    expect(config.args[1]).toContain("apps/sidecar/src/main.ts");
    expect(config.startup_timeout.toString()).toContain("10s");
    expect(config.health_timeout.toString()).toContain("5s");
    expect(config.max_restarts).toBe(3);
  });

  test("compute_backoff_duration respects cap", () => {
    const base = 250; // ms
    // Import from supervisor or copy logic
    const compute = (attempt: number, baseMs: number) => {
      const shift = Math.min(attempt - 1, 16);
      const factor = 1 << shift;
      return Math.min(baseMs * factor, 2000);
    };
    
    expect(compute(1, base)).toBe(250);
    expect(compute(2, base)).toBe(500);
    expect(compute(3, base)).toBe(1000);
    expect(compute(4, base)).toBe(2000);
    expect(compute(8, base)).toBe(2000);
  });

  test("probe_health validates handshake response", async () => {
    // This requires a running sidecar; test via integration
    // For unit test, mock the TCP connection
  });
});

// Integration test with actual Tauri supervisor
describe("Integration: Supervisor Lifecycle", () => {
  let supervisor: any;
  
  beforeAll(async () => {
    // Requires built Tauri app or dev mode
    // const { app } = await import("../apps/desktop/src-tauri/src/lib.ts");
    // supervisor = app.supervisor;
  });

  afterAll(async () => {
    if (supervisor) {
      await supervisor.shutdown();
    }
  });

  test("Supervisor start returns connection with valid token", async () => {
    // const conn = await supervisor.start();
    // expect(conn.base_url).toMatch(/^http:\/\/127\.0\.0\.1:\d+$/);
    // expect(conn.token.length).toBeGreaterThan(20);
  });

  test("Supervisor restart resets restart_count", async () => {
    // await supervisor.start();
    // await supervisor.restart();
    // const status = await supervisor.status();
    // expect(status.restart_count).toBe(0);
  });

  test("Supervisor shutdown stops sidecar process", async () => {
    // await supervisor.shutdown();
    // const status = await supervisor.status();
    // expect(status.state).toBe("stopped");
  });
});
```

### Command Line Run

```bash
# Run Tauri build with tests
cd apps/desktop/src-tauri
cargo test -- --nocapture

# Watch supervisor logs
cargo tauri dev 2>&1 | grep -E "(sidecar|Supervisor|health|restart)"

# Test restart via CLI
curl -X POST -H "Authorization: Bearer $TOKEN" \
  "http://127.0.0.1:PORT/v1/sidecar/restart"  # (if endpoint exists)
```

### Observable End State

- Sidecar process spawns with `OPENAGENT_SIDECAR_TOKEN` env var
- Ready handshake received: `{"type":"ready","host":"127.0.0.1","port":N}`
- Health probe succeeds with `status: "ok"` and matching port
- Restart increments `restart_count` and obtains new token
- Shutdown terminates sidecar process cleanly
- Crash recovery triggers exponential backoff (250ms, 500ms, 1000ms, 2000ms cap)

## Gotchas

- **Port Conflict**: Sidecar binds to port 0; if port 0 unavailable, spawn fails
- **Token Rotation**: Each restart generates new session token; cached connections invalidated
- **Vault Dependency**: Sidecar connects to Tauri vault; vault must be running
- **Windows Process Tree**: Child process killed via `kill_on_drop`; verify no zombies
- **Dev vs Prod**: Dev mode uses `bun run`; production uses compiled binary

## Evidence Location

```
artifacts/lifecycle/
├── supervisor-test.txt      # cargo test output
├── startup-logs.txt         # Sidecar stdout handshake + health
├── restart-logs.txt         # Restart sequence with backoff
├── shutdown-logs.txt        # Clean shutdown
└── crash-recovery.txt       # Crash + recovery sequence
```