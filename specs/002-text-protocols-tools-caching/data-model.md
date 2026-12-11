# Data Model & Canonical Contracts: Feature 02 (`002-text-protocols-tools-caching`)

**Date**: 2026-12-08 | **Spec**: [spec.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/002-text-protocols-tools-caching/spec.md)

## 1. Extended Canonical Types & Schemas

### 1.1 `SchemaInput<T>` & `ToolDefinition` / `ExecutableTool`
- **`SchemaInput<T>`**: Union of:
  1. `Schema.Schema<T, I, never>` (Effect Schema)
  2. `StandardTypedSchema<T>` (`~standard: { version: 1, vendor, validate, jsonSchema: { input, output } }`)
  3. `JsonSchemaObject` (`Record<string, unknown>` raw JSON Schema; inferred `T = unknown`)
- **`ToolDefinition`** (wire-serializable metadata on `LLMRequest.tools`):
  - `name: string`
  - `description?: string`
  - `parameters: Record<string, unknown>` (compiled JSON Schema object)
  - `outputSchema?: Record<string, unknown>` (optional JSON Schema)
  - `cache?: CacheHint` (manual breakpoint hint on tool definition)
- **`ExecutableTool<Name, Input, Output>`** (extends/implements `ToolDefinition`):
  - `readonly name: Name`
  - `readonly description?: string`
  - `readonly input: SchemaInput<Input>`
  - `readonly output?: SchemaInput<Output>`
  - `readonly cache?: CacheHint`
  - `readonly execute: (input: Input, ctx: { readonly signal: AbortSignal }) => ...` (Promise/value on `@openagent/ai`; `Effect` on `@openagent/ai/effect`)
  - Validation rules:
    - Standard Schema missing `"~standard".jsonSchema` fails immediately inside `tool(...)` with `AIError` (`details.kind: "invalid-request"`).
    - `tools` input accepts `ReadonlyArray<ToolLike>` or `Readonly<Record<string, ToolLike>>`; dictionary inputs normalize in insertion order and reject any entry whose key !== `tool.name` with `AIError` (`details.kind: "invalid-request"`).
    - Duplicate tool names across the normalized `tools` array fail fast before network I/O (`AIError` `invalid-request`).

### 1.2 `ToolChoice<Tools>`
- `"auto" | "none" | "required" | { readonly type: "tool"; readonly name: ToolName }`
- Compile-time union `ToolName` extracts literal `name` union from array or record of `ExecutableTool`s; falls back to `string` for untyped `ToolDefinition`s.
- Runtime pre-flight check rejects `{ type: "tool", name }` if `name` is not found in `request.tools` (`AIError` `invalid-request`).
- Forced `toolChoice` (`{ type: "tool", name }` or `"required"`) applies only to step 1 of `ai.loop`; step 2+ force `toolChoice = "auto"`.

### 1.3 `StreamEvent` Extensions (`packages/ai/src/core/stream-event.ts`)
Adds 3 event variants and optional `object` on `finish`:
- **`StepStartEvent`**: `{ readonly type: "step-start"; readonly step?: number }`
- **`StepFinishEvent`**: `{ readonly type: "step-finish"; readonly finish: Finish; readonly usage?: Usage; readonly message?: AssistantMessage }`
- **`ToolResultEvent`**: `{ readonly type: "tool-result"; readonly id: string; readonly name: string; readonly output: unknown; readonly isError?: boolean; readonly providerExecuted?: boolean }`
- **`FinishEvent`**: `{ readonly type: "finish"; readonly finish: Finish; readonly usage?: Usage; readonly message?: AssistantMessage; readonly object?: unknown }`

### 1.4 `AIError` Extensions (`packages/ai/src/core/errors.ts`)
- Add optional `readonly partial?: { readonly message: AssistantMessage; readonly usage?: Usage; readonly finish: Finish }` (stored on `AIError` when structured output decoding or hidden tool invocation fails).
- Preserve all 12 `details.kind` variants (`rate-limit`, `quota-exceeded`, `context-overflow`, `payload-too-large`, `invalid-reasoning`, `invalid-request`, `auth`, `content-filter`, `provider`, `timeout`, `network`, `unsupported`) and `isRetryable`.

### 1.5 `LoopStep` & `CollectedResult<T>`
- **`LoopStep`**: `{ readonly message: AssistantMessage; readonly usage?: Usage; readonly finish: Finish }`
- **`CollectedResult<T = unknown>`**:
  - `readonly message: AssistantMessage` (final step assistant message, or post-structured-output transformed message)
  - `readonly steps: ReadonlyArray<LoopStep>`
  - `readonly messages: ReadonlyArray<Message>` (ordered assistant messages + matching `Message.tool(...)` result messages across every step)
  - `readonly usage?: Usage` (summed across steps)
  - `readonly finish: Finish` (final step's finish)
  - `readonly object?: T` (present when `schema` was provided)

## 2. Protocol Wire Mappings & Replay Artifacts

### 2.1 Replay Artifacts on `Message` Parts
- **Anthropic `Messages`**:
  - `ReasoningPart.signature` <-> Anthropic `thinking.signature`
  - `ReasoningPart.redacted: true` + `native.data` <-> Anthropic `redacted_thinking.data`
- **OpenAI `Responses`**:
  - `ReasoningPart.native` (e.g. `{ id, encrypted_content, type: "reasoning", summary }`) <-> Responses `reasoning` output/input items
  - `AssistantMessage.native` / `ToolCallPart.native` preserved as optional provider metadata
- **Gemini `Gemini`**:
  - `ReasoningPart.native.thoughtSignature` <-> Gemini `part.thoughtSignature` (with `part.thought: true`)
  - `ToolCallPart.native.thoughtSignature` <-> Gemini `part.thoughtSignature` (on `functionCall` part)

### 2.2 Usage Normalization Matrix

| Canonical `Usage` field | `ChatCompletions` | `Responses` | `Messages` | `Gemini` |
|---|---|---|---|---|
| `inputTokens` | `usage.prompt_tokens` | `usage.input_tokens` | `usage.input_tokens` | `usageMetadata.promptTokenCount` |
| `outputTokens` | `usage.completion_tokens` | `usage.output_tokens` | `usage.output_tokens` | `usageMetadata.candidatesTokenCount` |
| `totalTokens` | `usage.total_tokens` | `usage.total_tokens` | `input + output` (or total) | `usageMetadata.totalTokenCount` |
| `reasoningTokens` | `completion_tokens_details.reasoning_tokens` | `output_tokens_details.reasoning_tokens` | — | `usageMetadata.thoughtsTokenCount` |
| `cacheReadInputTokens` | `prompt_tokens_details.cached_tokens` | `input_tokens_details.cached_tokens` | `usage.cache_read_input_tokens` | `usageMetadata.cachedContentTokenCount` |
| `cacheWriteInputTokens` | `usage.cache_creation_input_tokens` (compat) | — | `usage.cache_creation_input_tokens` | — |
| `native` | raw `usage` object | raw `usage` object | raw `usage` object | raw `usageMetadata` object |

## 3. State Transitions

### 3.1 `ai.loop` Step State Machine
1. **Pre-flight**: Validate request, normalize `tools` (array or record -> array), check duplicate names, validate `toolChoice` tool name existence, compile `schema` if provided, determine step-1 `toolChoice`.
2. **Step Start**: Emit `step-start`.
3. **Model Stream**: Invoke underlying `ai.stream` for step request; forward all events except `finish`; accumulate `AssistantMessage`, step `Usage`, step `Finish`.
4. **Structured Output Check (if `schema` present)**:
   - Look for hidden tool call in step's `ToolCallPart`s.
   - If step has no normal tools and no hidden tool call -> fail with `AIError` (`partial: stepResponse`).
   - If hidden tool call present -> decode & validate against `schema`. On failure -> fail with `AIError` (`partial: stepResponse`) **without** executing peer tools.
   - On success:
     - If no normal tools in step -> convert hidden tool call to JSON `TextPart`, emit `step-finish`, emit terminal `finish` (with `object`), stop.
     - If normal tools also in step -> execute normal tools concurrently, keep hidden tool call in `message` + append plain `{ ok: true }` `ToolResultPart` in call order, emit `tool-result` events, emit `step-finish`, emit terminal `finish` (with `object`), stop.
5. **Early Stop Checks (no hidden tool / no schema)**:
   - If `stepCalls.length === 0` -> emit `step-finish`, emit terminal `finish` (with cumulative `usage`), stop.
   - If `stepFinish.reason === "length"` -> emit `step-finish`, emit terminal `finish` (without executing tools!), stop.
   - If `until` provided and `await until({ steps }) === true` -> emit `step-finish`, emit terminal `finish` (without executing tools!), stop.
6. **Tool Execution**:
   - Execute all `stepCalls` concurrently (each receiving loop `signal`).
   - Invalid JSON arguments -> synthesize `ToolResultPart` with `isError: true`.
   - Valid JSON -> validate input schema -> call `execute` -> validate optional output schema -> wrap any error/throw/rejection into `ToolResultPart` with `isError: true`.
   - Emit `tool-result` events in original `stepCalls` declaration order.
   - Emit `step-finish`.
   - Append `stepAssistantMessage` and `Message.tool(results)` to history; set `toolChoice = "auto"` for step `n + 1`; loop to Step 2.
