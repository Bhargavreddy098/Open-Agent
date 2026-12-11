/**
 * @file Violation report rendering: ArchitectureViolation + CheckReport,
 * deterministic sorting, human and --json output.
 *
 * Contract: specs/010-architecture-boundaries/contracts/architecture-rules.md §4-§6.
 */

export type Severity = 'fatal' | 'advisory'

export interface EdgeRecord {
  fromLayer: string
  toLayerOrClass: string
  specifier: string
  kind: string
}

export interface ArchitectureViolation {
  ruleId: string
  severity: Severity
  file: string | null
  line: number | null
  edge: EdgeRecord | null
  message: string
  remediation: string
}

export interface SkippedTarget {
  path: string
  reason: string
}

export interface ExceptionApplied {
  ruleId: string
  path: string
  reason: string
}

export interface CheckCounts {
  fatal: number
  advisory: number
  filesAnalyzed: number
  edgesAnalyzed: number
  cycles: number
}

export interface CheckReport {
  violations: ArchitectureViolation[]
  skippedTargets: SkippedTarget[]
  exceptionsApplied: ExceptionApplied[]
  counts: CheckCounts
  durationMs: number
  exitCode: 0 | 1
}

export interface ViolationInput {
  ruleId: string
  severity?: Severity
  file?: string | null
  line?: number | null
  edge?: EdgeRecord | null
  message: string
  remediation: string
}

/** Every violation is constructed here: no anonymous violation is representable. */
export function makeViolation(input: ViolationInput): ArchitectureViolation {
  if (!input.ruleId || input.ruleId.trim().length === 0) {
    throw new Error('makeViolation: ruleId is required (no anonymous violation)')
  }
  return {
    ruleId: input.ruleId,
    severity: input.severity ?? 'fatal',
    file: input.file ?? null,
    line: input.line ?? null,
    edge: input.edge ?? null,
    message: input.message,
    remediation: input.remediation,
  }
}

/** Fatal first, then advisory; each sorted by file, line, ruleId (stable, locale-independent). */
export function sortViolations(violations: ArchitectureViolation[]): ArchitectureViolation[] {
  const cmp = (a: string, b: string): number => (a < b ? -1 : a > b ? 1 : 0)
  return [...violations].sort((a, b) => {
    if (a.severity !== b.severity) return a.severity === 'fatal' ? -1 : 1
    const fileCmp = cmp(a.file ?? '', b.file ?? '')
    if (fileCmp !== 0) return fileCmp
    const lineCmp = (a.line ?? 0) - (b.line ?? 0)
    if (lineCmp !== 0) return lineCmp
    return cmp(a.ruleId, b.ruleId)
  })
}

export function buildReport(input: {
  violations: ArchitectureViolation[]
  skippedTargets?: SkippedTarget[]
  exceptionsApplied?: ExceptionApplied[]
  filesAnalyzed: number
  edgesAnalyzed: number
  cycles: number
  durationMs: number
}): CheckReport {
  const violations = sortViolations(input.violations)
  const fatal = violations.filter((v) => v.severity === 'fatal').length
  const advisory = violations.length - fatal
  return {
    violations,
    skippedTargets: input.skippedTargets ?? [],
    exceptionsApplied: input.exceptionsApplied ?? [],
    counts: { fatal, advisory, filesAnalyzed: input.filesAnalyzed, edgesAnalyzed: input.edgesAnalyzed, cycles: input.cycles },
    durationMs: input.durationMs,
    exitCode: fatal > 0 ? 1 : 0,
  }
}

/** Human format: `<file>:<line> [<ruleId>] <message>` + edge/import/remediation lines. */
export function formatHuman(report: CheckReport): string {
  const lines: string[] = []
  for (const v of report.violations) {
    const file = v.file ?? '(repository)'
    const line = v.line ?? 0
    lines.push(`${file}:${line} [${v.ruleId}] ${v.message}`)
    if (v.edge) {
      lines.push(`  edge: ${v.edge.fromLayer} -> ${v.edge.toLayerOrClass}`)
      lines.push(`  import: "${v.edge.specifier}" (${v.edge.kind})`)
    }
    lines.push(`  remediation: ${v.remediation}`)
  }
  for (const s of report.skippedTargets) {
    lines.push(`skipped: ${s.path} (${s.reason})`)
  }
  for (const e of report.exceptionsApplied) {
    lines.push(`EXCEPTION-APPLIED: ${e.ruleId} at ${e.path} (${e.reason})`)
  }
  const c = report.counts
  lines.push(
    `counts: fatal=${c.fatal} advisory=${c.advisory} filesAnalyzed=${c.filesAnalyzed} edgesAnalyzed=${c.edgesAnalyzed} cycles=${c.cycles} durationMs=${report.durationMs} exitCode=${report.exitCode}`,
  )
  return lines.join('\n')
}
