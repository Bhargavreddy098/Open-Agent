import { describe, expect, test } from "bun:test"
import { mkdtempSync, writeFileSync, readFileSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"

const analyzer = join(import.meta.dir, "perf", "analyze-present-trace.mjs")

interface Harness {
  tracePath: string
  inputsPath: string
  anchorPath: string
  fixturePath: string
  outPath: string
  dir: string
}

const TICKS_PER_MS = 10_000

/**
 * Synthetic trace with a hand-verifiable distribution.
 *
 * Presents sit on a 10 ms grid (dense enough that no gap exceeds the 250 ms freeze
 * threshold). 100 inputs are placed 160 ms apart — realistic cadence — alternating
 * between offset 9 and offset 8 within each 10 ms slot, so 50 inputs have latency
 * exactly 1 ms and 50 have exactly 2 ms.
 *
 * Sorted latencies: 50 x 1 then 50 x 2.
 *   p50 -> nearest-rank ceil(0.50 * 100) = 50  -> index 49 -> 1
 *   p95 -> nearest-rank ceil(0.95 * 100) = 95  -> index 94 -> 2
 *   max -> 2, min -> 1
 */
const buildHarness = (options: { withPresentEvents: boolean }): Harness => {
  const dir = mkdtempSync(join(tmpdir(), "openagent-perf-"))

  const INPUT_COUNT = 100
  const CADENCE_MS = 160
  const GRID_MS = 10
  const lastInputMs = (INPUT_COUNT - 1) * CADENCE_MS + 9
  const gridCount = Math.ceil(lastInputMs / GRID_MS) + 2

  const presentRows = options.withPresentEvents
    ? Array.from({ length: gridCount }, (_, index) => {
        const presentMs = index * GRID_MS
        return `Microsoft-Windows-DXGI,Present,${presentMs * TICKS_PER_MS}`
      })
    : []

  const tracePath = join(dir, "trace.csv")
  writeFileSync(
    tracePath,
    ["Provider Name,Event Name,TimeStamp", ...presentRows].join("\n") + "\n",
  )

  const inputs = Array.from({ length: INPUT_COUNT }, (_, index) => {
    // Even index ends in 9 -> next 10 ms boundary is 1 ms away.
    // Odd index ends in 8 -> 2 ms away.
    const inputMs = index * CADENCE_MS + (index % 2 === 0 ? 9 : 8)
    return {
      index,
      char: String.fromCharCode(97 + (index % 26)),
      qpcTicks: inputMs * 1000,
      qpcOffsetMs: inputMs,
      wallUtcTicks: inputMs * TICKS_PER_MS,
      sent: true,
    }
  })

  const inputsPath = join(dir, "input-events.jsonl")
  writeFileSync(inputsPath, inputs.map((input) => JSON.stringify(input)).join("\n") + "\n")

  const anchorPath = join(dir, "clock-anchor.json")
  writeFileSync(
    anchorPath,
    JSON.stringify({ qpcFrequencyHz: 10_000_000, wallClockUtcAtAnchor: "2026-12-09T00:00:00.000Z" }),
  )

  const fixturePath = join(dir, "fixture-events.jsonl")
  writeFileSync(
    fixturePath,
    `${JSON.stringify({ event: "stream-start", deltaCount: 1000 })}\n` +
      `${JSON.stringify({ event: "stream-complete", deltasEmitted: 1000, terminal: "finish" })}\n`,
  )

  return { tracePath, inputsPath, anchorPath, fixturePath, outPath: join(dir, "result.json"), dir }
}

const runAnalyzer = (harness: Harness): { exitCode: number; stderr: string } => {
  const proc = Bun.spawnSync([
    "bun",
    analyzer,
    "--trace", harness.tracePath,
    "--inputs", harness.inputsPath,
    "--anchor", harness.anchorPath,
    "--fixture", harness.fixturePath,
    "--phase", "baseline",
    "--out", harness.outPath,
  ])
  return { exitCode: proc.exitCode ?? -1, stderr: proc.stderr.toString() }
}

describe("native present-trace analyzer", () => {
  test("computes nearest-rank p50/p95/max from input-to-presented-frame correlation", () => {
    const harness = buildHarness({ withPresentEvents: true })
    try {
      const { exitCode } = runAnalyzer(harness)
      expect(exitCode).toBe(0)

      const result = JSON.parse(readFileSync(harness.outPath, "utf8"))
      expect(result.verdict).toBe("VALIDATED")
      expect(result.inputSource).toBe("harness-injection")
      expect(result.sampleCount.injected).toBe(100)
      expect(result.sampleCount.resolved).toBe(100)

      // 50 inputs at 1 ms and 50 at 2 ms.
      expect(result.latencyMs.min).toBe(1)
      expect(result.latencyMs.p50).toBe(1)
      expect(result.latencyMs.p95).toBe(2)
      expect(result.latencyMs.max).toBe(2)

      // Ceiling is min(100, p95 * 1.1) = 2 * 1.1.
      expect(result.gate.ceilingMs).toBe(2.2)

      expect(result.integrity.typedOrderVerified).toBe(true)
      expect(result.integrity.streamCompleted).toBe(true)
      expect(result.integrity.deltasEmitted).toBe(1000)
      expect(result.integrity.freezeCount).toBe(0)
    } finally {
      rmSync(harness.dir, { recursive: true, force: true })
    }
  })

  test("refuses to emit a p95 when the trace has no compositor present events", () => {
    const harness = buildHarness({ withPresentEvents: false })
    try {
      const { exitCode, stderr } = runAnalyzer(harness)
      expect(exitCode).not.toBe(0)
      expect(stderr).toContain("UNVALIDATED")

      const result = JSON.parse(readFileSync(harness.outPath, "utf8"))
      expect(result.verdict).toBe("UNVALIDATED")
      expect(result.latencyMs).toBeUndefined()
    } finally {
      rmSync(harness.dir, { recursive: true, force: true })
    }
  })
})
