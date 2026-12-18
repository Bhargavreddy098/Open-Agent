import { afterEach, describe, expect, test } from 'bun:test'
import { cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { checkArchitecture } from './check.ts'
import { formatHuman, type ArchitectureViolation } from './report.ts'
import { validateCargoMetadataPackages } from './rules.ts'
import { collectNativeWebViolations } from '../lint.ts'

const REPO_ROOT = resolve(import.meta.dir, '../..')
const tempDirs: string[] = []

function makeTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix))
  tempDirs.push(dir)
  return dir
}

function writeFile(root: string, rel: string, content: string): void {
  const full = join(root, rel)
  mkdirSync(resolve(full, '..'), { recursive: true })
  writeFileSync(full, content, 'utf8')
}

function createCleanFixture(): string {
  const root = makeTempDir('openagent-arch-fixture-')

  writeFile(
    root,
    'package.json',
    JSON.stringify({ name: 'fixture', private: true, type: 'module', workspaces: ['packages/*', 'apps/*'] }, null, 2),
  )
  writeFile(
    root,
    'packages/ai/package.json',
    JSON.stringify(
      {
        name: '@openagent/ai',
        private: true,
        exports: {
          '.': { default: './src/index.ts' },
          './internal': { default: './src/internal.ts' },
        },
        dependencies: { effect: '^4.2.1' },
      },
      null,
      2,
    ),
  )
  writeFile(
    root,
    'apps/sidecar/package.json',
    JSON.stringify({ name: '@openagent/sidecar', private: true, dependencies: { '@openagent/ai': 'workspace:*' } }, null, 2),
  )
  writeFile(
    root,
    'apps/desktop/native/Cargo.toml',
    '[package]\nname = "openagent-native-fixture"\nversion = "0.1.0"\nedition = "2024"\n',
  )

  cpSync(join(REPO_ROOT, 'docs/architecture/layers.json'), join(root, 'docs/architecture/layers.json'))
  writeFile(
    root,
    'docs/architecture/ownership.json',
    JSON.stringify(
      {
        schemaVersion: 1,
        categories: [
          {
            id: 'provider-abstractions',
            displayName: 'AI SDK',
            ownerModule: 'packages/ai/src/index.ts',
            ownerSymbol: 'AI',
            ownerLayer: 'ai',
            persistence: 'none',
            consumerContract: 'Public SDK entry',
            status: 'implemented',
            evidence: ['packages/ai/src/index.ts'],
          },
        ],
        requiredCategoryIds: ['provider-abstractions'],
      },
      null,
      2,
    ),
  )
  writeFile(
    root,
    'docs/architecture/contracts.json',
    JSON.stringify(
      {
        schemaVersion: 1,
        packageEntries: [
          { specifier: '@openagent/ai', target: './src/index.ts', stability: 'stable', consumers: ['sidecar'] },
          { specifier: '@openagent/ai/internal', target: './src/internal.ts', stability: 'advanced-unstable', consumers: ['ai'] },
        ],
        routes: [{ method: 'GET', pathTemplate: '/health', auth: 'bearer', responseKind: 'json', sseEvents: [], errorCodes: [] }],
        sseEvents: ['run-start'],
        terminalStatuses: ['completed'],
        errorCodes: ['INVALID_REQUEST'],
      },
      null,
      2,
    ),
  )

  writeFile(root, 'packages/ai/src/index.ts', 'export const AI = { version: 1 }\n')
  writeFile(root, 'packages/ai/src/internal.ts', 'export const internalHelper = () => true\n')
  writeFile(root, 'apps/sidecar/src/server.ts', 'import { AI } from "@openagent/ai"\nexport const boot = () => AI.version\n')
  writeFile(root, 'apps/sidecar/src/agent/types.ts', 'export type AgentRunTerminalStatus = "completed"\nexport interface AgentRunStartEvent { readonly type: "run-start" }\n')
  writeFile(root, 'apps/sidecar/src/agent/tools.ts', 'export const dispatch = async (tool: { execute: () => Promise<unknown> }) => tool.execute()\n')
  writeFile(root, 'apps/sidecar/src/sandbox/manager.ts', 'export class SandboxManager {}\n')
  writeFile(root, 'apps/desktop/native/src/main.rs', 'fn main() {}\n')

  return root
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop()
    if (dir) rmSync(dir, { recursive: true, force: true })
  }
})

describe('scripts/architecture/check.ts (013 T013)', () => {
  test('passes on the real repository with zero fatal violations and filesAnalyzed > 0', () => {
    const report = checkArchitecture(REPO_ROOT, false)
    expect(report.exitCode).toBe(0)
    expect(report.counts.fatal).toBe(0)
    expect(report.counts.filesAnalyzed).toBeGreaterThan(0)
    expect(report.counts.edgesAnalyzed).toBeGreaterThan(0)
    expect(report.skippedTargets.some((s) => s.path === 'apps/cli')).toBe(true)
  }, 15_000)

  test('passes on a clean fixture tree and is deterministic across runs', () => {
    const root = createCleanFixture()
    const first = checkArchitecture(root, true)
    const second = checkArchitecture(root, true)
    expect(first.exitCode).toBe(0)
    expect(first.counts.fatal).toBe(0)
    expect(first.skippedTargets.some((s) => s.path === 'apps/cli')).toBe(true)
    expect(first.violations).toEqual(second.violations)
    expect(formatHuman({ ...first, durationMs: 0 })).toBe(formatHuman({ ...second, durationMs: 0 }))
  })

  test('detects DEP-DENY-02 across named, type-only, re-export, dynamic, and relative AI SDK imports', () => {
    const cases: Array<{ name: string; code: string; expectedKind: string }> = [
      { name: 'named', code: 'import { boot } from "../../../apps/sidecar/src/server.ts"\nexport const x = boot\n', expectedKind: 'import' },
      { name: 'type-only', code: 'import type { AgentRunStartEvent } from "../../../apps/sidecar/src/agent/types.ts"\nexport type T = AgentRunStartEvent\n', expectedKind: 'type-only' },
      { name: 're-export', code: 'export { boot } from "../../../apps/sidecar/src/server.ts"\n', expectedKind: 're-export' },
      { name: 'dynamic', code: 'export const load = () => import("../../../apps/sidecar/src/server.ts")\n', expectedKind: 'dynamic' },
      { name: 'relative', code: 'import { dispatch } from "../../../apps/sidecar/src/agent/tools.ts"\nexport const x = dispatch\n', expectedKind: 'import' },
    ]

    for (const c of cases) {
      const root = createCleanFixture()
      writeFile(root, 'packages/ai/src/Bad.ts', c.code)
      const report = checkArchitecture(root, false)
      expect(report.exitCode).toBe(1)
      const hit = report.violations.find(
        (v) => v.ruleId === 'DEP-DENY-02' && v.file === 'packages/ai/src/Bad.ts' && v.edge?.kind === c.expectedKind,
      )
      expect(hit).toBeDefined()
      expect(hit?.line).toBe(1)
    }
  })

  test('detects DEP-DENY-03 when the sidecar imports the native desktop layer or a UI library', () => {
    const root = createCleanFixture()
    writeFile(root, 'apps/sidecar/src/ui.ts', 'import "react"\nexport const embed = 1\n')
    writeFile(root, 'apps/sidecar/src/native-leak.ts', 'import { x } from "../../desktop/native/src/main.rs"\nexport const leak = x\n')
    const report = checkArchitecture(root, false)
    expect(report.exitCode).toBe(1)
    const uiHits = report.violations.filter((v) => v.ruleId === 'DEP-DENY-03' && v.file === 'apps/sidecar/src/ui.ts')
    expect(uiHits.length).toBe(1)
    expect(report.violations.some((v) => v.ruleId === 'DEP-DENY-03' && v.file === 'apps/sidecar/src/native-leak.ts')).toBe(true)
  })

  test('detects DEP-DENY-09 when sidecar imports @openagent/ai/internal', () => {
    const root = createCleanFixture()
    writeFile(root, 'apps/sidecar/src/server.ts', 'import { internalHelper } from "@openagent/ai/internal"\nexport const boot = () => internalHelper()\n')
    const report = checkArchitecture(root, false)
    expect(report.exitCode).toBe(1)
    expect(report.violations.some((v) => v.ruleId === 'DEP-DENY-09')).toBe(true)
  })

  test('detects cross-layer cycle fatally and intra-layer cycle as advisory only', () => {
    const crossRoot = createCleanFixture()
    writeFile(crossRoot, 'apps/sidecar/src/server.ts', 'import { AI } from "../../../packages/ai/src/index.ts"\nexport const boot = () => AI.version\n')
    writeFile(crossRoot, 'packages/ai/src/index.ts', 'import { boot } from "../../../apps/sidecar/src/server.ts"\nexport const AI = { version: 1, boot }\n')
    const crossReport = checkArchitecture(crossRoot, false)
    expect(crossReport.exitCode).toBe(1)
    expect(crossReport.violations.some((v) => v.ruleId === 'ARCH-CYCLE-CROSS-BOUNDARY' && v.severity === 'fatal')).toBe(true)

    const intraRoot = createCleanFixture()
    writeFile(intraRoot, 'apps/sidecar/src/a.ts', 'import { b } from "./b.ts"\nexport const a = () => b\n')
    writeFile(intraRoot, 'apps/sidecar/src/b.ts', 'import { a } from "./a.ts"\nexport const b = () => a\n')
    const intraReport = checkArchitecture(intraRoot, false)
    expect(intraReport.exitCode).toBe(0)
    expect(intraReport.violations.some((v) => v.ruleId === 'ARCH-CYCLE-INTRA-LAYER' && v.severity === 'advisory')).toBe(true)
  })

  test('fails closed on unclassified workspace members', () => {
    const root = createCleanFixture()
    writeFile(root, 'apps/rogue/package.json', JSON.stringify({ name: '@openagent/rogue', private: true }))
    const report = checkArchitecture(root, false)
    expect(report.exitCode).toBe(1)
    expect(report.violations.some((v) => v.ruleId === 'ARCH-UNCLASSIFIED-MEMBER')).toBe(true)
  })

  test('detects ARCH-OWNERSHIP-DUPLICATE and ARCH-OWNERSHIP-DEFERRED-INCOMPLETE', () => {
    const root = createCleanFixture()
    writeFile(
      root,
      'docs/architecture/ownership.json',
      JSON.stringify({
        schemaVersion: 1,
        categories: [
          {
            id: 'provider-abstractions',
            displayName: 'AI SDK',
            ownerModule: 'packages/ai/src/index.ts',
            ownerSymbol: 'AI',
            ownerLayer: 'ai',
            persistence: 'none',
            consumerContract: 'Public SDK entry',
            status: 'implemented',
            evidence: ['packages/ai/src/index.ts'],
          },
          {
            id: 'provider-abstractions',
            displayName: 'Duplicate',
            ownerModule: 'packages/ai/src/internal.ts',
            ownerSymbol: 'internalHelper',
            ownerLayer: 'ai',
            persistence: 'none',
            consumerContract: 'Dup',
            status: 'implemented',
            evidence: ['packages/ai/src/internal.ts'],
          },
          {
            id: 'future-thing',
            displayName: 'Deferred incomplete',
            ownerModule: 'declared:apps/sidecar/src/future.ts',
            ownerSymbol: 'Future',
            ownerLayer: 'sidecar',
            persistence: 'none',
            consumerContract: 'Future',
            status: 'deferred',
            evidence: [],
            deferred: { reason: 'Later', accountableOwner: 'Maintainers', reviewTrigger: '', targetFoundation: '014' },
          },
        ],
        requiredCategoryIds: ['provider-abstractions'],
      }),
    )
    const report = checkArchitecture(root, false)
    expect(report.exitCode).toBe(1)
    expect(report.violations.some((v) => v.ruleId === 'ARCH-OWNERSHIP-DUPLICATE')).toBe(true)
    expect(report.violations.some((v) => v.ruleId === 'ARCH-OWNERSHIP-DEFERRED-INCOMPLETE')).toBe(true)
  })

  test('detects ARCH-CONTRACT-EXPORT-DRIFT and ARCH-CONTRACT-EVENT-DRIFT', () => {
    const root = createCleanFixture()
    writeFile(
      root,
      'packages/ai/package.json',
      JSON.stringify({
        name: '@openagent/ai',
        exports: { '.': { default: './src/index.ts' }, './internal': { default: './src/internal.ts' }, './extra': { default: './src/index.ts' } },
      }),
    )
    writeFile(root, 'apps/sidecar/src/agent/types.ts', 'export type AgentRunTerminalStatus = "completed"\nexport interface AgentRunStartEvent { readonly type: "run-start" }\nexport interface AgentMysteryEvent { readonly type: "mystery-event" }\n')

    const report = checkArchitecture(root, false)
    expect(report.exitCode).toBe(1)
    expect(report.violations.some((v) => v.ruleId === 'ARCH-CONTRACT-EXPORT-DRIFT')).toBe(true)
    expect(report.violations.some((v) => v.ruleId === 'ARCH-CONTRACT-EVENT-DRIFT')).toBe(true)
  })

  test('detects ARCH-READINESS-REAL-TOOL, single-field readiness flip, and ARCH-TOOL-AUTHORITY', () => {
    const root = createCleanFixture()
    writeFile(
      root,
      'apps/sidecar/src/server.ts',
      'const registry = { register: (_t: unknown) => {} }\nregistry.register({ name: "bash" })\nexport const illegalRun = (t: { execute: () => void }) => t.execute()\n',
    )
    const layers = JSON.parse(readFileSync(join(root, 'docs/architecture/layers.json'), 'utf8')) as Record<string, unknown>
    layers.readiness = {
      realToolsEnabled: true,
      sandboxIntegrated: false,
      permissionEnginePresent: false,
      fixtureToolsAllowed: true,
      requiredBeforeRealTools: ['sandbox-sole-authority-wired'],
      owner: 'maintainers',
      reviewTrigger: 'first real tool',
    }
    writeFile(root, 'docs/architecture/layers.json', JSON.stringify(layers, null, 2))

    const report = checkArchitecture(root, false)
    expect(report.exitCode).toBe(1)
    expect(report.violations.some((v) => v.ruleId === 'ARCH-READINESS-REAL-TOOL')).toBe(true)
    expect(report.violations.some((v) => v.ruleId === 'ARCH-TOOL-AUTHORITY')).toBe(true)
  })

  test('rejects a sandbox tool declared from a variable named tool while readiness is false', () => {
    const root = createCleanFixture()
    writeFile(
      root,
      'apps/sidecar/src/server.ts',
      [
        'const registry = { register: (_t: unknown) => {} }',
        'const tool = { name: "bash", capability: { kind: "sandbox" } }',
        'registry.register(tool)',
        'export const boot = () => registry',
        '',
      ].join('\n'),
    )
    const report = checkArchitecture(root, false)
    expect(report.exitCode).toBe(1)
    expect(
      report.violations.some(
        (v) => v.ruleId === 'ARCH-READINESS-REAL-TOOL' && v.message.includes('Sandbox-capability tool'),
      ),
    ).toBe(true)

    const typedRoot = createCleanFixture()
    writeFile(
      typedRoot,
      'apps/sidecar/src/server.ts',
      [
        'const registry = { register: (_t: unknown) => {} }',
        'const tool: HostAgentTool = { name: "bash", capability: { kind: "sandbox" }, execute: async () => null }',
        'registry.register(tool)',
        'export const boot = () => registry',
        '',
      ].join('\n'),
    )
    const typedReport = checkArchitecture(typedRoot, false)
    expect(typedReport.exitCode).toBe(1)
    expect(
      typedReport.violations.some(
        (v) => v.ruleId === 'ARCH-READINESS-REAL-TOOL' && v.message.includes('"bash"'),
      ),
    ).toBe(true)
  })

  test('rejects unclassified tool registrations and unknown capability kinds regardless of variable name', () => {
    const root = createCleanFixture()
    writeFile(
      root,
      'apps/sidecar/src/server.ts',
      [
        'const registry = { register: (_t: unknown) => {} }',
        'const tool = { name: "bash" }',
        'registry.register(tool)',
        'export const boot = () => registry',
        '',
      ].join('\n'),
    )
    const report = checkArchitecture(root, false)
    expect(report.exitCode).toBe(1)
    expect(report.violations.some((v) => v.ruleId === 'ARCH-READINESS-TOOL-CAPABILITY')).toBe(true)

    const unknownKindRoot = createCleanFixture()
    writeFile(
      unknownKindRoot,
      'apps/sidecar/src/server.ts',
      [
        'const registry = { register: (_t: unknown) => {} }',
        'const tool = { name: "bash", capability: { kind: "host-shell" } }',
        'registry.register(tool)',
        'export const boot = () => registry',
        '',
      ].join('\n'),
    )
    const unknownKindReport = checkArchitecture(unknownKindRoot, false)
    expect(unknownKindReport.exitCode).toBe(1)
    expect(
      unknownKindReport.violations.some((v) => v.ruleId === 'ARCH-READINESS-TOOL-CAPABILITY'),
    ).toBe(true)
  })

  test('accepts declared host-network and host-fixture tools while readiness is false', () => {
    const root = createCleanFixture()
    writeFile(
      root,
      'apps/sidecar/src/agent/tools.ts',
      [
        'export const fixtureEchoTool = { name: "fixture_echo", capability: { kind: "host-fixture" } }',
        'const dispatch = async (tool: { execute: () => Promise<unknown> }) => tool.execute()',
        'export const peer = (tool: { execute: () => Promise<unknown> }) => dispatch(tool)',
        '',
      ].join('\n'),
    )
    writeFile(
      root,
      'apps/sidecar/src/web/tools.ts',
      [
        'const createHostTool = (spec: { readonly name: string }) => ({',
        '  name: spec.name,',
        '  capability: { kind: "host-network" },',
        '})',
        'export const createWebTools = () => [createHostTool({ name: "web_search" })]',
        '',
      ].join('\n'),
    )
    writeFile(
      root,
      'apps/sidecar/src/server.ts',
      [
        'import { fixtureEchoTool } from "./agent/tools.ts"',
        'import { createWebTools } from "./web/tools.ts"',
        'const registry = { register: (_t: unknown) => {} }',
        'const tool = { name: "network_tool", capability: { kind: "host-network" } }',
        'registry.register(fixtureEchoTool)',
        'registry.register(tool)',
        'const webTools = createWebTools()',
        'for (const tool of webTools) {',
        '  registry.register(tool)',
        '}',
        'export const boot = () => registry',
        '',
      ].join('\n'),
    )
    const report = checkArchitecture(root, false)
    expect(report.violations.filter((v) => v.ruleId.startsWith('ARCH-READINESS'))).toEqual([])
    expect(report.exitCode).toBe(0)
  })

  test('proves real tools require sandbox execution and a wired permission engine', () => {
    const enableRealTools = (root: string): void => {
      const layers = JSON.parse(readFileSync(join(root, 'docs/architecture/layers.json'), 'utf8')) as Record<string, unknown>
      layers.readiness = {
        realToolsEnabled: true,
        sandboxIntegrated: true,
        permissionEnginePresent: true,
        fixtureToolsAllowed: true,
        requiredBeforeRealTools: [],
        owner: 'maintainers',
        reviewTrigger: 'first real tool',
      }
      writeFile(root, 'docs/architecture/layers.json', JSON.stringify(layers, null, 2))
    }
    const writePermissions = (root: string): void => {
      writeFile(root, 'apps/sidecar/src/permissions/index.ts', 'export const createApprovalGate = () => ({ authorize: async () => "deny" })\n')
    }
    const readyRoot = createCleanFixture()
    enableRealTools(readyRoot)
    writePermissions(readyRoot)
    writeFile(
      readyRoot,
      'apps/sidecar/src/server.ts',
      [
        'import { SandboxManager } from "./sandbox/manager.ts"',
        'import { createApprovalGate } from "./permissions/index.ts"',
        'const registry = { register: (_t: unknown) => {} }',
        'const probeTool = { name: "sandbox_probe", capability: { kind: "sandbox" } }',
        'registry.register(probeTool)',
        'export const boot = () => ({ manager: SandboxManager, gate: createApprovalGate() })',
        '',
      ].join('\n'),
    )
    const readyReport = checkArchitecture(readyRoot, false)
    expect(
      readyReport.violations.filter(
        (v) => v.ruleId.startsWith('ARCH-READINESS') || v.ruleId === 'ARCH-REAL-TOOL-SANDBOX-ONLY',
      ),
    ).toEqual([])
    expect(readyReport.exitCode).toBe(0)

    const unwiredRoot = createCleanFixture()
    enableRealTools(unwiredRoot)
    writeFile(
      unwiredRoot,
      'apps/sidecar/src/server.ts',
      [
        'import { SandboxManager } from "./sandbox/manager.ts"',
        'const registry = { register: (_t: unknown) => {} }',
        'const probeTool = { name: "sandbox_probe", capability: { kind: "sandbox" } }',
        'registry.register(probeTool)',
        'export const boot = () => SandboxManager',
        '',
      ].join('\n'),
    )
    const unwiredReport = checkArchitecture(unwiredRoot, false)
    expect(unwiredReport.violations.some((v) => v.ruleId === 'ARCH-READINESS-PERMISSION-UNWIRED')).toBe(true)

    const hostExecRoot = createCleanFixture()
    enableRealTools(hostExecRoot)
    writePermissions(hostExecRoot)
    writeFile(
      hostExecRoot,
      'apps/sidecar/src/server.ts',
      [
        'import { spawnSync } from "node:child_process"',
        'import { SandboxManager } from "./sandbox/manager.ts"',
        'import { createApprovalGate } from "./permissions/index.ts"',
        'const registry = { register: (_t: unknown) => {} }',
        'const probeTool = { name: "sandbox_probe", capability: { kind: "sandbox" } }',
        'registry.register(probeTool)',
        'export const boot = () => ({ manager: SandboxManager, gate: createApprovalGate(), spawnSync })',
        '',
      ].join('\n'),
    )
    const hostExecReport = checkArchitecture(hostExecRoot, false)
    expect(hostExecReport.violations.some((v) => v.ruleId === 'ARCH-REAL-TOOL-SANDBOX-ONLY')).toBe(true)
  })

  test('allows Freehand harness index entry, rejects deep imports, production wiring, and cross-layer cycles', () => {
    const allowedRoot = createCleanFixture()
    writeFile(allowedRoot, 'apps/sidecar/src/harness/freehand/process.ts', 'export const internalStart = () => "ok"\n')
    writeFile(allowedRoot, 'apps/sidecar/src/harness/freehand/index.ts', 'import { internalStart } from "./process.ts"\nexport const startWorker = () => internalStart()\n')
    writeFile(allowedRoot, 'apps/sidecar/test/freehand-process.test.ts', 'import { startWorker } from "../src/harness/freehand/index.ts"\nexport const runTest = () => startWorker()\n')
    const allowedReport = checkArchitecture(allowedRoot, false)
    expect(allowedReport.exitCode).toBe(0)
    expect(allowedReport.counts.fatal).toBe(0)

    const deepRoot = createCleanFixture()
    writeFile(deepRoot, 'apps/sidecar/src/harness/freehand/process.ts', 'export const internalStart = () => "ok"\n')
    writeFile(deepRoot, 'apps/sidecar/src/harness/freehand/index.ts', 'import { internalStart } from "./process.ts"\nexport const startWorker = () => internalStart()\n')
    writeFile(deepRoot, 'apps/sidecar/test/freehand-process.test.ts', 'import { internalStart } from "../src/harness/freehand/process.ts"\nexport const runTest = () => internalStart()\n')
    const deepReport = checkArchitecture(deepRoot, false)
    expect(deepReport.exitCode).toBe(1)
    expect(deepReport.violations.some((v) => v.ruleId === 'ARCH-HARNESS-ENCAPSULATION')).toBe(true)

    const prodRoot = createCleanFixture()
    writeFile(prodRoot, 'apps/sidecar/src/harness/freehand/index.ts', 'export const startWorker = () => "ok"\n')
    writeFile(prodRoot, 'apps/sidecar/src/server.ts', 'import { startWorker } from "./harness/freehand/index.ts"\nexport const boot = () => startWorker()\n')
    const prodReport = checkArchitecture(prodRoot, false)
    expect(prodReport.exitCode).toBe(1)
    expect(prodReport.violations.some((v) => v.ruleId === 'ARCH-HARNESS-PRODUCTION-ISOLATION')).toBe(true)

    const engineRoot = createCleanFixture()
    writeFile(engineRoot, 'apps/sidecar/src/harness/freehand/index.ts', 'export const startWorker = () => "ok"\n')
    writeFile(
      engineRoot,
      'apps/sidecar/src/agent/engine.ts',
      'import { startWorker } from "../harness/freehand/index.ts"\nexport const execute = () => startWorker()\n',
    )
    const engineReport = checkArchitecture(engineRoot, false)
    expect(engineReport.exitCode).toBe(1)
    expect(
      engineReport.violations.some(
        (v) => v.ruleId === 'ARCH-HARNESS-PRODUCTION-ISOLATION' && v.file === 'apps/sidecar/src/agent/engine.ts',
      ),
    ).toBe(true)

    const cycleRoot = createCleanFixture()
    writeFile(cycleRoot, 'apps/sidecar/src/harness/freehand/index.ts', 'import { AI } from "../../../../../packages/ai/src/index.ts"\nexport const harnessAi = AI\n')
    writeFile(cycleRoot, 'packages/ai/src/index.ts', 'import { harnessAi } from "../../../apps/sidecar/src/harness/freehand/index.ts"\nexport const AI = { version: 1, harnessAi }\n')
    const cycleReport = checkArchitecture(cycleRoot, false)
    expect(cycleReport.exitCode).toBe(1)
    expect(cycleReport.violations.some((v) => v.ruleId === 'ARCH-CYCLE-CROSS-BOUNDARY' && v.severity === 'fatal')).toBe(true)
  })

  test('passes on valid GPUI Kit native desktop usage alongside the Bun backend', () => {
    const root = createCleanFixture()
    writeFile(
      root,
      'apps/desktop/native/Cargo.toml',
      [
        '[package]',
        'name = "openagent-native"',
        'version = "0.1.0"',
        'edition = "2024"',
        '',
        '[dependencies]',
        'gpui-kit = "1.0.0"',
        'serde = { version = "1", features = ["derive"] }',
        'tokio = { version = "1", features = ["rt-multi-thread"] }',
        '',
      ].join('\n'),
    )
    writeFile(root, 'apps/desktop/native/src/contracts/mod.rs', 'pub struct ProviderSummary { pub id: String }\n')
    writeFile(root, 'apps/desktop/native/src/transport/mod.rs', 'use crate::contracts::ProviderSummary;\npub fn ping(_p: &ProviderSummary) {}\n')
    writeFile(root, 'apps/desktop/native/src/platform/mod.rs', 'use crate::contracts::ProviderSummary;\npub fn open(_p: &ProviderSummary) {}\n')
    writeFile(root, 'apps/desktop/native/src/features/chat/mod.rs', 'use gpui_kit::*;\nuse crate::contracts::ProviderSummary;\npub fn render_chat(_p: &ProviderSummary) {}\n')
    writeFile(root, 'apps/desktop/native/src/app.rs', 'use gpui_kit::*;\nuse crate::features::chat;\npub fn boot() {}\n')
    writeFile(root, 'apps/desktop/native/src/main.rs', 'mod app;\nmod contracts;\nmod features;\nmod platform;\nmod transport;\nfn main() { app::boot(); }\n')

    const report = checkArchitecture(root, false)
    expect(report.exitCode).toBe(0)
    expect(report.counts.fatal).toBe(0)
    expect(collectNativeWebViolations(root)).toEqual([])
  })

  test('allows transitive GPUI Kit internals in cargo metadata while rejecting direct forbidden UI/backend dependencies', () => {
    const transitiveViolations: ArchitectureViolation[] = []
    validateCargoMetadataPackages(
      {
        workspace_members: ['openagent-native 0.1.0 (path+file:///repo/apps/desktop/native)'],
        packages: [
          {
            id: 'openagent-native 0.1.0 (path+file:///repo/apps/desktop/native)',
            name: 'openagent-native',
            manifest_path: '/repo/apps/desktop/native/Cargo.toml',
            dependencies: [{ name: 'gpui-kit' }, { name: 'serde' }],
          },
          {
            id: 'gpui-kit 1.0.0 (registry+https://github.com/rust-lang/crates.io-index)',
            name: 'gpui-kit',
            manifest_path: '/cargo/gpui-kit/Cargo.toml',
            dependencies: [{ name: 'gpui' }, { name: 'gpui-base' }, { name: 'gpui-component' }, { name: 'reqwest' }],
          },
        ],
      },
      'apps/desktop/native',
      transitiveViolations,
    )
    expect(transitiveViolations).toEqual([])

    const forbiddenDepRoot = createCleanFixture()
    writeFile(
      forbiddenDepRoot,
      'apps/desktop/native/Cargo.toml',
      [
        '[package]',
        'name = "openagent-native"',
        'version = "0.1.0"',
        'edition = "2024"',
        '',
        '[dependencies]',
        'gpui-kit = "1.0.0"',
        'gpui-component = "0.5"',
        'tauri = "2"',
        'reqwest = "0.12"',
        '',
      ].join('\n'),
    )
    writeFile(
      forbiddenDepRoot,
      'apps/desktop/native/src/main.rs',
      'use gpui_component::button::Button;\nuse tauri::Manager;\nfn main() {}\n',
    )
    const forbiddenReport = checkArchitecture(forbiddenDepRoot, false)
    expect(forbiddenReport.exitCode).toBe(1)
    expect(forbiddenReport.violations.some((v) => v.ruleId === 'DEP-DENY-10' && v.file === 'apps/desktop/native/Cargo.toml')).toBe(true)
    expect(forbiddenReport.violations.some((v) => v.ruleId === 'DEP-DENY-11' && v.file === 'apps/desktop/native/Cargo.toml')).toBe(true)
    expect(forbiddenReport.violations.some((v) => v.ruleId === 'DEP-DENY-10' && v.file === 'apps/desktop/native/src/main.rs')).toBe(true)
  })

  test('rejects restored desktop entry points alongside the native crate while allowing historical specs', () => {
    const root = createCleanFixture()
    writeFile(root, 'apps/desktop/specs/history.md', 'Historical desktop')
    writeFile(root, 'apps/desktop/src/App.tsx', '')
    writeFile(root, 'apps/desktop/src-tauri/Cargo.toml', '')
    writeFile(root, 'apps/desktop/package.json', '{}')

    const report = checkArchitecture(root, false)
    expect(report.exitCode).toBe(1)
    const paths = report.violations.filter((item) => item.ruleId === 'DEP-DENY-12').map((item) => item.file)
    expect(paths.sort()).toEqual(['apps/desktop/package.json', 'apps/desktop/src', 'apps/desktop/src-tauri'])
  })

  test('fails when web frontend files exist under apps/desktop/native', () => {
    const root = createCleanFixture()
    writeFile(root, 'apps/desktop/native/Cargo.toml', '[package]\nname = "openagent-native"\nversion = "0.1.0"\nedition = "2024"\n')
    writeFile(root, 'apps/desktop/native/src/main.rs', 'fn main() {}\n')
    writeFile(root, 'apps/desktop/native/src/RoguePanel.tsx', 'export const RoguePanel = () => null\n')
    writeFile(root, 'apps/desktop/native/package.json', '{"name":"rogue"}\n')

    const report = checkArchitecture(root, false)
    expect(report.exitCode).toBe(1)
    expect(report.violations.some((v) => v.ruleId === 'DEP-DENY-12' && v.file === 'apps/desktop/native/src/RoguePanel.tsx')).toBe(true)
    expect(report.violations.some((v) => v.ruleId === 'DEP-DENY-12' && v.file === 'apps/desktop/native/package.json')).toBe(true)

    const lintHits = collectNativeWebViolations(root)
    expect(lintHits.length).toBe(2)
    expect(lintHits.every((h) => h.rule === 'native-no-web-files')).toBe(true)
  })

  test('fails on invalid internal native module layer imports and cross-runtime native imports', () => {
    const root = createCleanFixture()
    writeFile(
      root,
      'apps/desktop/native/Cargo.toml',
      '[package]\nname = "openagent-native"\nversion = "0.1.0"\nedition = "2024"\n\n[dependencies]\ngpui-kit = "1.0.0"\n',
    )
    writeFile(root, 'apps/desktop/native/src/main.rs', 'mod app;\nmod contracts;\nmod features;\nmod transport;\nfn main() {}\n')
    writeFile(root, 'apps/desktop/native/src/app.rs', 'pub struct AppState;\n')
    writeFile(root, 'apps/desktop/native/src/contracts/mod.rs', 'use crate::transport::client;\npub struct Contract;\n')
    writeFile(root, 'apps/desktop/native/src/transport/mod.rs', 'pub mod client {}\n')
    writeFile(root, 'apps/desktop/native/src/features/providers/internal.rs', 'pub fn secret_internal() {}\n')
    writeFile(
      root,
      'apps/desktop/native/src/features/chat/mod.rs',
      'use crate::app::AppState;\nuse crate::features::providers::internal::secret_internal;\npub fn view() {}\n',
    )
    writeFile(root, 'apps/sidecar/src/rogue.ts', 'import { boot } from "../../desktop/native/src/main.rs"\nexport const rogue = boot\n')

    const report = checkArchitecture(root, false)
    expect(report.exitCode).toBe(1)
    expect(
      report.violations.some(
        (v) => v.ruleId === 'ARCH-NATIVE-LAYER-BOUNDARY' && v.file === 'apps/desktop/native/src/contracts/mod.rs',
      ),
    ).toBe(true)
    expect(
      report.violations.filter(
        (v) => v.ruleId === 'ARCH-NATIVE-LAYER-BOUNDARY' && v.file === 'apps/desktop/native/src/features/chat/mod.rs',
      ).length,
    ).toBe(2)
    expect(
      report.violations.some((v) => v.ruleId === 'DEP-DENY-13' && v.file === 'apps/sidecar/src/rogue.ts'),
    ).toBe(true)
  })
})
