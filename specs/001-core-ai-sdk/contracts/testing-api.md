# Contract: `@openagent/ai/testing` (`TestLLM`, `TestAI`, `compileRequest`, Echo Protocol)

**Entrypoint**: `@openagent/ai/testing` (`packages/ai/src/testing.ts`)  
**Role**: Deterministic offline test harness for Effect consumers, Promise consumers (via `AI.make({ fetch })` + Echo API), and request compilation assertions.

## 1. `TestLLM`

```ts
export namespace TestLLM {
  export const Test: Context.Tag<TestLLMControl, TestLLMControl>

  export function testLayer(options?: {
    readonly fallback?: ScriptedResponse | ((request: LLMRequest) => ScriptedResponse)
    readonly transformRequest?: (request: LLMRequest) => LLMRequest
  }): Layer.Layer<AI.Service | TestLLMControl>

  // Response / stream helpers
  export function text(value: string, id?: string): ReadonlyArray<StreamEvent>
  export function textWithUsage(value: string, id: string, inputTokens: number): ReadonlyArray<StreamEvent>
  export function toolCall(id: string, name: string, input: unknown): StreamEvent
  export function stop(...events: ReadonlyArray<StreamEvent>): ReadonlyArray<StreamEvent>
  export function toolCalls(...events: ReadonlyArray<StreamEvent>): ReadonlyArray<StreamEvent>
  export function complete(
    meta: { readonly reason: FinishReason; readonly usage?: Usage; readonly native?: Record<string, unknown> },
    ...events: ReadonlyArray<StreamEvent>
  ): ReadonlyArray<StreamEvent>
  export function failAfter(error: AIError, ...events: ReadonlyArray<StreamEvent>): Stream.Stream<StreamEvent, AIError>
  export function hangAfter(...events: ReadonlyArray<StreamEvent>): Stream.Stream<StreamEvent, AIError>
}
```

### `TestLLMControl` Methods & Semantics

- `push(...responses)`: Enqueues one-shot responses (`ReadonlyArray<StreamEvent>` or `Stream<StreamEvent, AIError>`) consumed in FIFO execution order.
- `always(response)`: Sets/replaces the repeatable fallback without clearing `push` queue.
- `serve((request: LLMRequest) => response)`: Sets/replaces request-dependent fallback (`serve` receives the canonical untransformed request).
- `requests()`: Returns a snapshot array of recorded requests (after applying `transformRequest` if configured).
- `wait(count)`: Returns an `Effect<void>` resolving once at least `count` requests have **arrived** (not waiting for completion); supports concurrent waiters.
- `gate()`: Returns a scoped `Effect<Gate, never, Scope.Scope>` where `Gate` provides `{ started: Effect<number>, waitStarted(n): Effect<void>, release: Effect<void> }`; closing the scope automatically releases the gate.
- **Lazy Execution & Exhaustion**: Constructing `ai.stream()` / `ai.generate()` records nothing; execution triggers recording and consumes the queue. Exhausting the queue with no fallback causes an immediate Effect defect (`Effect.die`).
- **Text-Only Guarantee**: Media group methods on `TestLLM.testLayer()` fail as not implemented (`UnsupportedOperation` / test defect).

## 2. `TestAI`

- `TestAI.layer(partialImpl)`: Builds a complete `AI.Service` layer from partial method stubs (text and/or media namespaces). Unimplemented methods fail with defect `"AI.<operation> is not implemented in this test"`.
- `TestAI.make(partialImpl)`: Returns the `AI.Service` value directly without wrapping in a `Layer`.

## 3. `compileRequest` & Echo `Api.make` Protocol

- `compileRequest(request: LLMRequest)`: Compiles an `LLMRequest` through its model/route pipeline **without** sending network I/O, returning the compiled payload (`{ headers, query, body, timeout, url, options }`) so tests can assert exact 4-stage option precedence (`portable -> affinity -> native -> http`), `cache: "auto"` resolution, and lazy credential headers. When credentials resolve via `Secret`, `compileRequest` preserves auth header names and prefixes while redacting the resolved `Secret` value as `"<redacted>"` (e.g., `Authorization: Bearer <redacted>`) so snapshots verify wire formatting without leaking raw credentials.
- **Echo Test Protocol (`createEchoApi` / `echoProvider`)**: Built using `Api.make` + `Provider.make` to test the real `RequestExecutor` + `fetch` + middleware + `Secret` + `Media.url` isolation pipeline end-to-end offline on both `@openagent/ai` (`AI.make({ fetch })`) and `@openagent/ai/effect` (`AI.layerWith(...)`).
