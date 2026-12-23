#!/usr/bin/env node
// Variance-based regression gate for the Phase 0.4 benchmark baseline.
//
// Zero dependencies, Node >= 18 ESM. Run from the repository root:
//
//   node scripts/bench/gate.mjs [--current <json>] [--baseline <json>] [--record]
//
// Defaults:
//   --current   target/bench/baseline.json          (written by the bench)
//   --baseline  scripts/bench/baseline-recorded.json (recorded on known hardware)
//
// Rule (documented in docs/development/benchmarks.md):
//   delta_ms        = current.median_ms - baseline.median_ms
//   combined_sigma  = sqrt(baseline.stddev_ms^2 + current.stddev_ms^2)
//   REVIEW when delta_ms > K * combined_sigma   (K = 3, one-sided)
//   Zero-variance guard: when both stddevs are exactly 0 (combined_sigma === 0),
//   any positive delta_ms is flagged. No fixed latency threshold or percentage
//   is invented; the comparison is entirely against measured run variance.
//
// Exit codes: 0 = no case flagged, 1 = at least one case flagged for review,
//             2 = usage or input error (missing/mismatched/invalid document).

import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";

/** Standard deviations above the baseline median before a case is flagged. */
const K = 3;
const DEFAULT_CURRENT = "target/bench/baseline.json";
const DEFAULT_BASELINE = "scripts/bench/baseline-recorded.json";

class InputError extends Error {}

const parseArgs = (argv) => {
  const options = { current: DEFAULT_CURRENT, baseline: DEFAULT_BASELINE, record: false, help: false };
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === "--record") {
      options.record = true;
    } else if (arg === "--help" || arg === "-h") {
      options.help = true;
    } else if (arg === "--current" || arg === "--baseline") {
      const value = argv[++i];
      if (!value || value.startsWith("--")) {
        throw new InputError(`${arg} requires a path argument`);
      }
      options[arg.slice(2)] = value;
    } else if (arg.startsWith("--current=") || arg.startsWith("--baseline=")) {
      const [key, ...rest] = arg.slice(2).split("=");
      const value = rest.join("=");
      if (!value) throw new InputError(`--${key} requires a path argument`);
      options[key] = value;
    } else {
      throw new InputError(`unknown argument "${arg}" (try --help)`);
    }
  }
  return options;
};

const usage = `Usage: node scripts/bench/gate.mjs [--current <json>] [--baseline <json>] [--record]

  --current <json>   bench output to check (default: ${DEFAULT_CURRENT})
  --baseline <json>  recorded baseline to compare against (default: ${DEFAULT_BASELINE})
  --record           copy --current to --baseline and print what was recorded

Compare mode exits 0 when no case is flagged, 1 when a case is flagged for review
(current.median_ms - baseline.median_ms > ${K} * sqrt(baseline.stddev_ms^2 + current.stddev_ms^2)),
and 2 on usage or input errors.`;

const isFiniteNonNegative = (value) => typeof value === "number" && Number.isFinite(value) && value >= 0;

const validateDocument = (doc, label) => {
  if (!doc || typeof doc !== "object" || Array.isArray(doc)) {
    throw new InputError(`${label}: expected a JSON object`);
  }
  if (doc.schema !== 1) {
    throw new InputError(`${label}: unsupported schema ${JSON.stringify(doc.schema)} (expected 1)`);
  }
  if (!Array.isArray(doc.cases) || doc.cases.length === 0) {
    throw new InputError(`${label}: "cases" must be a non-empty array`);
  }
  const seen = new Set();
  for (const [index, entry] of doc.cases.entries()) {
    const where = `${label}: cases[${index}]`;
    if (!entry || typeof entry !== "object" || Array.isArray(entry)) {
      throw new InputError(`${where}: expected an object`);
    }
    if (typeof entry.name !== "string" || entry.name.trim() === "") {
      throw new InputError(`${where}: "name" must be a non-empty string`);
    }
    if (seen.has(entry.name)) {
      throw new InputError(`${where}: duplicate case name "${entry.name}"`);
    }
    seen.add(entry.name);
    if (!isFiniteNonNegative(entry.median_ms)) {
      throw new InputError(`${where} ("${entry.name}"): "median_ms" must be a finite number >= 0`);
    }
    if (!isFiniteNonNegative(entry.stddev_ms)) {
      throw new InputError(`${where} ("${entry.name}"): "stddev_ms" must be a finite number >= 0`);
    }
    if (entry.samples_ms !== undefined) {
      if (!Array.isArray(entry.samples_ms) || !entry.samples_ms.every(isFiniteNonNegative)) {
        throw new InputError(`${where} ("${entry.name}"): "samples_ms" must be an array of finite numbers >= 0`);
      }
    }
  }
  return doc;
};

const loadDocument = (filePath, label) => {
  let text;
  try {
    text = readFileSync(filePath, "utf8");
  } catch (err) {
    throw new InputError(`${label}: cannot read ${filePath}: ${err.message}`);
  }
  let doc;
  try {
    doc = JSON.parse(text);
  } catch (err) {
    throw new InputError(`${label}: ${filePath} is not valid JSON: ${err.message}`);
  }
  return { doc: validateDocument(doc, `${label} (${filePath})`), text };
};

const fmt = (value, digits) => (Number.isFinite(value) ? value.toFixed(digits) : "inf");
const pad = (text, width, right = false) => (right ? String(text).padStart(width) : String(text).padEnd(width));

const summarizeDoc = (doc) =>
  doc.cases.map((entry) => `${entry.name} median=${entry.median_ms}ms stddev=${entry.stddev_ms}ms`).join(", ");

const record = (currentPath, baselinePath) => {
  const { doc, text } = loadDocument(currentPath, "current");
  const parent = dirname(baselinePath);
  mkdirSync(parent, { recursive: true });
  writeFileSync(baselinePath, text, "utf8");
  console.log(`bench-gate: recorded ${doc.cases.length} case(s) from ${currentPath} -> ${baselinePath}`);
  for (const entry of doc.cases) {
    console.log(`  ${pad(entry.name, 28)} median=${pad(entry.median_ms, 12, true)}ms  stddev=${pad(entry.stddev_ms, 10, true)}ms  samples=${entry.samples_ms?.length ?? 0}`);
  }
  const machine = doc.machine ? `${doc.machine.os ?? "?"}/${doc.machine.arch ?? "?"}` : "unknown";
  console.log(`  machine=${machine}${doc.machine?.logical_cpus ? ` cpus=${doc.machine.logical_cpus}` : ""}`);
  return 0;
};

const compare = (currentPath, baselinePath) => {
  const baseline = loadDocument(baselinePath, "baseline").doc;
  if (!existsSync(currentPath)) {
    throw new InputError(
      `current: ${currentPath} does not exist; run "cargo bench -j 1 -p openagent-runtime --bench baseline" first`,
    );
  }
  const current = loadDocument(currentPath, "current").doc;

  const baselineNames = baseline.cases.map((entry) => entry.name);
  const currentNames = current.cases.map((entry) => entry.name);
  const baselineSet = new Set(baselineNames);
  const currentSet = new Set(currentNames);
  const missing = baselineNames.filter((name) => !currentSet.has(name));
  const extra = currentNames.filter((name) => !baselineSet.has(name));
  if (missing.length > 0 || extra.length > 0) {
    const parts = [];
    if (missing.length > 0) parts.push(`missing from current: ${missing.join(", ")}`);
    if (extra.length > 0) parts.push(`not in baseline: ${extra.join(", ")}`);
    throw new InputError(`case sets differ (${parts.join("; ")}); re-record the baseline with --record`);
  }

  console.log(`bench-gate: current=${currentPath} baseline=${baselinePath}`);
  const baseMachine = baseline.machine ? `${baseline.machine.os}/${baseline.machine.arch}` : "unknown";
  const curMachine = current.machine ? `${current.machine.os}/${current.machine.arch}` : "unknown";
  if (baseMachine !== curMachine) {
    console.log(`note: machine differs (baseline ${baseMachine}, current ${curMachine}); compare only on like hardware or re-record`);
  }
  console.log(
    `rule: REVIEW when current.median_ms - baseline.median_ms > ${K} * sqrt(baseline.stddev_ms^2 + current.stddev_ms^2) ` +
      "(zero-variance guard: any positive delta when both stddevs are 0)",
  );
  console.log("");
  console.log(
    `${pad("case", 28)} ${pad("base_med_ms", 12, true)} ${pad("cur_med_ms", 12, true)} ${pad("delta_ms", 10, true)} ${pad("delta_%", 9, true)} ${pad("sigma_ms", 9, true)} ${pad("sigma_x", 8, true)}  verdict`,
  );
  console.log("-".repeat(106));

  let flagged = 0;
  for (const base of baseline.cases) {
    const cur = current.cases.find((entry) => entry.name === base.name);
    const deltaMs = cur.median_ms - base.median_ms;
    const deltaPct = base.median_ms > 0 ? (deltaMs / base.median_ms) * 100 : null;
    const combinedSigma = Math.hypot(base.stddev_ms, cur.stddev_ms);
    let sigmaMultiple;
    let verdict;
    if (combinedSigma > 0) {
      sigmaMultiple = deltaMs / combinedSigma;
      verdict = deltaMs > K * combinedSigma ? "REVIEW" : "PASS";
    } else {
      sigmaMultiple = deltaMs > 0 ? Number.POSITIVE_INFINITY : 0;
      verdict = deltaMs > 0 ? "REVIEW" : "PASS";
    }
    if (verdict === "REVIEW") flagged++;
    const pctText = deltaPct === null ? "n/a" : `${deltaPct >= 0 ? "+" : ""}${deltaPct.toFixed(1)}%`;
    console.log(
      `${pad(base.name, 28)} ${pad(fmt(base.median_ms, 4), 12, true)} ${pad(fmt(cur.median_ms, 4), 12, true)} ` +
        `${pad(`${deltaMs >= 0 ? "+" : ""}${fmt(deltaMs, 4)}`, 10, true)} ${pad(pctText, 9, true)} ` +
        `${pad(fmt(combinedSigma, 4), 9, true)} ${pad(fmt(sigmaMultiple, 2), 8, true)}  ${verdict}`,
    );
  }

  console.log("");
  console.log(`${baseline.cases.length} case(s): ${baseline.cases.length - flagged} PASS, ${flagged} REVIEW`);
  if (flagged > 0) {
    console.log(`gate: REVIEW (${flagged} case(s) flagged for review; re-run the bench and inspect before re-recording)`);
    return 1;
  }
  console.log("gate: PASS (no case flagged for review)");
  return 0;
};

const main = () => {
  const options = parseArgs(process.argv.slice(2));
  if (options.help) {
    console.log(usage);
    return 0;
  }
  const currentPath = resolve(process.cwd(), options.current);
  const baselinePath = resolve(process.cwd(), options.baseline);
  if (options.record) {
    return record(currentPath, baselinePath);
  }
  return compare(currentPath, baselinePath);
};

try {
  process.exitCode = main();
} catch (err) {
  if (err instanceof InputError) {
    console.error(`bench-gate: error: ${err.message}`);
    process.exitCode = 2;
  } else {
    console.error(`bench-gate: unexpected error: ${err?.stack ?? err}`);
    process.exitCode = 2;
  }
}
