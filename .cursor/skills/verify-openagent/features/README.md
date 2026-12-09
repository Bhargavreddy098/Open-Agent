# Verification Feature Map

This directory contains verification specs for each user-facing feature of OpenAgent. Each file documents how to reach the feature, drive it with the verification harness, and what observable proves it works.

## Features

- [1-sdk-core](1-sdk-core.md) - Core AI SDK runtime and typing
- [2-sidecar-chat-streaming](2-sidecar-chat-streaming.md) - HTTP/SSE chat streaming endpoint
- [3-desktop-chat](3-desktop-chat.md) - React chat UI and streaming behavior
- [4-provider-auth](4-provider-auth.md) - Provider connection and authentication
- [5-lifecycle](5-lifecycle.md) - Sidecar launch, health, and restart

## How to Use

Each feature file can be verified independently:

```bash
# Verify all features
bun run verify:all

# Verify specific feature
bun run verify:sdk-core
bun run verify:streaming
```