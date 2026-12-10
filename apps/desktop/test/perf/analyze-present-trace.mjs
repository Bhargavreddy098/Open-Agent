#!/usr/bin/env bun
/**
 * Native input -> presented-frame latency analyzer for the OpenAgent desktop (Feature 008).
 *
 * Consumes a WPR trace dumped by `tracerpt -of CSV`, the harness input log, the clock anchor
 * and the fixture integrity journal, then computes per-character latency from OS input to the
 * first compositor-presented frame at or after that input.
 *
 * Deliberate constraints (see specs/008-desktop-brand-foundation/baseline.md):
 *  - Presentation timing must come from real compositor/present ETW events. DOM mutation,
 *    React render callbacks, requestAnimationFrame and synthetic dispatchEvent timestamps are
 *    never accepted as substitutes.
 *  - If the trace contains no usable present events, or too few inputs can be resolved, the
 *    analyzer exits non-zero and labels the run UNVALIDATED. It never emits a number it cannot
 *    justify.
 */

import { readFileSync, writeFileSync } from "node:fs"

const argv = process.argv.slice(2)
const arg = (name, fallback = undefined) => {
  const index = argv.indexOf(`--${name}`)
  if (index === -1) return fallback
  return argv[index + 1] ?? fallback
}

const tracePath = arg("trace")
const inputsPath = arg("inputs")
const anchorPath = arg("anchor")
const fixturePath = arg("fixture")
const phase = arg("phase", "baseline")
const outPath = arg("out")

const fail = (code, message, detail) => {
  const payload = {
    verdict: "UNVALIDATED",
    phase,
    reason: message,
    detail: detail ?? null,
    generatedAt: new Date().toISOString(),
  }
  if (outPath) writeFileSync(outPath, `${JSON.stringify(payload, null, 2)}\n`)
  process.stderr.write(`UNVALIDATED: ${message}\n`)
  if (detail) process.stderr.write(`${JSON.stringify(detail, null, 2)}\n`)
  process.exit(code)
}

if (!tracePath || !inputsPath || !anchorPath || !outPath) {
  fail(1, "usage: --trace <csv> --inputs <jsonl> --anchor <json> --out <json> [--fixture <jsonl>] [--phase baseline|candidate]")
}

// ---------------------------------------------------------------------------------------------
// Minimal RFC4180 CSV reader (tracerpt quotes messages containing commas/newlines)
// ---------------------------------------------------------------------------------------------
function parseCsv(text) {
  const rows = []
  let row = []
  let field = ""
  let quoted = false
  for (let i = 0; i < text.length; i += 1) {
    const ch = text[i]
    if (quoted) {
      if (ch === '"') {
        if (text[i + 1] === '"') { field += '"'; i += 1 } else { quoted = false }
      } else field += ch
      continue
    }
    if (ch === '"') { quoted = true; continue }
    if (ch === ",") { row.push(field); field = ""; continue }
    if (ch === "\r") continue
    if (ch === "\n") { row.push(field); rows.push(row); row = []; field = ""; continue }
    field += ch
  }
  if (field.length > 0 || row.length > 0) { row.push(field); rows.push(row) }
  return rows
}

// ---------------------------------------------------------------------------------------------
// Load inputs
// ---------------------------------------------------------------------------------------------
const anchor = JSON.parse(readFileSync(anchorPath, "utf8"))
const inputs = readFileSync(inputsPath, "utf8")
  .split(/\r?\n/)
  .filter((line) => line.trim().length > 0)
  .map((line) => JSON.parse(line))

if (inputs.length === 0) fail(2, "input log is empty; no keystrokes were injected")

// Timestamps are carried in .NET UTC ticks (100ns). Normalize everything to milliseconds.
const TICKS_PER_MS = 10000

const loadFixtureEvents = () => {
  if (!fixturePath) return []
  try {
    return readFileSync(fixturePath, "utf8")
      .split(/\r?\n/)
      .filter((line) => line.trim().length > 0)
      .map((line) => JSON.parse(line))
  } catch {
    return []
  }
}
const fixtureEvents = loadFixtureEvents()

// ---------------------------------------------------------------------------------------------
// Read the trace and classify events
// ---------------------------------------------------------------------------------------------
const csvText = readFileSync(tracePath, "utf8")
const rows = parseCsv(csvText)
if (rows.length < 2) fail(3, "trace CSV has no data rows", { rows: rows.length })

const header = rows[0].map((h) => h.trim().toLowerCase())
const columnIndex = (...names) => {
  for (const name of names) {
    const index = header.indexOf(name.toLowerCase())
    if (index !== -1) return index
  }
  return -1
}

const providerCol = columnIndex("provider name", "provider")
const eventCol = columnIndex("event name", "opcode name", "opcode", "task name", "task")
const messageCol = columnIndex("message", "payload")
const clockTimeCol = columnIndex("clock-time", "clock time")
const timestampCol = columnIndex("timestamp", "time stamp")

if (providerCol === -1) fail(4, "could not locate a Provider column in the trace CSV", { header })
if (clockTimeCol === -1 && timestampCol === -1) {
  fail(5, "could not locate a timestamp column in the trace CSV", { header })
}

const PRESENT_PROVIDER = /dxgi|dwm|dcomp|directcomposition|win32k|graphics/i
const PRESENT_EVENT = /present|flip|frame/i
const INPUT_PROVIDER = /win32k|input|hid/i
const INPUT_EVENT = /key|input/i

/** Wall-clock ticks (UTC, 100ns) from a tracerpt Clock-Time string like "12/9/2026 19:02:31.1234567". */
function clockTimeToTicks(value) {
  const match = /^(\d{1,2})\/(\d{1,2})\/(\d{4})\s+(\d{1,2}):(\d{2}):(\d{2})(?:\.(\d{1,7}))?/.exec(value.trim())
  if (!match) return null
  const [, mo, da, yr, hh, mm, ss, frac] = match
  const ms = Number((frac ?? "").padEnd(3, "0").slice(0, 3) || 0)
  const date = Date.UTC(Number(yr), Number(mo) - 1, Number(da), Number(hh), Number(mm), Number(ss), ms)
  return date * TICKS_PER_MS
}

const presentEvents = []
const traceInputEvents = []

for (let r = 1; r < rows.length; r += 1) {
  const row = rows[r]
  if (row.length <= providerCol) continue
  const provider = row[providerCol] ?? ""
  const eventName = eventCol === -1 ? "" : (row[eventCol] ?? "")
  const message = messageCol === -1 ? "" : (row[messageCol] ?? "")
  const haystack = `${provider} ${eventName} ${message}`

  let ticks = null
  if (timestampCol !== -1) {
    const raw = (row[timestampCol] ?? "").trim()
    if (/^\d+$/.test(raw)) ticks = Number(raw)
  }
  if (ticks === null && clockTimeCol !== -1) {
    ticks = clockTimeToTicks(row[clockTimeCol] ?? "")
  }
  if (ticks === null) continue

  if (PRESENT_PROVIDER.test(provider) && PRESENT_EVENT.test(haystack)) {
    presentEvents.push({ ticks, provider, eventName })
    continue
  }
  if (INPUT_PROVIDER.test(provider) && INPUT_EVENT.test(haystack)) {
    traceInputEvents.push({ ticks, provider, eventName })
  }
}

presentEvents.sort((a, b) => a.ticks - b.ticks)
traceInputEvents.sort((a, b) => a.ticks - b.ticks)

if (presentEvents.length === 0) {
  fail(6, "no compositor present/flip events found in the trace; presentation timing cannot be established", {
    hint: "Confirm the GPU profile was active and that the app rendered to screen during the capture.",
    scannedRows: rows.length - 1,
  })
}

// Input timestamps: prefer kernel input events when present, otherwise the harness injection
// timestamps (conservative: they precede OS processing, so latency is not understated).
const inputSource = traceInputEvents.length >= inputs.length ? "etw-win32k" : "harness-injection"
const eventTicks = inputSource === "etw-win32k"
  ? traceInputEvents.slice(0, inputs.length).map((e) => e.ticks)
  : inputs.map((i) => i.wallUtcTicks)

// ---------------------------------------------------------------------------------------------
// Correlate: first presented frame at or after each input
// ---------------------------------------------------------------------------------------------
const latencies = []
const unresolved = []
const presentTicks = presentEvents.map((e) => e.ticks)

for (let i = 0; i < eventTicks.length; i += 1) {
  const inputTicks = eventTicks[i]
  let lo = 0
  let hi = presentTicks.length - 1
  let candidate = -1
  while (lo <= hi) {
    const mid = (lo + hi) >> 1
    if (presentTicks[mid] >= inputTicks) { candidate = mid; hi = mid - 1 } else { lo = mid + 1 }
  }
  if (candidate === -1) { unresolved.push(i); continue }
  latencies.push({
    index: inputs[i].index,
    char: inputs[i].char,
    latencyMs: Number(((presentTicks[candidate] - inputTicks) / TICKS_PER_MS).toFixed(3)),
  })
}

if (latencies.length < Math.ceil(eventTicks.length * 0.9)) {
  fail(7, "too few inputs could be resolved to a presented frame", {
    resolved: latencies.length,
    total: eventTicks.length,
    unresolved: unresolved.length,
    inputSource,
  })
}

// ---------------------------------------------------------------------------------------------
// Percentiles (nearest-rank) and freeze detection
// ---------------------------------------------------------------------------------------------
const sorted = [...latencies].map((l) => l.latencyMs).sort((a, b) => a - b)
const nearestRank = (p) => {
  const rank = Math.ceil((p / 100) * sorted.length)
  return sorted[Math.min(Math.max(rank - 1, 0), sorted.length - 1)]
}

const inputWindowStart = eventTicks[0]
const inputWindowEnd = eventTicks[eventTicks.length - 1]
let freezeCount = 0
let maxPresentGapMs = 0
for (let i = 1; i < presentTicks.length; i += 1) {
  if (presentTicks[i] < inputWindowStart || presentTicks[i - 1] > inputWindowEnd) continue
  const gapMs = (presentTicks[i] - presentTicks[i - 1]) / TICKS_PER_MS
  if (gapMs > maxPresentGapMs) maxPresentGapMs = gapMs
  if (gapMs > 250) freezeCount += 1
}

// ---------------------------------------------------------------------------------------------
// Integrity from the fixture journal
// ---------------------------------------------------------------------------------------------
const complete = fixtureEvents.find((e) => e.event === "stream-complete")
const cancelled = fixtureEvents.find((e) => e.event === "stream-cancelled")
const typedOrderVerified =
  inputs.every((input, i) => input.sent === true && input.index === i)
const streamCompleted = Boolean(complete) && !cancelled

const p95 = nearestRank(95)
const ceilingMs = Number(Math.min(100, p95 * 1.1).toFixed(3))

const result = {
  verdict: "VALIDATED",
  phase,
  generatedAt: new Date().toISOString(),
  inputSource,
  sampleCount: {
    injected: inputs.length,
    resolved: latencies.length,
    unresolved: unresolved.length,
  },
  latencyMs: {
    p50: nearestRank(50),
    p95,
    max: sorted[sorted.length - 1],
    min: sorted[0],
  },
  gate: {
    absoluteCeilingMs: 100,
    baselineMultiplier: 1.1,
    ceilingMs,
    expression: "candidate p95 <= min(100, baseline p95 * 1.10)",
    note: phase === "baseline"
      ? "This p95 is the baseline; the value above is the ceiling a candidate must meet."
      : "Compare against the recorded baseline p95 ceiling.",
  },
  integrity: {
    typedOrderVerified,
    streamCompleted,
    streamCancelled: Boolean(cancelled),
    deltasEmitted: complete?.deltasEmitted ?? cancelled?.deltasEmitted ?? 0,
    freezeCount,
    maxPresentGapMs: Number(maxPresentGapMs.toFixed(3)),
  },
  evidence: {
    presentEvents: presentEvents.length,
    traceInputEvents: traceInputEvents.length,
    traceRows: rows.length - 1,
  },
  anchor: {
    qpcFrequencyHz: anchor.qpcFrequencyHz,
    wallClockUtcAtAnchor: anchor.wallClockUtcAtAnchor,
  },
}

writeFileSync(outPath, `${JSON.stringify(result, null, 2)}\n`)

if (!streamCompleted) {
  process.stderr.write("WARNING: fixture journal does not show a completed stream; the workload did not run to its terminal event.\n")
}
if (!typedOrderVerified) {
  process.stderr.write("WARNING: typed character order could not be verified for every input.\n")
}

process.stdout.write(`${JSON.stringify(result.latencyMs)} ceiling=${ceilingMs}ms source=${inputSource} presented=${presentEvents.length}\n`)
