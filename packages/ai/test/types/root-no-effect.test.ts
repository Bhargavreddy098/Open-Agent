import { describe, expect, test } from "bun:test"
import { readFileSync } from "node:fs"
import { join } from "node:path"
import { execSync } from "node:child_process"
import type { ai, AI, AIClient, MediaAsset, Message, ModelRecord, StreamEvent, AIError, Secret } from "../../src/index.ts"

type Equal<A, B> = (<T>() => T extends A ? 1 : 2) extends <T>() => T extends B ? 1 : 2 ? true : false
type Assert<T extends true> = T

// Compile-time assertions on @openagent/ai root signatures
type LangModel = ModelRecord<"language", Record<string, unknown>>
type _TextReturn = Assert<Equal<ReturnType<typeof ai.text<LangModel>>, Promise<string>>>
type _StreamReturn = Assert<Equal<ReturnType<typeof ai.stream<LangModel>>, AsyncIterable<StreamEvent>>>
type _ClientDispose = Assert<Equal<ReturnType<AIClient["dispose"]>, Promise<void>>>
type _HasEffectFieldOnAsset = "bytes" extends keyof MediaAsset ? true : false
type _AssetNoEffectMethod = Assert<Equal<_HasEffectFieldOnAsset, false>>

const _typecheckOnly: readonly [_TextReturn, _StreamReturn, _ClientDispose, _AssetNoEffectMethod] = [
  true,
  true,
  true,
  true,
]
void _typecheckOnly

describe("@openagent/ai root zero-Effect-leakage boundary", () => {
  test("emitted declaration files for @openagent/ai root contain zero effect imports", () => {
    const pkgRoot = join(import.meta.dir, "..", "..")
    execSync("bun run build:types", { cwd: pkgRoot, stdio: "pipe" })

    const indexDts = readFileSync(join(pkgRoot, "dist", "index.d.ts"), "utf8")
    expect(indexDts).not.toContain('from "effect"')
    expect(indexDts).not.toContain("from 'effect'")
    expect(indexDts).not.toContain("@effect/platform")
    expect(indexDts).not.toContain("Effect.Effect")
    expect(indexDts).not.toContain("Stream.Stream")
    expect(indexDts).not.toContain("Layer.Layer")

    // Also inspect direct relative modules re-exported by index.d.ts
    const matches = [...indexDts.matchAll(/from\s+"(\.[^"]+)"/g)]
    for (const match of matches) {
      const rel = match[1]
      if (!rel) {
        continue
      }
      const dtsPath = join(pkgRoot, "dist", rel.replace(/\.js$/, ".d.ts").replace(/\.ts$/, ".d.ts"))
      const content = readFileSync(dtsPath, "utf8")
      expect(content).not.toContain('from "effect"')
      expect(content).not.toContain("@effect/platform")
    }
  })

  test("root exports expose runtime symbols cleanly", async () => {
    const root = await import("../../src/index.ts")
    expect(typeof root.ai.request).toBe("function")
    expect(typeof root.ai.text).toBe("function")
    expect(typeof root.ai.generate).toBe("function")
    expect(typeof root.ai.stream).toBe("function")
    expect(typeof root.AI.make).toBe("function")
    expect(typeof root.Message.text).toBe("function")
    expect(typeof root.Secret.make).toBe("function")
    expect(typeof root.AIError).toBe("function")
    // Keep unused type imports referenced cleanly
    type _Check = readonly [typeof AI, typeof Message, typeof AIError, typeof Secret]
  })
})
