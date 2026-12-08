# Contract: Tools, `ai.loop`, `ai.collect`, and Structured Output (`ai.object` / `schema`)

## 1. `tool(...)` Constructor

### `@openagent/ai` (Promise surface)
```ts
function tool<
  Name extends string,
  InputSchema extends SchemaInput<any>,
  OutputSchema extends SchemaInput<any> | undefined = undefined,
>(config: {
  readonly name: Name
  readonly description?: string
  readonly input: InputSchema
  readonly output?: OutputSchema
  readonly cache?: CacheHint
  readonly execute: (
    input: InferSchemaInput<InputSchema>,
    context: { readonly signal: AbortSignal },
  ) => InferToolReturn<OutputSchema> | Promise<InferToolReturn<OutputSchema>>
}): PromiseTool<Name, InferSchemaInput<InputSchema>, InferToolReturn<OutputSchema>>
```

### `@openagent/ai/effect` (Effect surface)
```ts
function tool<
  Name extends string,
  InputSchema extends SchemaInput<any>,
  OutputSchema extends SchemaInput<any> | undefined = undefined,
>(config: {
  readonly name: Name
  readonly description?: string
  readonly input: InputSchema
  readonly output?: OutputSchema
  readonly cache?: CacheHint
  readonly execute: (
    input: InferSchemaInput<InputSchema>,
    context: { readonly signal: AbortSignal },
  ) => Effect.Effect<InferToolReturn<OutputSchema>, unknown, never>
}): EffectTool<Name, InferSchemaInput<InputSchema>, InferToolReturn<OutputSchema>>
```
*(Zero `any` in implementation — actual generic constraints use `unknown` / `SchemaInput<unknown>` and typed inference helpers.)*

- Throws `AIError` (`details.kind: "invalid-request"`) immediately if `input` or `output` is a Standard Schema (`"~standard"` present) without `"~standard".jsonSchema`.

## 2. Request Tools & `toolChoice`

- `tools` accepts `ReadonlyArray<AnyTool>` or `Readonly<Record<string, AnyTool>>`.
- `toolChoice` accepts `"auto" | "none" | "required" | { readonly type: "tool"; readonly name: ToolNameOf<Tools> }`.
- Pre-flight errors (`AIError` `invalid-request`, zero network calls):
  - Dictionary entry key !== `tool.name`
  - Duplicate `tool.name` across normalized tools list
  - `{ type: "tool", name }` where `name` is not in normalized `tools`

## 3. `ai.loop` & `ai.collect`

### Signatures
- `@openagent/ai`:
  - `ai.loop(input, callOptions?) => AsyncIterable<StreamEvent>`
  - `ai.collect(events, callOptions?) => Promise<CollectedResult<T>>`
- `@openagent/ai/effect`:
  - `ai.loop(input) => Stream.Stream<StreamEvent, AIError>`
  - `ai.collect(stream) => Effect.Effect<CollectedResult<T>, AIError>`

### Loop Invariants
- Emits `step-start` before each model call and `step-finish` (`{ finish, usage?, message? }`) after each model call (`ai.stream` NEVER emits `step-start` or `step-finish`).
- Step 1 sends `request.toolChoice`; step 2+ force `toolChoice: "auto"` whenever step 1 had `{ type: "tool", name }` or `"required"`.
- If `stepFinish.reason === "length"`, emits `step-finish` and terminal `finish` without executing step tool calls.
- If `until({ steps })` returns `true` (or `Promise<true>` / `Effect<boolean>`), emits `step-finish` and terminal `finish` without executing step tool calls.
- Executes step tool calls concurrently, emitting `tool-result` events and `Message.tool(...)` parts in original tool-call declaration order.
- Invalid JSON arguments, input schema decode failures, thrown/rejected `execute` calls, or output schema validation failures emit `{ type: "tool-result", ..., isError: true }` and return that error result to the model on the next step.
- Single terminal `finish` carries final `message`, final step `finish`, cumulative `usage` summed across steps, and decoded `object` if `schema` was set.

## 4. `ai.object` & `schema` Structured Output

- `@openagent/ai`: `ai.object({ ..., schema }, callOptions?) => Promise<InferSchemaInput<S>>`
- `@openagent/ai/effect`: `ai.object({ ..., schema }) => Effect.Effect<InferSchemaInput<S>, AIError>`
- `schema` accepted on `ai.object`, `ai.generate`, `ai.stream`, `ai.loop`.
- Lowered via hidden tool call (`__openagent_structured_output__`, or collision-safe variant).
- Without normal tools: forces hidden tool call; converts hidden call in `message` to JSON `TextPart`.
- With normal tools in `ai.loop`: defaults `toolChoice` to `"auto"` (or step-1 user choice); if hidden tool + normal tools are both called and hidden tool decodes cleanly, runs normal tools, keeps hidden call in `message` with plain success `ToolResultPart`, and ends the loop after that step.
- Decode failure, validation failure, or finishing without invoking the hidden tool throws `AIError` with `error.partial = { message, usage?, finish }` (and skips running peer tools in that `loop` step).
