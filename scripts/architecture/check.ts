#!/usr/bin/env bun
/**
 * @file Architecture check CLI entry point (placeholder skeleton).
 *
 * Wires: enumerate -> resolve -> classify -> assert rules -> detect cycles
 *        -> validate governance -> emit report.
 *
 * This skeleton (T008) typechecks cleanly on the empty tree. Real
 * implementation lands in T012-T016. No network, credential, Docker, or
 * running-sidecar dependency.
 */

export interface CheckReport {
  violations: Array<{ ruleId: string; severity: string; file: string | null; line: number | null; edge: unknown; message: string; remediation: string }>
  skippedTargets: Array<{ path: string; reason: string }>
  exceptionsApplied: Array<{ ruleId: string; path: string; reason: string }>
  counts: { fatal: number; advisory: number; filesAnalyzed: number; edgesAnalyzed: number; cycles: number }
  durationMs: number
  exitCode: 0 | 1
}

const EMPTY_REPORT: CheckReport = {
  violations: [],
  skippedTargets: [],
  exceptionsApplied: [],
  counts: { fatal: 0, advisory: 0, filesAnalyzed: 0, edgesAnalyzed: 0, cycles: 0 },
  durationMs: 0,
  exitCode: 0,
}

export function checkArchitecture(_root: string, _json: boolean): CheckReport {
  return { ...EMPTY_REPORT }
}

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
  console.log(
    `Architecture check: ${report.counts.fatal} fatal, ${report.counts.advisory} advisory, ${report.counts.cycles} cycles`,
  )
  console.log(
    `filesAnalyzed=${report.counts.filesAnalyzed} edgesAnalyzed=${report.counts.edgesAnalyzed} durationMs=${report.durationMs}`,
  )
}

process.exit(report.exitCode)
