import { describe, expect, test } from "bun:test"
import { Schema } from "effect"
import { ai, tool } from "../../src/index.ts"
import { ai as effectAi, tool as effectTool } from "../../src/effect.ts"
import { openai } from "../protocol-fixtures.ts"

describe("Compile-time toolChoice checking", () => {
  test("accepts valid tool names and rejects unknown names at compile time", () => {
    const model = openai({ apiKey: "k" }).model("gpt-4o-mini")
    const readTool = tool({
      name: "read_file",
      input: Schema.Struct({ path: Schema.String }),
      execute: ({ path }) => path,
    })
    const writeTool = tool({
      name: "write_file",
      input: Schema.Struct({ path: Schema.String }),
      execute: ({ path }) => path,
    })

    const validArrayReq = ai.request({
      model,
      prompt: "go",
      tools: [readTool, writeTool],
      toolChoice: { type: "tool", name: "read_file" },
    })
    expect(validArrayReq.toolChoice).toEqual({ type: "tool", name: "read_file" })

    const validDictReq = ai.request({
      model,
      prompt: "go",
      tools: { read_file: readTool, write_file: writeTool },
      toolChoice: { type: "tool", name: "write_file" },
    })
    expect(validDictReq.toolChoice).toEqual({ type: "tool", name: "write_file" })

    const effRead = effectTool({
      name: "eff_read",
      input: Schema.Struct({ path: Schema.String }),
      execute: ({ path }) => {
        void path
        return undefined as never
      },
    })
    const validEffReq = effectAi.request({
      model,
      prompt: "go",
      tools: [effRead],
      toolChoice: { type: "tool", name: "eff_read" },
    })
    expect(validEffReq.toolChoice).toEqual({ type: "tool", name: "eff_read" })

    // Compile-time negative checks:
    if (false) {
      // @ts-expect-error unknown tool name must fail compile-time check
      ai.request({
        model,
        prompt: "go",
        tools: [readTool, writeTool],
        toolChoice: { type: "tool", name: "non_existent" },
      })

      // @ts-expect-error unknown tool name on dictionary tools must fail compile-time check
      ai.request({
        model,
        prompt: "go",
        tools: { read_file: readTool },
        toolChoice: { type: "tool", name: "write_file" },
      })

      // @ts-expect-error unknown tool name on Effect surface must fail compile-time check
      effectAi.request({
        model,
        prompt: "go",
        tools: [effRead],
        toolChoice: { type: "tool", name: "wrong" },
      })
    }
  })
})
