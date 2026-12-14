#!/usr/bin/env bun
/**
 * @file Architecture check CLI entry point (013 T016).
 *
 * Wires: loadConfig -> resolveImports -> evaluateRules -> detectCycles -> buildReport.
 * No network, credential, Docker, or running-sidecar dependency.
 */

import { loadConfig } from './config.ts'
import { detectCycles } from './graph.ts'
import { buildReport, formatHuman, type ArchitectureViolation, type CheckReport, type ExceptionApplied, type SkippedTarget } from './report.ts'
import { resolveImports } from './resolve.ts'
import { evaluateRules } from './rules.ts'

export type { CheckReport } from './report.ts'

export function checkArchitecture(root: string, _json: boolean): CheckReport {
  const start = performance.now()
  const loaded = loadConfig(root)
  const violations: ArchitectureViolation[] = [...loaded.violations]
  const skippedTargets: SkippedTarget[] = [...loaded.skippedTargets]
  const exceptionsApplied: ExceptionApplied[] = []

  let filesAnalyzed = 0
  let edgesAnalyzed = 0
  let cyclesCount = 0

  if (loaded.config) {
    const resolved = resolveImports(loaded.config)
    filesAnalyzed = resolved.files.length
    edgesAnalyzed = resolved.edges.length
    violations.push(...resolved.violations)

    const ruleResult = evaluateRules(loaded.config, resolved.edges, resolved.files)
    violations.push(...ruleResult.violations)
    exceptionsApplied.push(...ruleResult.exceptionsApplied)

    const cycleResult = detectCycles(loaded.config, resolved.edges)
    cyclesCount = cycleResult.cycles.length
    violations.push(...cycleResult.violations)
  }

  const durationMs = Math.max(0, Math.round(performance.now() - start))
  return buildReport({
    violations,
    skippedTargets,
    exceptionsApplied,
    filesAnalyzed,
    edgesAnalyzed,
    cycles: cyclesCount,
    durationMs,
  })
}

if (import.meta.main) {
  const rootArg = process.argv.findIndex((a) => a === '--root' || a.startsWith('--root='))
  let root = process.cwd()
  if (rootArg !== -1) {
    const a = process.argv[rootArg]
    if (a === undefined) {
      root = process.cwd()
    } else if (a.startsWith('--root=')) {
      root = a.slice('--root='.length)
    } else {
      root = process.argv[rootArg + 1] ?? process.cwd()
    }
  }

  const json = process.argv.includes('--json')
  const report = checkArchitecture(root, json)

  if (json) {
    console.log(JSON.stringify(report, null, 2))
  } else {
    console.log(formatHuman(report))
  }

  process.exit(report.exitCode)
}
