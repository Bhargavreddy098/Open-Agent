import { describe, expect, test } from "bun:test"
import { Effect, Schema } from "effect"
import { ai, AIError, tool } from "../../src/index.ts"
import { tool as effectTool } from "../../src/effect.ts"
import { anthropic, google, openai } from "../protocol-fixtures.ts"
import { compileRequest } from "../../src/testing.ts"

const makeStandardCitySchema = () => ({
  "~standard": {
    version: 1 as const,
    vendor: "mock-zod",
    validate: (value: unknown) => {
      if (
        typeof value === "object" &&
        value !== null &&
        "city" in value &&
        typeof (value as { city: unknown }).city === "string"
      ) {
        return { value: { city: (value as { city: string }).city } }
      }
      return { issues: [{ message: "Expected string city", path: ["city"] }] }
    },
    jsonSchema: {
      input: () => ({
        type: "object",
        properties: { city: { type: "string" } },
        required: ["city"],
      }),
    },
    types: undefined as unknown as {
      readonly input: { readonly city: string }
      readonly output: { readonly city: string }
    },
  },
})

describe("tool() schema support, tools normalization, and toolChoice validation", () => {
  const model = openai({ apiKey: "sk-tool-test" }).model("gpt-4o-mini")

  test("supports Effect Schema, Standard Schema + Standard JSON Schema, and raw JSON Schema", () => {
    const tEffect = tool({
      name: "read_file",
      description: "Read a file",
      input: Schema.Struct({ path: Schema.String }),
      execute: ({ path }) => path,
    })

    const tStd = tool({
      name: "weather",
      description: "Get weather",
      input: makeStandardCitySchema(),
      output: makeStandardCitySchema(),
      execute: async ({ city }) => ({ city }),
    })

    const tRaw = tool({
      name: "mcp_echo",
      description: "Raw JSON schema tool",
      input: { type: "object", properties: { payload: { type: "string" } } },
      execute: (args) => args,
    })

    const tEffSurface = effectTool({
      name: "eff_tool",
      input: Schema.Struct({ count: Schema.Number }),
      execute: ({ count }) => Effect.succeed(count * 2),
    })

    expect(tEffect.parameters).toMatchObject({ type: "object", required: ["path"] })
    expect(tStd.parameters).toMatchObject({ type: "object", required: ["city"] })
    expect(tStd.outputSchema).toMatchObject({ type: "object", required: ["city"] })
    expect(tRaw.parameters).toMatchObject({ type: "object" })
    expect(tEffSurface.parameters).toMatchObject({ type: "object", required: ["count"] })
  })

  test("throws AIError immediately when Standard Schema lacks Standard JSON Schema", () => {
    const stdWithoutJsonSchema = {
      "~standard": {
        version: 1 as const,
        vendor: "mock-valibot-unwrapped",
        validate: (v: unknown) => ({ value: v }),
      },
    }

    expect(() =>
      tool({
        name: "bad_tool",
        input: stdWithoutJsonSchema,
        execute: (v) => v,
      }),
    ).toThrow(AIError)
  })

  test("preserves exact tool array/dictionary order and rejects duplicates, mismatched keys, and unknown toolChoice", () => {
    const a = tool({ name: "alpha", input: Schema.Struct({ a: Schema.String }), execute: () => "a" })
    const b = tool({ name: "beta", input: Schema.Struct({ b: Schema.String }), execute: () => "b" })

    const dictReq = ai.request({ model, prompt: "Go", tools: { alpha: a, beta: b } })
    expect(dictReq.tools?.map((t) => t.name)).toEqual(["alpha", "beta"])

    expect(() =>
      ai.request({ model, prompt: "Go", tools: [a, a] }),
    ).toThrow(AIError)

    expect(() =>
      ai.request({ model, prompt: "Go", tools: { wrongKey: a } }),
    ).toThrow(AIError)

    expect(() =>
      ai.request({
        model,
        prompt: "Go",
        tools: [a],
        toolChoice: { type: "tool", name: "missing" } as never,
      }),
    ).toThrow(AIError)
  })

  test("compiles tools and toolChoice across all 4 wire protocols", () => {
    const weather = tool({
      name: "weather",
      description: "Get weather",
      input: Schema.Struct({ city: Schema.String }),
      execute: ({ city }) => city,
    })

    const chatCompiled = compileRequest({
      model: openai({ apiKey: "k" }).model("gpt-4o-mini", { api: "chat-completions" }),
      prompt: "Weather?",
      tools: [weather],
      toolChoice: { type: "tool", name: "weather" },
    })
    expect(chatCompiled.body.tool_choice).toEqual({ type: "function", function: { name: "weather" } })

    const respCompiled = compileRequest({
      model: openai({ apiKey: "k" }).model("gpt-5"),
      prompt: "Weather?",
      tools: [weather],
      toolChoice: { type: "tool", name: "weather" },
    })
    expect(respCompiled.body.tool_choice).toEqual({ type: "function", name: "weather" })

    const msgCompiled = compileRequest({
      model: anthropic({ apiKey: "k" }).model("claude-sonnet-4-6"),
      prompt: "Weather?",
      tools: [weather],
      toolChoice: { type: "tool", name: "weather" },
    })
    expect(msgCompiled.body.tool_choice).toEqual({ type: "tool", name: "weather" })

    const gemCompiled = compileRequest({
      model: google({ apiKey: "k" }).model("gemini-2.5-flash"),
      prompt: "Weather?",
      tools: [weather],
      toolChoice: { type: "tool", name: "weather" },
    })
    expect(gemCompiled.body.toolConfig).toEqual({
      functionCallingConfig: { mode: "ANY", allowedFunctionNames: ["weather"] },
    })
  })
})
