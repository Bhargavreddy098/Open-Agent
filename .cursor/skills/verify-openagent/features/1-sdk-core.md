# Feature: SDK Core Runtime

## What it is

The core `@openagent/ai` SDK provides a schema-first, dual-surface API for AI model interactions. The Promise surface (`@openagent/ai`) exposes plain async operations, while the Effect surface (`@openagent/ai/effect`) provides typed composable streams.

## How to get to it (user POV)

The SDK is consumed implicitly when using the desktop application. For verification, import directly:

```typescript
import { AI, ai } from "@openagent/ai";
import type { AIClient, StreamEvent } from "@openagent/ai";
```

## Driving it with <harness>

### Verification Script

```typescript
// helpers/verify-sdk-core.ts
import { describe, expect, test } from "bun:test";
import { AI, ai, StreamEvent } from "../packages/ai/src/index.ts";
import { TestLLM } from "../packages/ai/src/testing.ts";

describe("SDK Core Runtime", () => {
  test("AIClient.request normalizes input to LLMRequest", async () => {
    const client = AI.make();
    try {
      const request = client.request({
        model: TestLLM.echoModel,
        prompt: "hello",
      });
      
      expect(request.model.id).toBe("echo");
      expect(request.messages).toHaveLength(1);
      expect(request.messages[0]?.role).toBe("user");
    } finally {
      await client.dispose();
    }
  });

  test("AIClient.generate returns typed response without Effect types leaked", async () => {
    const client = AI.make();
    try {
      const response = await client.generate({
        model: TestLLM.echoModel,
        prompt: "test",
      });
      
      expect(response.message.role).toBe("assistant");
      expect(response.finish.reason).toBe("stop");
      // Verify no Effect Runtime type leaked
      expect((response as unknown as Record<string, string>)._tag).toBeUndefined();
    } finally {
      await client.dispose();
    }
  });

  test("AIClient.stream yields StreamEvent union members", async () => {
    const client = AI.make();
    try {
      const events: Array<StreamEvent> = [];
      for await (const event of client.stream({
        model: TestLLM.echoModel,
        prompt: "delta test",
      })) {
        events.push(event);
      }
      
      const finishEvents = events.filter(e => e.type === "finish");
      expect(finishEvents).toHaveLength(1);
      expect(finishEvents[0]?.finish.reason).toBe("stop");
    } finally {
      await client.dispose();
    }
  });

  test("AIClient.dispose is idempotent and rejects post-dispose calls", async () => {
    const client = AI.make();
    await client.dispose();
    
    // Second dispose should be no-op
    await client.dispose();
    
    // Post-dispose generate should fail
    await expect(client.generate({
      model: TestLLM.echoModel,
      prompt: "test",
    })).rejects.toThrow("AI client has been disposed");
  });
});
```

### Command Line Run

```bash
bun test packages/ai/test/unit/sdk-types.test.ts
```

### Observable End State

- All tests pass with `pass:` markers
- No Effect runtime types (`Fiber`, `Effect`, etc.) appear in error messages
- `AIClient` methods return standard Promises and AsyncIterables
- `dispose()` cleanly cancels in-flight operations

## Gotchas

- **Effect Import Warning**: `Effect` types must only be imported from `@openagent/ai/effect`
- **Type Exhaustiveness**: Adding new `StreamEvent` variants requires updating all switch discriminators
- **Secret Redaction**: Test credential values appear as `[Secret]` in logs, not raw values
- **Memory Leak**: Forgetting `await client.dispose()` may leave fibers running (check `activeFibers` count)

## Evidence Location

```
artifacts/sdk-core/
├── test-output.txt      # bun test stdout
├── typecheck.txt        # bun run typecheck result
└── lint.txt             # bun run lint result
```