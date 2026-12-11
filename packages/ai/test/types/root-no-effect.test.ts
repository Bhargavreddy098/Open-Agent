import { describe, expect, test } from "bun:test"
import { readFileSync } from "node:fs"
import { join } from "node:path"
import { execSync } from "node:child_process"
import type {
  ai,
  AI,
  AIClient,
  CollectedResult,
  MediaAsset,
  Message,
  ModelRecord,
  StreamEvent,
  AIError,
  Secret,
  tool,
} from "../../src/index.ts"

type Equal<A, B> = (<T>() => T extends A ? 1 : 2) extends <T>() => T extends B ? 1 : 2 ? true : false
type Assert<T extends true> = T

// Compile-time assertions on @openagent/ai root signatures
type LangModel = ModelRecord<"language", Record<string, unknown>>
type _TextReturn = Assert<Equal<ReturnType<typeof ai.text<LangModel>>, Promise<string>>>
type _StreamReturn = Assert<Equal<ReturnType<typeof ai.stream<LangModel>>, AsyncIterable<StreamEvent>>>
type _LoopReturn = Assert<Equal<ReturnType<typeof ai.loop<LangModel>>, AsyncIterable<StreamEvent>>>
type _CollectReturn = Assert<Equal<ReturnType<typeof ai.collect<string>>, Promise<CollectedResult<string>>>>
type _ClientDispose = Assert<Equal<ReturnType<AIClient["dispose"]>, Promise<void>>>
type _HasEffectFieldOnAsset = "bytes" extends keyof MediaAsset ? true : false
type _AssetNoEffectMethod = Assert<Equal<_HasEffectFieldOnAsset, false>>

const _typecheckOnly: readonly [
  _TextReturn,
  _StreamReturn,
  _LoopReturn,
  _CollectReturn,
  _ClientDispose,
  _AssetNoEffectMethod,
] = [true, true, true, true, true, true]
void _typecheckOnly

const assertNoEffectInDts = (content: string): void => {
  expect(content).not.toContain('from "effect"')
  expect(content).not.toContain("from 'effect'")
  expect(content).not.toContain("@effect/platform")
  expect(content).not.toContain("Effect.Effect")
  expect(content).not.toContain("Stream.Stream")
  expect(content).not.toContain("Layer.Layer")
}

describe("@openagent/ai root zero-Effect-leakage boundary", () => {
  test(
    "emitted declaration files for @openagent/ai root, apis, and providers contain zero effect imports",
    () => {
      const pkgRoot = join(import.meta.dir, "..", "..")
      execSync("bun run build:types", { cwd: pkgRoot, stdio: "pipe" })

      for (const entry of ["index.d.ts", "apis.d.ts", "providers.d.ts"]) {
        const dts = readFileSync(join(pkgRoot, "dist", entry), "utf8")
        assertNoEffectInDts(dts)

        const matches = [...dts.matchAll(/from\s+"(\.[^"]+)"/g)]
        for (const match of matches) {
          const rel = match[1]
          if (!rel) {
            continue
          }
          const dtsPath = join(pkgRoot, "dist", rel.replace(/\.js$/, ".d.ts").replace(/\.ts$/, ".d.ts"))
          const content = readFileSync(dtsPath, "utf8")
          assertNoEffectInDts(content)
        }
      }
    },
    30_000,
  )

  test("root, apis, and providers exports expose runtime symbols cleanly", async () => {
    const root = await import("../../src/index.ts")
    const apis = await import("../../src/apis.ts")
    const providers = await import("../../src/providers.ts")

    expect(typeof root.ai.request).toBe("function")
    expect(typeof root.ai.text).toBe("function")
    expect(typeof root.ai.generate).toBe("function")
    expect(typeof root.ai.stream).toBe("function")
    expect(typeof root.ai.loop).toBe("function")
    expect(typeof root.ai.collect).toBe("function")
    expect(typeof root.ai.object).toBe("function")
    expect(typeof root.tool).toBe("function")
    expect(typeof root.AI.make).toBe("function")
    expect(typeof root.Message.text).toBe("function")
    expect(typeof root.Secret.make).toBe("function")
    expect(typeof root.AIError).toBe("function")

    expect(apis.ChatCompletions.name).toBe("chat-completions")
    expect(apis.Responses.name).toBe("responses")
    expect(apis.Messages.name).toBe("messages")
    expect(apis.Gemini.name).toBe("generate-content")

    expect(typeof providers.openai).toBe("function")
    expect(typeof providers.anthropic).toBe("function")
    expect(typeof providers.google).toBe("function")
    expect(typeof providers.openaiCompatible).toBe("function")
    expect(typeof providers.anthropicCompatible).toBe("function")
    expect(typeof providers.Provider.make).toBe("function")

    // Keep unused type imports referenced cleanly
    type _Check = readonly [typeof AI, typeof Message, typeof AIError, typeof Secret, typeof tool]
  })
})
