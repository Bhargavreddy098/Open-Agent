---
name: effect
description: Work on Effect TypeScript in OpenAgent's packages/ai, including schemas, typed errors, services, layers, streams, and the Promise API boundary.
---

# Effect in OpenAgent

## Source of truth

- Check `packages/ai/package.json` and `bun.lock` for the Effect major and resolved version. OpenAgent currently uses Effect 3.22.6. Use the installed package's TypeScript declarations or upstream source at the matching release when an API is unclear.
- Start with the nearest implementation and test. Use `packages/ai/src/core/schema-adapter.ts` for schema integration, `packages/ai/src/core/errors.ts` for public error shapes, and `packages/ai/src/runtime/ai-service.ts` and `packages/ai/src/runtime/executor.ts` for services and request execution.
- Preserve the split between the Promise API in `packages/ai/src/index.ts` and the Effect API in `packages/ai/src/effect.ts`. Use `packages/ai/src/runtime/promise-client.ts` for the runtime bridge. Keep the SDK UI-agnostic and keep desktop access through the sidecar.

## Implementation

- Use `Effect.gen(function* () { ... })` for multi-step effects when it improves readability. For named reusable effects, verify `Effect.fn` against the resolved version and nearby code.
- Decode untrusted data at schema boundaries and reuse the existing adapter for Effect Schema, Standard Schema, and JSON Schema. Preserve the SDK's tagged errors and its public `AIError` mapping.
- Keep service dependencies explicit through the existing tags and layers. Reuse the request executor and platform services for I/O inside the Effect runtime. Keep sidecar HTTP handlers focused on input, request context, service calls, and transport errors.
- Keep stream cancellation and scoped cleanup intact. Use typed decoding or narrowing at boundaries and avoid adding `any`, unchecked casts, or non-null assertions to silence the compiler.

## Tests

- Use `bun:test` and the helpers exported by `packages/ai/src/testing.ts`. For service and stream behavior, follow `packages/ai/test/integration/test-harness.test.ts` and `packages/ai/test/integration/tool-loop.test.ts` for `TestLLM.testLayer()`, explicit provisioning, and interruption fixtures.
- Use scoped fixtures and finalizers when testing resources that require cleanup. Follow the nearest test when deciding whether to use a live resource or a deterministic fixture.
- From the repository root, run `bun run --cwd packages/ai test` and `bun run --cwd packages/ai typecheck`. When changing public exports or return types, check `packages/ai/test/types/root-no-effect.test.ts` and run `bun run build:types`.
