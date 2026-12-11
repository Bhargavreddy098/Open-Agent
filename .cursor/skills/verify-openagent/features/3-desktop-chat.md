# Feature: Desktop Chat UI

## What it is

The React/Astryx desktop application provides a chat interface that communicates with the sidecar via authenticated HTTP/SSE. It handles streaming responses, cancellation, error display, and multi-turn conversation state.

## How to get to it (user POV)

1. Launch desktop app: `bun run tauri dev`
2. Application opens with sidebar (providers, new chat, settings) and chat panel
3. Select or configure a provider in Settings → Models tab
4. Type in composer textarea and press Ctrl+Enter (or Cmd+Enter on Mac) to send
5. Response streams incrementally in chat area
6. Press Escape to cancel active stream

## Driving it with <harness>

### Verification Script (Playwright)

```typescript
// helpers/verify-desktop-chat.ts
import { chromium } from "playwright";

const launchDesktop = async () => {
  // Tauri dev server runs on localhost:1420
  const browser = await chromium.connectOverCDP("http://localhost:9222");
  const context = browser.contexts()[0];
  const page = context.pages()[0];
  return { browser, page };
};

describe("Desktop Chat", () => {
  let browser, page;

  beforeAll(async () => {
    ({ browser, page } = await launchDesktop());
    // Wait for UI ready
    await page.waitForSelector('[role="textbox"][aria-label*="Ask"]');
  });

  afterAll(async () => {
    await browser.close();
  });

  test("Send message and receive streaming response", async () => {
    // Configure test provider first (via sidecar API)
    // ...
    
    // Type message
    await page.fill('[aria-label="Ask OpenAgent"]', 'What is 2+2?');
    await page.keyboard.press('Control');
    await page.keyboard.press('Enter');
    
    // Wait for streaming start
    await page.waitForSelector('.chat-message[role="assistant"][data-streaming="true"]');
    
    // Wait for finish
    await page.waitForSelector('.chat-message[role="assistant"]:not([data-streaming="true"])');
    
    // Verify content
    const response = await page.textContent('.chat-message[role="assistant"]:last-child');
    expect(response).toContain('4');
  });

  test("Cancelling stream shows interrupted state", async () => {
    await page.fill('[aria-label="Ask OpenAgent"]', 'Count to 100 slowly');
    await page.keyboard.press('Control');
    await page.keyboard.press('Enter');
    
    await page.waitForSelector('.chat-message[data-streaming="true"]');
    
    // Press Escape to cancel
    await page.keyboard.press('Escape');
    
    // Verify error state
    await page.waitForSelector('.chat-message[data-error="true"]');
    const errorMsg = await page.textContent('.chat-message[data-error="true"] .error');
    expect(errorMsg).toContain('STREAM_INTERRUPTED');
  });

  test("Multi-turn conversation maintains history", async () => {
    await page.fill('[aria-label="Ask OpenAgent"]', 'My name is TestUser');
    await page.keyboard.press('Control');
    await page.keyboard.press('Enter');
    await page.waitForSelector('.chat-message[role="assistant"]:not([data-streaming="true"])');
    
    await page.fill('[aria-label="Ask OpenAgent"]', 'What is my name?');
    await page.keyboard.press('Control');
    await page.keyboard.press('Enter');
    await page.waitForSelector('.chat-message[role="assistant"]:not([data-streaming="true"])');
    
    const response = await page.textContent('.chat-message[role="assistant"]:last-child');
    expect(response).toContain('TestUser');
  });

  test("Draft persists across settings navigation", async () => {
    await page.fill('[aria-label="Ask OpenAgent"]', 'Draft message');
    // Open settings with Ctrl+,
    await page.keyboard.press('Control');
    await page.keyboard.press(',');
    
    await page.waitForSelector('[role="region"][aria-label="Settings"]');
    
    // Return to chat with Escape
    await page.keyboard.press('Escape');
    
    // Verify draft preserved
    const draft = await page.inputValue('[aria-label="Ask OpenAgent"]');
    expect(draft).toBe('Draft message');
  });

  test("Reasoning content filtered from visible message", async () => {
    // Requires provider that emits reasoning (e.g., o1 models)
    // For test: inject reasoning events via mocked sidecar
    await page.fill('[aria-label="Ask OpenAgent"]', 'Test reasoning');
    await page.keyboard.press('Control');
    await page.keyboard.press('Enter');
    
    await page.waitForSelector('.chat-message[role="assistant"]:not([data-streaming="true"])');
    
    const response = await page.textContent('.chat-message[role="assistant"]:last-child');
    // Reasoning should not appear in visible content
    expect(response).not.toContain('reasoning');
    expect(response).not.toContain('chain of thought');
  });
});
```

### Command Line Run

```bash
# Start Tauri dev with CDP debugging
cd apps/desktop/src-tauri
cargo tauri dev -- --remote-debugging-port=9222

# In another terminal
bun test helpers/verify-desktop-chat.ts
```

### Observable End State

- Message appears in chat history with correct role
- Streaming text updates incrementally (no full re-render flash)
- Cancel via Escape marks message as interrupted with error
- Multi-turn sends full history to sidecar
- Draft text preserved when navigating away/back
- Reasoning content never visible in chat bubbles

## Gotchas

- **Tauri Dev Port**: Vite dev server on port 1420; CDP on 9222
- **Provider Required**: Must have at least one connected provider before chat works
- **Stream Timing**: Streaming may be too fast to catch `data-streaming="true"` on localhost
- **Hot Reload**: Dev mode hot-reload resets React state; use production build for stable tests
- **Windows CRLF**: Line endings in test expectations may need normalization

## Evidence Location

```
artifacts/desktop-chat/
├── screenshots/
│   ├── initial-state.png
│   ├── streaming-response.png
│   ├── cancelled-state.png
│   └── multi-turn.png
├── console.log              # Browser console errors
├── network.json             # Sidecar HTTP/SSE requests
└── test-output.txt          # Playwright test results
```