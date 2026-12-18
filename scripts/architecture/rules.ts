/**
 * @file Architecture rule evaluators (013 T015).
 *
 * Enforces DEP-ALLOW-01/02/06, DEP-DENY-01..03/08..13, ownership registry
 * invariants (ARCH-OWNERSHIP-*), contract drift invariants (ARCH-CONTRACT-*),
 * native desktop layering (ARCH-NATIVE-LAYER-BOUNDARY), the native GPUI Kit
 * component policy (ARCH-NATIVE-COMPONENT-POLICY) and the
 * tool/sandbox/readiness gates (ARCH-TOOL-AUTHORITY, ARCH-SANDBOX-AUTHORITY,
 * ARCH-READINESS-REAL-TOOL, ARCH-READINESS-SANDBOX-UNWIRED).
 */

import { spawnSync } from 'node:child_process'
import { existsSync, readdirSync, readFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import ts from 'typescript'
import {
  layerForFile,
  readJson,
  toRepoPath,
  type DependencyRule,
  type LoadedConfig,
} from './config.ts'
import {
  makeViolation,
  type ArchitectureViolation,
  type ExceptionApplied,
} from './report.ts'
import type { ImportEdge } from './resolve.ts'

const DOM_GLOBALS = new Set(['document', 'window', 'navigator', 'localStorage', 'HTMLElement'])
const FORBIDDEN_RUST_CRATES = ['reqwest', 'hyper', 'bollard']
const FORBIDDEN_NATIVE_UI_CRATES = new Set([
  'gpui-component',
  'gpui',
  'gpui-base',
  'tauri',
  'tauri-build',
  'wry',
  'tao',
  'webview2-com',
  'iced',
  'egui',
  'eframe',
  'slint',
  'dioxus',
  'leptos',
  'yew',
  'gtk',
  'gtk4',
  'fltk',
  'druid',
  'xilem',
  'floem',
  'makepad',
  'makepad-widgets',
])
const FORBIDDEN_NATIVE_RUST_PATHS = [
  'gpui_component',
  'gpui',
  'gpui_base',
  'tauri',
  'wry',
  'tao',
  'webview2_com',
  'iced',
  'egui',
  'slint',
  'dioxus',
  'leptos',
  'yew',
  'gtk',
  'gtk4',
  'fltk',
]
const FORBIDDEN_NATIVE_WEB_EXTENSIONS = [
  '.ts',
  '.tsx',
  '.js',
  '.jsx',
  '.mjs',
  '.cjs',
  '.html',
  '.htm',
  '.css',
  '.scss',
  '.sass',
  '.less',
]
const FORBIDDEN_NATIVE_WEB_FILENAMES = new Set([
  'package.json',
  'package-lock.json',
  'bun.lock',
  'tsconfig.json',
  'vite.config.ts',
  'vite.config.js',
  'vite.config.mts',
  'tailwind.config.js',
  'tailwind.config.ts',
  'postcss.config.js',
  'postcss.config.cjs',
])
const FORBIDDEN_RUST_PROCESS_CRATES = ['std::process::Command', 'tokio::process::Command']
const ALLOWED_TOOL_DISPATCH = new Set([
  'apps/sidecar/src/agent/tools.ts',
  'apps/sidecar/src/tool-dispatch.ts',
])
const ALLOWED_SANDBOX_OWNER = 'apps/sidecar/src/sandbox/manager.ts'

export interface RuleEvalResult {
  violations: ArchitectureViolation[]
  exceptionsApplied: ExceptionApplied[]
}

function findRule(config: LoadedConfig, id: string): DependencyRule | undefined {
  return config.layers.dependencyRules.find((r) => r.id === id)
}

function checkException(
  rule: DependencyRule | undefined,
  filePath: string,
  exceptionsApplied: ExceptionApplied[],
): boolean {
  if (!rule) return false
  const hit = rule.exceptions.find((e) => e.path === filePath)
  if (!hit) return false
  exceptionsApplied.push({ ruleId: rule.id, path: hit.path, reason: hit.reason })
  return true
}

function walkTsFiles(root: string, dirRel: string): string[] {
  const absDir = join(root, dirRel)
  if (!existsSync(absDir)) return []
  const out: string[] = []
  const visit = (dir: string): void => {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      const abs = join(dir, entry.name)
      if (entry.isDirectory()) {
        visit(abs)
      } else if (entry.isFile() && (entry.name.endsWith('.ts') || entry.name.endsWith('.tsx')) && !entry.name.endsWith('.d.ts')) {
        out.push(toRepoPath(root, abs))
      }
    }
  }
  visit(absDir)
  return out.sort()
}

function walkRustFiles(root: string, dirRel: string): string[] {
  const absDir = join(root, dirRel)
  if (!existsSync(absDir)) return []
  const out: string[] = []
  const visit = (dir: string): void => {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      const abs = join(dir, entry.name)
      if (entry.isDirectory()) {
        visit(abs)
      } else if (entry.isFile() && entry.name.endsWith('.rs')) {
        out.push(toRepoPath(root, abs))
      }
    }
  }
  visit(absDir)
  return out.sort()
}

function readRuntimeDeps(root: string, memberDir: string): Record<string, string> {
  const pkgPath = join(root, memberDir, 'package.json')
  if (!existsSync(pkgPath)) return {}
  const pkg = readJson(pkgPath) as { dependencies?: Record<string, string> }
  return pkg.dependencies ?? {}
}

function evaluateManifestRules(config: LoadedConfig, violations: ArchitectureViolation[]): void {
  const aiDeps = readRuntimeDeps(config.root, 'packages/ai')
  for (const [dep, version] of Object.entries(aiDeps)) {
    if (version.startsWith('workspace:') || dep.startsWith('@openagent/')) {
      violations.push(
        makeViolation({
          ruleId: 'DEP-ALLOW-01',
          file: 'packages/ai/package.json',
          line: 1,
          edge: { fromLayer: 'ai', toLayerOrClass: dep, specifier: dep, kind: 'manifest' },
          message: `packages/ai must not declare workspace dependency "${dep}"`,
          remediation: 'Remove workspace dependencies from packages/ai/package.json.',
        }),
      )
    }
  }

  const sidecarDeps = readRuntimeDeps(config.root, 'apps/sidecar')
  for (const [dep, version] of Object.entries(sidecarDeps)) {
    if (version.startsWith('workspace:') && dep !== '@openagent/ai') {
      violations.push(
        makeViolation({
          ruleId: 'DEP-ALLOW-02',
          file: 'apps/sidecar/package.json',
          line: 1,
          edge: { fromLayer: 'sidecar', toLayerOrClass: dep, specifier: dep, kind: 'manifest' },
          message: `apps/sidecar workspace dependency "${dep}" is outside {@openagent/ai}`,
          remediation: 'Depend only on @openagent/ai among workspace packages.',
        }),
      )
    }
  }

}

function evaluateImportEdges(
  config: LoadedConfig,
  edges: ImportEdge[],
  violations: ArchitectureViolation[],
  exceptionsApplied: ExceptionApplied[],
): void {
  const deny01 = findRule(config, 'DEP-DENY-01')
  const deny02 = findRule(config, 'DEP-DENY-02')
  const deny03 = findRule(config, 'DEP-DENY-03')
  const deny09 = findRule(config, 'DEP-DENY-09')

  for (const edge of edges) {
    const { fromFile, fromLayer, specifier, kind, line, toTarget } = edge

    // DEP-DENY-01 & DEP-DENY-02 (from ai)
    if (fromLayer === 'ai') {
      if (
        (toTarget.variant === 'external' &&
          (toTarget.packageId === 'react' ||
            toTarget.packageId === 'react-dom' ||
            toTarget.packageId.startsWith('@tauri-apps/'))) ||
        specifier === 'react' ||
        specifier === 'react-dom' ||
        specifier.startsWith('@tauri-apps/')
      ) {
        if (!checkException(deny01, fromFile, exceptionsApplied)) {
          violations.push(
            makeViolation({
              ruleId: 'DEP-DENY-01',
              file: fromFile,
              line,
              edge: { fromLayer, toLayerOrClass: specifier, specifier, kind },
              message: `AI SDK must not import UI/Tauri package "${specifier}"`,
              remediation: 'Keep packages/ai strictly UI-agnostic with zero React or Tauri imports.',
            }),
          )
        }
      }
      if (
        (toTarget.variant === 'layer' && toTarget.layerId !== 'ai') ||
        (toTarget.variant === 'entry' && toTarget.packageId !== '@openagent/ai')
      ) {
        if (!checkException(deny02, fromFile, exceptionsApplied)) {
          const targetLabel = toTarget.variant === 'layer' ? toTarget.layerId : toTarget.packageId
          violations.push(
            makeViolation({
              ruleId: 'DEP-DENY-02',
              file: fromFile,
              line,
              edge: { fromLayer, toLayerOrClass: targetLabel, specifier, kind },
              message: `AI SDK must not import application layer "${targetLabel}"`,
              remediation: 'Move shared contracts into packages/ai or invert the dependency.',
            }),
          )
        }
      }
    }

    // DEP-DENY-03 & DEP-DENY-09 & Harness encapsulation (from sidecar)
    if (fromLayer === 'sidecar') {
      if (
        toTarget.variant === 'layer' &&
        toTarget.file &&
        toTarget.file.startsWith('apps/sidecar/src/harness/freehand/') &&
        !fromFile.startsWith('apps/sidecar/src/harness/freehand/')
      ) {
        if (toTarget.file !== 'apps/sidecar/src/harness/freehand/index.ts') {
          violations.push(
            makeViolation({
              ruleId: 'ARCH-HARNESS-ENCAPSULATION',
              file: fromFile,
              line,
              edge: { fromLayer, toLayerOrClass: toTarget.file, specifier, kind },
              message: `Deep import into harness internal "${toTarget.file}" is forbidden; import apps/sidecar/src/harness/freehand/index.ts`,
              remediation: 'Import only from apps/sidecar/src/harness/freehand/index.ts.',
            }),
          )
        }
        if (
          fromFile === 'apps/sidecar/src/main.ts' ||
          fromFile === 'apps/sidecar/src/server.ts' ||
          fromFile === 'apps/sidecar/src/agent/runtime.ts' ||
          fromFile === 'apps/sidecar/src/agent/routes.ts' ||
          fromFile === 'apps/sidecar/src/agent/engine.ts'
        ) {
          violations.push(
            makeViolation({
              ruleId: 'ARCH-HARNESS-PRODUCTION-ISOLATION',
              file: fromFile,
              line,
              edge: { fromLayer, toLayerOrClass: toTarget.file, specifier, kind },
              message: `Production sidecar entry "${fromFile}" must not wire opt-in Freehand harness "${toTarget.file}"`,
              remediation: 'Keep the 014 Freehand harness disconnected from production sidecar execution.',
            }),
          )
        }
      }
      if (
        (toTarget.variant === 'layer' && toTarget.layerId === 'native-desktop') ||
        (toTarget.variant === 'external' &&
          (toTarget.packageId === 'react' || toTarget.packageId === 'react-dom'))
      ) {
        if (!checkException(deny03, fromFile, exceptionsApplied)) {
          const targetLabel = toTarget.variant === 'layer' ? toTarget.layerId : toTarget.packageId
          violations.push(
            makeViolation({
              ruleId: 'DEP-DENY-03',
              file: fromFile,
              line,
              edge: { fromLayer, toLayerOrClass: targetLabel, specifier, kind },
              message: `Sidecar must not import desktop/UI target "${targetLabel}"`,
              remediation: 'Keep UI rendering strictly inside apps/desktop/native and UI libraries out of the sidecar.',
            }),
          )
        }
      }
      if (toTarget.variant === 'entry' && toTarget.entry === '@openagent/ai/internal') {
        if (!checkException(deny09, fromFile, exceptionsApplied)) {
          violations.push(
            makeViolation({
              ruleId: 'DEP-DENY-09',
              file: fromFile,
              line,
              edge: { fromLayer, toLayerOrClass: '@openagent/ai/internal', specifier, kind },
              message: 'Sidecar must not import advanced-unstable entry "@openagent/ai/internal"',
              remediation: 'Use stable public entries (@openagent/ai, /effect, /apis, /providers, /testing).',
            }),
          )
        }
      }
    }

    const targetsNativeDesktop =
      (toTarget.variant === 'layer' && toTarget.layerId === 'native-desktop') ||
      (toTarget.variant === 'layer' && Boolean(toTarget.file?.startsWith('apps/desktop/native/'))) ||
      specifier.includes('apps/desktop/native')
    if (targetsNativeDesktop && fromLayer !== 'native-desktop') {
      const deny13 = findRule(config, 'DEP-DENY-13')
      if (!checkException(deny13, fromFile, exceptionsApplied)) {
        violations.push(
          makeViolation({
            ruleId: 'DEP-DENY-13',
            file: fromFile,
            line,
            edge: { fromLayer, toLayerOrClass: 'native-desktop', specifier, kind },
            message: `Layer "${fromLayer}" must not import from native desktop path "${specifier}"`,
            remediation: 'Keep the sidecar and AI SDK decoupled from apps/desktop/native.',
          }),
        )
      }
    }
  }
}

function collectLocalBindings(node: ts.Node, bindings: Set<string>): void {
  const visit = (n: ts.Node): void => {
    if (
      (ts.isVariableDeclaration(n) ||
        ts.isParameter(n) ||
        ts.isFunctionDeclaration(n) ||
        ts.isClassDeclaration(n) ||
        ts.isInterfaceDeclaration(n) ||
        ts.isTypeAliasDeclaration(n) ||
        ts.isEnumDeclaration(n) ||
        ts.isImportSpecifier(n) ||
        ts.isImportClause(n) ||
        ts.isNamespaceImport(n)) &&
      n.name &&
      ts.isIdentifier(n.name)
    ) {
      bindings.add(n.name.text)
    }
    ts.forEachChild(n, visit)
  }
  visit(node)
}

function isPropertyOrTypeName(node: ts.Identifier): boolean {
  const parent = node.parent
  if (!parent) return false
  if (ts.isPropertyAccessExpression(parent) && parent.name === node) return true
  if (ts.isPropertyAssignment(parent) && parent.name === node) return true
  if (ts.isShorthandPropertyAssignment(parent)) return false
  if (ts.isMethodDeclaration(parent) && parent.name === node) return true
  if (ts.isPropertyDeclaration(parent) && parent.name === node) return true
  if (ts.isPropertySignature(parent) && parent.name === node) return true
  if (ts.isTypeReferenceNode(parent) && parent.typeName === node && node.text !== 'HTMLElement') return true
  if (ts.isQualifiedName(parent) && parent.right === node) return true
  if (ts.isBindingElement(parent) && parent.propertyName === node) return true
  if (ts.isLabeledStatement(parent) && parent.label === node) return true
  return false
}

function evaluateAstSourceRules(
  config: LoadedConfig,
  files: string[],
  violations: ArchitectureViolation[],
  exceptionsApplied: ExceptionApplied[],
): void {
  const deny01 = findRule(config, 'DEP-DENY-01')

  for (const file of files) {
    const layer = layerForFile(config, file)
    if (!layer) continue
    const text = readFileSync(join(config.root, file), 'utf8')
    const sf = ts.createSourceFile(
      file,
      text,
      ts.ScriptTarget.Latest,
      true,
      file.endsWith('.tsx') ? ts.ScriptKind.TSX : ts.ScriptKind.TS,
    )
    const lineOf = (n: ts.Node): number => sf.getLineAndCharacterOfPosition(n.getStart(sf)).line + 1

    if (layer === 'ai' && file.startsWith('packages/ai/src/')) {
      const locals = new Set<string>()
      collectLocalBindings(sf, locals)
      const visitAi = (node: ts.Node): void => {
        if (ts.isIdentifier(node) && DOM_GLOBALS.has(node.text) && !locals.has(node.text) && !isPropertyOrTypeName(node)) {
          if (!checkException(deny01, file, exceptionsApplied)) {
            violations.push(
              makeViolation({
                ruleId: 'DEP-DENY-01',
                file,
                line: lineOf(node),
                edge: { fromLayer: 'ai', toLayerOrClass: 'dom-globals', specifier: node.text, kind: 'ast-identifier' },
                message: `AI SDK references DOM global "${node.text}"`,
                remediation: 'Remove DOM global references from packages/ai/src/.',
              }),
            )
          }
        }
        ts.forEachChild(node, visitAi)
      }
      visitAi(sf)
    }
  }
}

function evaluateOwnershipRules(config: LoadedConfig, violations: ArchitectureViolation[]): void {
  const { categories, requiredCategoryIds } = config.ownership
  const seenIds = new Set<string>()
  const duplicates = new Set<string>()

  for (const cat of categories) {
    if (seenIds.has(cat.id)) {
      duplicates.add(cat.id)
    }
    seenIds.add(cat.id)
  }
  for (const dupId of [...duplicates].sort()) {
    const entries = categories.filter((c) => c.id === dupId).map((c) => c.ownerModule).join(', ')
    violations.push(
      makeViolation({
        ruleId: 'ARCH-OWNERSHIP-DUPLICATE',
        file: 'docs/architecture/ownership.json',
        line: 1,
        message: `Duplicate ownership category "${dupId}" across entries: ${entries}`,
        remediation: 'Keep exactly one authoritative entry per responsibility category.',
      }),
    )
  }

  for (const reqId of requiredCategoryIds) {
    if (!seenIds.has(reqId)) {
      violations.push(
        makeViolation({
          ruleId: 'ARCH-OWNERSHIP-MISSING',
          file: 'docs/architecture/ownership.json',
          line: 1,
          message: `Required ownership category missing: ${reqId}`,
          remediation: 'Register every requiredCategoryIds item in ownership.json categories.',
        }),
      )
    }
  }

  for (const cat of categories) {
    if (cat.status === 'deferred') {
      const d = cat.deferred
      if (
        !d ||
        !d.reason?.trim() ||
        !d.accountableOwner?.trim() ||
        !d.reviewTrigger?.trim() ||
        !d.targetFoundation?.trim()
      ) {
        violations.push(
          makeViolation({
            ruleId: 'ARCH-OWNERSHIP-DEFERRED-INCOMPLETE',
            file: 'docs/architecture/ownership.json',
            line: 1,
            message: `Deferred category "${cat.id}" is missing reason, accountableOwner, reviewTrigger, or targetFoundation`,
            remediation: 'Complete all four deferred accountability fields for deferred ownership categories.',
          }),
        )
      }
      continue
    }

    if (cat.ownerModule.startsWith('declared:')) continue
    const moduleAbs = join(config.root, cat.ownerModule)
    if (!existsSync(moduleAbs)) {
      violations.push(
        makeViolation({
          ruleId: 'ARCH-OWNERSHIP-UNKNOWN-MODULE',
          file: 'docs/architecture/ownership.json',
          line: 1,
          message: `Category "${cat.id}" points to missing ownerModule "${cat.ownerModule}"`,
          remediation: 'Point ownerModule to an existing repository module.',
        }),
      )
    } else {
      const actualLayer = layerForFile(config, cat.ownerModule)
      if (actualLayer !== null && actualLayer !== cat.ownerLayer) {
        violations.push(
          makeViolation({
            ruleId: 'ARCH-OWNERSHIP-LAYER-MISMATCH',
            file: 'docs/architecture/ownership.json',
            line: 1,
            message: `Category "${cat.id}" declares ownerLayer "${cat.ownerLayer}" but "${cat.ownerModule}" belongs to "${actualLayer}"`,
            remediation: 'Align ownerLayer and ownerModule in ownership.json.',
          }),
        )
      }
      const moduleText = readFileSync(moduleAbs, 'utf8')
      if (cat.ownerSymbol && !moduleText.includes(cat.ownerSymbol)) {
        violations.push(
          makeViolation({
            ruleId: 'ARCH-OWNERSHIP-UNKNOWN-MODULE',
            file: cat.ownerModule,
            line: 1,
            message: `Category "${cat.id}" ownerSymbol "${cat.ownerSymbol}" not found in "${cat.ownerModule}"`,
            remediation: 'Update ownerSymbol or restore the exported symbol in ownerModule.',
          }),
        )
      }
    }

    if (cat.status === 'implemented') {
      if (cat.evidence.length === 0) {
        violations.push(
          makeViolation({
            ruleId: 'ARCH-OWNERSHIP-EVIDENCE-MISSING',
            file: 'docs/architecture/ownership.json',
            line: 1,
            message: `Implemented category "${cat.id}" has no evidence paths`,
            remediation: 'Provide at least one existing source/test evidence path.',
          }),
        )
      } else {
        for (const ev of cat.evidence) {
          if (!existsSync(join(config.root, ev))) {
            violations.push(
              makeViolation({
                ruleId: 'ARCH-OWNERSHIP-EVIDENCE-MISSING',
                file: 'docs/architecture/ownership.json',
                line: 1,
                message: `Category "${cat.id}" evidence path missing: ${ev}`,
                remediation: 'Update evidence paths to existing files or directories.',
              }),
            )
          }
        }
      }
    }
  }
}

function evaluateContractRules(
  config: LoadedConfig,
  violations: ArchitectureViolation[],
): void {
  const aiPkgPath = join(config.root, 'packages', 'ai', 'package.json')
  if (existsSync(aiPkgPath)) {
    const pkg = readJson(aiPkgPath) as { exports?: Record<string, unknown> }
    const exportKeys = new Set(Object.keys(pkg.exports ?? {}))
    const contractBySpec = new Map(config.contracts.packageEntries.map((e) => [e.specifier, e]))

    for (const key of exportKeys) {
      const expectedSpec = key === '.' ? '@openagent/ai' : `@openagent/ai/${key.replace(/^\.\//, '')}`
      if (!contractBySpec.has(expectedSpec)) {
        violations.push(
          makeViolation({
            ruleId: 'ARCH-CONTRACT-EXPORT-DRIFT',
            file: 'packages/ai/package.json',
            line: 1,
            message: `Package export "${key}" (${expectedSpec}) missing from docs/architecture/contracts.json`,
            remediation: 'Synchronize packages/ai/package.json exports and docs/architecture/contracts.json.',
          }),
        )
      }
    }
    for (const entry of config.contracts.packageEntries) {
      const key = entry.specifier === '@openagent/ai' ? '.' : `./${entry.specifier.replace(/^@openagent\/ai\//, '')}`
      if (!exportKeys.has(key)) {
        violations.push(
          makeViolation({
            ruleId: 'ARCH-CONTRACT-EXPORT-DRIFT',
            file: 'docs/architecture/contracts.json',
            line: 1,
            message: `Contract packageEntries item "${entry.specifier}" missing from packages/ai/package.json exports`,
            remediation: 'Synchronize docs/architecture/contracts.json and packages/ai/package.json.',
          }),
        )
      }
      if (entry.specifier === '@openagent/ai/internal' && entry.stability !== 'advanced-unstable') {
        violations.push(
          makeViolation({
            ruleId: 'ARCH-CONTRACT-EXPORT-DRIFT',
            file: 'docs/architecture/contracts.json',
            line: 1,
            message: '@openagent/ai/internal must retain stability "advanced-unstable"',
            remediation: 'Mark @openagent/ai/internal as advanced-unstable.',
          }),
        )
      }
    }
  }

  const routeKeys = new Set<string>()
  for (const r of config.contracts.routes) {
    const key = `${r.method.toUpperCase()} ${r.pathTemplate}`
    if (routeKeys.has(key)) {
      violations.push(
        makeViolation({
          ruleId: 'ARCH-CONTRACT-ROUTE-DRIFT',
          file: 'docs/architecture/contracts.json',
          line: 1,
          message: `Duplicate route in contracts.json: ${key}`,
          remediation: 'Remove duplicate route entries in docs/architecture/contracts.json.',
        }),
      )
    }
    routeKeys.add(key)
  }

  const agentTypesPath = join(config.root, 'apps', 'sidecar', 'src', 'agent', 'types.ts')
  if (existsSync(agentTypesPath)) {
    const agentText = readFileSync(agentTypesPath, 'utf8')
    const agentSf = ts.createSourceFile(agentTypesPath, agentText, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS)
    const contractEvents = new Set(config.contracts.sseEvents)
    const contractStatuses = new Set(config.contracts.terminalStatuses)

    const visitAgentTypes = (node: ts.Node): void => {
      if (ts.isInterfaceDeclaration(node) && node.name.text.endsWith('Event')) {
        for (const member of node.members) {
          if (
            ts.isPropertySignature(member) &&
            ts.isIdentifier(member.name) &&
            member.name.text === 'type' &&
            member.type &&
            ts.isLiteralTypeNode(member.type) &&
            ts.isStringLiteral(member.type.literal)
          ) {
            const evName = member.type.literal.text
            if (!contractEvents.has(evName)) {
              violations.push(
                makeViolation({
                  ruleId: 'ARCH-CONTRACT-EVENT-DRIFT',
                  file: 'apps/sidecar/src/agent/types.ts',
                  line: agentSf.getLineAndCharacterOfPosition(member.getStart(agentSf)).line + 1,
                  message: `Agent SSE event "${evName}" missing from docs/architecture/contracts.json sseEvents`,
                  remediation: 'Keep agent/types.ts SSE events and contracts.json sseEvents synchronized.',
                }),
              )
            }
          }
        }
      } else if (
        ts.isTypeAliasDeclaration(node) &&
        node.name.text === 'AgentRunTerminalStatus' &&
        ts.isUnionTypeNode(node.type)
      ) {
        for (const t of node.type.types) {
          if (ts.isLiteralTypeNode(t) && ts.isStringLiteral(t.literal)) {
            const status = t.literal.text
            if (!contractStatuses.has(status)) {
              violations.push(
                makeViolation({
                  ruleId: 'ARCH-CONTRACT-EVENT-DRIFT',
                  file: 'apps/sidecar/src/agent/types.ts',
                  line: agentSf.getLineAndCharacterOfPosition(t.getStart(agentSf)).line + 1,
                  message: `AgentRunTerminalStatus "${status}" missing from contracts.json terminalStatuses`,
                  remediation: 'Keep AgentRunTerminalStatus and contracts.json terminalStatuses synchronized.',
                }),
              )
            }
          }
        }
      }
      ts.forEachChild(node, visitAgentTypes)
    }
    visitAgentTypes(agentSf)
  }
}

const TOOL_CAPABILITY_KINDS = new Set(['host-fixture', 'host-network', 'host-mcp', 'sandbox'])

const propertyNameOf = (name: ts.PropertyName): string | null =>
  ts.isIdentifier(name) || ts.isStringLiteral(name) ? name.text : null

function objectLiteralCapabilityKind(node: ts.ObjectLiteralExpression): string | null {
  for (const prop of node.properties) {
    if (!ts.isPropertyAssignment(prop)) continue
    if (propertyNameOf(prop.name) !== 'capability') continue
    if (!ts.isObjectLiteralExpression(prop.initializer)) return null
    for (const inner of prop.initializer.properties) {
      if (!ts.isPropertyAssignment(inner)) continue
      if (propertyNameOf(inner.name) === 'kind' && ts.isStringLiteral(inner.initializer)) {
        return inner.initializer.text
      }
    }
    return null
  }
  return null
}

function hasCapabilityProperty(node: ts.ObjectLiteralExpression): boolean {
  return node.properties.some(
    (prop) => ts.isPropertyAssignment(prop) && propertyNameOf(prop.name) === 'capability',
  )
}

function objectLiteralStringName(node: ts.ObjectLiteralExpression): string | null {
  for (const prop of node.properties) {
    if (
      ts.isPropertyAssignment(prop) &&
      propertyNameOf(prop.name) === 'name' &&
      ts.isStringLiteral(prop.initializer)
    ) {
      return prop.initializer.text
    }
  }
  return null
}

function unwrapExpression(expression: ts.Expression): ts.Expression {
  let current = expression
  for (;;) {
    if (
      ts.isParenthesizedExpression(current) ||
      ts.isAsExpression(current) ||
      ts.isSatisfiesExpression(current) ||
      ts.isNonNullExpression(current)
    ) {
      current = current.expression
      continue
    }
    return current
  }
}

interface ToolCapabilityResolution {
  readonly kinds: Set<string>
  readonly passthrough: boolean
  readonly invalid?: string
}

interface ToolCapabilityAnalysis {
  readonly constToolKinds: Map<string, { readonly file: string; readonly kind: string | null }>
  readonly localConstInitializers: Map<string, Map<string, ts.Expression>>
  readonly functionKinds: Map<string, Set<string>>
  readonly functionCalls: Map<string, Set<string>>
  readonly hostTypedNames: Set<string>
}

function enclosingForOfBinding(
  node: ts.Node,
  identifierText: string,
): ts.Expression | undefined {
  let current: ts.Node | undefined = node.parent
  while (current !== undefined) {
    if (ts.isForOfStatement(current) && ts.isVariableDeclarationList(current.initializer)) {
      for (const declaration of current.initializer.declarations) {
        if (ts.isIdentifier(declaration.name) && declaration.name.text === identifierText) {
          return current.expression
        }
      }
    }
    current = current.parent
  }
  return undefined
}

function resolveToolCapability(
  rawExpression: ts.Expression,
  analysis: ToolCapabilityAnalysis,
  localFile: string,
  lookupNode: ts.Node,
  depth: number,
): ToolCapabilityResolution {
  if (depth > 8) {
    return { kinds: new Set(), passthrough: false, invalid: 'capability resolution exceeded depth limit' }
  }
  const expression = unwrapExpression(rawExpression)

  if (ts.isObjectLiteralExpression(expression)) {
    if (!hasCapabilityProperty(expression)) {
      const name = objectLiteralStringName(expression)
      return {
        kinds: new Set(),
        passthrough: false,
        invalid: `tool definition${name !== null ? ` "${name}"` : ''} is missing declared execution capability metadata`,
      }
    }
    const kind = objectLiteralCapabilityKind(expression)
    if (kind === null || !TOOL_CAPABILITY_KINDS.has(kind)) {
      return { kinds: new Set(), passthrough: false, invalid: 'unknown execution capability kind' }
    }
    return { kinds: new Set([kind]), passthrough: false }
  }

  if (ts.isIdentifier(expression)) {
    const localInitializer = analysis.localConstInitializers.get(localFile)?.get(expression.text)
    if (localInitializer !== undefined) {
      return resolveToolCapability(localInitializer, analysis, localFile, lookupNode, depth + 1)
    }
    const declared = analysis.constToolKinds.get(expression.text)
    if (declared !== undefined) {
      if (declared.kind === null || !TOOL_CAPABILITY_KINDS.has(declared.kind)) {
        return { kinds: new Set(), passthrough: false, invalid: 'unknown execution capability kind' }
      }
      return { kinds: new Set([declared.kind]), passthrough: false }
    }
    const loopIterable = enclosingForOfBinding(lookupNode, expression.text)
    if (loopIterable !== undefined) {
      return resolveToolCapability(loopIterable, analysis, localFile, lookupNode, depth + 1)
    }
    if (analysis.hostTypedNames.has(expression.text)) {
      return { kinds: new Set(), passthrough: true }
    }
    return {
      kinds: new Set(),
      passthrough: false,
      invalid: `tool registration argument "${expression.text}" is unclassified`,
    }
  }

  if (ts.isPropertyAccessExpression(expression)) {
    if (analysis.hostTypedNames.has(expression.name.text)) {
      return { kinds: new Set(), passthrough: true }
    }
    return {
      kinds: new Set(),
      passthrough: false,
      invalid: `tool registration argument "${expression.getText()}" is unclassified`,
    }
  }

  if (ts.isCallExpression(expression) && ts.isIdentifier(expression.expression)) {
    const kinds = analysis.functionKinds.get(expression.expression.text)
    if (kinds !== undefined && kinds.size > 0) {
      return { kinds: new Set(kinds), passthrough: false }
    }
    return {
      kinds: new Set(),
      passthrough: false,
      invalid: `tool factory "${expression.expression.text}" has no declared execution capability`,
    }
  }

  if (ts.isArrayLiteralExpression(expression)) {
    const kinds = new Set<string>()
    for (const element of expression.elements) {
      const resolved = resolveToolCapability(element, analysis, localFile, element, depth + 1)
      if (resolved.invalid !== undefined) {
        return resolved
      }
      if (resolved.passthrough) {
        return resolved
      }
      for (const kind of resolved.kinds) kinds.add(kind)
    }
    return { kinds, passthrough: false }
  }

  if (ts.isBinaryExpression(expression)) {
    const left = resolveToolCapability(expression.left, analysis, localFile, lookupNode, depth + 1)
    if (left.invalid !== undefined) {
      return left
    }
    const right = resolveToolCapability(expression.right, analysis, localFile, lookupNode, depth + 1)
    if (right.invalid !== undefined) {
      return right
    }
    const kinds = new Set<string>([...left.kinds, ...right.kinds])
    return { kinds, passthrough: left.passthrough || right.passthrough }
  }

  if (ts.isConditionalExpression(expression)) {
    const whenTrue = resolveToolCapability(expression.whenTrue, analysis, localFile, lookupNode, depth + 1)
    if (whenTrue.invalid !== undefined) {
      return whenTrue
    }
    const whenFalse = resolveToolCapability(expression.whenFalse, analysis, localFile, lookupNode, depth + 1)
    if (whenFalse.invalid !== undefined) {
      return whenFalse
    }
    return {
      kinds: new Set<string>([...whenTrue.kinds, ...whenFalse.kinds]),
      passthrough: whenTrue.passthrough || whenFalse.passthrough,
    }
  }

  return {
    kinds: new Set(),
    passthrough: false,
    invalid: `tool registration argument "${expression.getText()}" cannot be classified`,
  }
}

function functionNameOf(node: ts.Node): string | undefined {
  if (ts.isFunctionDeclaration(node) && node.name !== undefined) {
    return node.name.text
  }
  if (
    (ts.isArrowFunction(node) || ts.isFunctionExpression(node)) &&
    node.parent !== undefined &&
    ts.isVariableDeclaration(node.parent) &&
    ts.isIdentifier(node.parent.name)
  ) {
    return node.parent.name.text
  }
  return undefined
}

function evaluateAuthorityAndReadiness(
  config: LoadedConfig,
  edges: ImportEdge[],
  violations: ArchitectureViolation[],
): void {
  const sidecarFiles = walkTsFiles(config.root, 'apps/sidecar/src')
  const readiness = config.layers.readiness
  const sandboxReady =
    readiness.realToolsEnabled &&
    readiness.sandboxIntegrated &&
    readiness.permissionEnginePresent &&
    readiness.requiredBeforeRealTools.length === 0

  let hasRealToolRegistration = false
  let hasSandboxInRun = false
  const sandboxToolFiles = new Set<string>()

  const analysis: ToolCapabilityAnalysis = {
    constToolKinds: new Map(),
    localConstInitializers: new Map(),
    functionKinds: new Map(),
    functionCalls: new Map(),
    hostTypedNames: new Set(),
  }

  const fileSources = new Map<string, ts.SourceFile>()

  const reportSandboxToolViolation = (file: string, line: number, label: string): void => {
    hasRealToolRegistration = true
    sandboxToolFiles.add(file)
    if (!sandboxReady) {
      violations.push(
        makeViolation({
          ruleId: 'ARCH-READINESS-REAL-TOOL',
          file,
          line,
          message: `Sandbox-capability tool "${label}" is declared while real tool readiness is false`,
          remediation:
            'Declare sandbox tools only after readiness.realToolsEnabled, sandbox integrated, permission engine present and requiredBeforeRealTools are satisfied.',
        }),
      )
    }
  }

  for (const file of sidecarFiles) {
    const text = readFileSync(join(config.root, file), 'utf8')
    const sf = ts.createSourceFile(file, text, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS)
    fileSources.set(file, sf)
    const lineOf = (n: ts.Node): number => sf.getLineAndCharacterOfPosition(n.getStart(sf)).line + 1
    const localInitializers = new Map<string, ts.Expression>()
    analysis.localConstInitializers.set(file, localInitializers)

    const visit = (node: ts.Node, currentFunction: string | undefined): void => {
      let nextFunction = currentFunction
      const declaredFunctionName = functionNameOf(node)
      if (declaredFunctionName !== undefined) {
        nextFunction = declaredFunctionName
      }

      if (ts.isPropertySignature(node) || ts.isParameter(node)) {
        const typeText = node.type?.getText(sf) ?? ''
        if (typeText.includes('HostAgentTool')) {
          if (ts.isPropertySignature(node)) {
            const name = propertyNameOf(node.name)
            if (name !== null) analysis.hostTypedNames.add(name)
          } else if (ts.isIdentifier(node.name)) {
            analysis.hostTypedNames.add(node.name.text)
          }
        }
      }

      if (ts.isVariableDeclaration(node) && ts.isIdentifier(node.name)) {
        const initializer = node.initializer === undefined ? undefined : unwrapExpression(node.initializer)
        if (initializer !== undefined) {
          localInitializers.set(node.name.text, initializer)
          const typeText = node.type?.getText(sf) ?? ''
          const satisfiesHostTool =
            node.initializer !== undefined &&
            node.initializer.getText(sf).includes('satisfies HostAgentTool')
          if (
            ts.isObjectLiteralExpression(initializer) &&
            (hasCapabilityProperty(initializer) || typeText.includes('HostAgentTool') || satisfiesHostTool)
          ) {
            const kind = objectLiteralCapabilityKind(initializer)
            analysis.constToolKinds.set(node.name.text, { file, kind })
            if (typeText.includes('HostAgentTool') && !hasCapabilityProperty(initializer)) {
              violations.push(
                makeViolation({
                  ruleId: 'ARCH-READINESS-TOOL-CAPABILITY',
                  file,
                  line: lineOf(initializer),
                  message: `Tool "${node.name.text}" must declare execution capability metadata`,
                  remediation:
                    'Add capability: { kind: "host-fixture" | "host-network" | "host-mcp" | "sandbox" } to every HostAgentTool definition.',
                }),
              )
            }
          }
        }
      }

      if (ts.isObjectLiteralExpression(node) && hasCapabilityProperty(node)) {
        const kind = objectLiteralCapabilityKind(node)
        const label = objectLiteralStringName(node) ?? 'anonymous'
        if (kind === null || !TOOL_CAPABILITY_KINDS.has(kind)) {
          violations.push(
            makeViolation({
              ruleId: 'ARCH-READINESS-TOOL-CAPABILITY',
              file,
              line: lineOf(node),
              message: `Tool "${label}" declares an unknown or missing execution capability kind`,
              remediation:
                'Use only the declared capability kinds host-fixture, host-network, host-mcp or sandbox.',
            }),
          )
        } else {
          if (nextFunction !== undefined) {
            const kinds = analysis.functionKinds.get(nextFunction) ?? new Set<string>()
            kinds.add(kind)
            analysis.functionKinds.set(nextFunction, kinds)
          }
          if (kind === 'sandbox') {
            reportSandboxToolViolation(file, lineOf(node), label)
          }
        }
      }

      if (
        nextFunction !== undefined &&
        ts.isCallExpression(node) &&
        ts.isIdentifier(node.expression) &&
        node.expression.text !== nextFunction
      ) {
        const calls = analysis.functionCalls.get(nextFunction) ?? new Set<string>()
        calls.add(node.expression.text)
        analysis.functionCalls.set(nextFunction, calls)
      }

      ts.forEachChild(node, (child) => visit(child, nextFunction))
    }
    visit(sf, undefined)
  }

  // Propagate capabilities through local wrapper factories (for example createWebTools -> createHostTool).
  let changed = true
  while (changed) {
    changed = false
    for (const [caller, callees] of analysis.functionCalls) {
      const callerKinds = analysis.functionKinds.get(caller) ?? new Set<string>()
      for (const callee of callees) {
        const calleeKinds = analysis.functionKinds.get(callee)
        if (calleeKinds === undefined) continue
        for (const kind of calleeKinds) {
          if (!callerKinds.has(kind)) {
            callerKinds.add(kind)
            changed = true
          }
        }
      }
      if (callerKinds.size > 0) {
        analysis.functionKinds.set(caller, callerKinds)
      }
    }
  }

  for (const file of sidecarFiles) {
    const sf = fileSources.get(file)
    if (sf === undefined) continue
    const lineOf = (n: ts.Node): number => sf.getLineAndCharacterOfPosition(n.getStart(sf)).line + 1

    const visitRegistrations = (node: ts.Node): void => {
      if (ts.isCallExpression(node) && ts.isPropertyAccessExpression(node.expression)) {
        const methodName = node.expression.name.text
        if (methodName === 'execute' && !ALLOWED_TOOL_DISPATCH.has(file)) {
          const isBackendExecuteInSandboxManager =
            file === ALLOWED_SANDBOX_OWNER && node.expression.getText(sf) === 'this.backend.execute'
          if (!isBackendExecuteInSandboxManager) {
            violations.push(
              makeViolation({
                ruleId: 'ARCH-TOOL-AUTHORITY',
                file,
                line: lineOf(node),
                message: 'Tool .execute() called outside the authorized tool dispatch seam',
                remediation: 'Route all tool execution through the single tool-dispatch seam.',
              }),
            )
          }
        }
        if (methodName === 'register') {
          const objText = node.expression.expression.getText(sf)
          const argument = node.arguments[0]
          if (
            argument !== undefined &&
            (objText.includes('registry') || objText.includes('Registry') || objText.includes('Tools'))
          ) {
            const resolved = resolveToolCapability(argument, analysis, file, node, 0)
            if (resolved.invalid !== undefined) {
              violations.push(
                makeViolation({
                  ruleId: 'ARCH-READINESS-TOOL-CAPABILITY',
                  file,
                  line: lineOf(node),
                  message: `Unclassified tool registration: ${resolved.invalid}`,
                  remediation:
                    'Register only tools with declared execution capability metadata; a variable name never classifies a tool.',
                }),
              )
              hasRealToolRegistration = true
            }
            for (const kind of resolved.kinds) {
              if (kind === 'sandbox') {
                const unwrappedArgument = unwrapExpression(argument)
                reportSandboxToolViolation(
                  file,
                  lineOf(node),
                  ts.isObjectLiteralExpression(unwrappedArgument)
                    ? objectLiteralStringName(unwrappedArgument) ?? argument.getText(sf)
                    : argument.getText(sf),
                )
              }
            }
          }
        }
      }
      ts.forEachChild(node, visitRegistrations)
    }
    visitRegistrations(sf)
  }

  for (const edge of edges) {
    if (
      edge.fromFile.startsWith('apps/sidecar/src/') &&
      edge.toTarget.variant === 'layer' &&
      edge.toTarget.file === 'apps/sidecar/src/sandbox/docker.ts' &&
      edge.fromFile !== ALLOWED_SANDBOX_OWNER
    ) {
      violations.push(
        makeViolation({
          ruleId: 'ARCH-SANDBOX-AUTHORITY',
          file: edge.fromFile,
          line: edge.line,
          edge: {
            fromLayer: edge.fromLayer,
            toLayerOrClass: 'sandbox-backend',
            specifier: edge.specifier,
            kind: edge.kind,
          },
          message: 'docker-sandbox-backend.ts imported outside SandboxManager composition seam',
          remediation: 'Consume SandboxManager instead of importing DockerSandboxBackend directly.',
        }),
      )
    }
    if (
      (edge.fromFile === 'apps/sidecar/src/agent/runtime.ts' || edge.fromFile === 'apps/sidecar/src/server.ts') &&
      edge.toTarget.variant === 'layer' &&
      edge.toTarget.file === ALLOWED_SANDBOX_OWNER
    ) {
      hasSandboxInRun = true
    }
  }

  const r = readiness
  if (r.realToolsEnabled && (!r.sandboxIntegrated || !r.permissionEnginePresent || r.requiredBeforeRealTools.length > 0)) {
    violations.push(
      makeViolation({
        ruleId: 'ARCH-READINESS-REAL-TOOL',
        file: 'docs/architecture/layers.json',
        line: 1,
        message: 'readiness.realToolsEnabled cannot be true while sandboxIntegrated/permissionEnginePresent is false or requiredBeforeRealTools is non-empty',
        remediation: 'Keep realToolsEnabled false until all readiness prerequisites are wired and evidenced.',
      }),
    )
  }
  if ((r.realToolsEnabled || hasRealToolRegistration) && !r.sandboxIntegrated && !hasSandboxInRun) {
    violations.push(
      makeViolation({
        ruleId: 'ARCH-READINESS-SANDBOX-UNWIRED',
        file: 'docs/architecture/layers.json',
        line: 1,
        message: 'Real tool readiness/registration declared without SandboxManager wired into the run composition',
        remediation: 'Wire SandboxManager into the agent run composition before enabling non-fixture tools.',
      }),
    )
  }
  const wiredPermissions = edges.some(
    (edge) =>
      (edge.fromFile === 'apps/sidecar/src/server.ts' ||
        edge.fromFile === 'apps/sidecar/src/agent/runtime.ts') &&
      edge.toTarget.variant === 'layer' &&
      edge.toTarget.file === 'apps/sidecar/src/permissions/index.ts',
  )
  if (r.realToolsEnabled && !wiredPermissions) {
    violations.push(
      makeViolation({
        ruleId: 'ARCH-READINESS-PERMISSION-UNWIRED',
        file: 'docs/architecture/layers.json',
        line: 1,
        message: 'readiness.realToolsEnabled requires the permission engine wired into run composition',
        remediation:
          'Import apps/sidecar/src/permissions/index.ts from server.ts or agent/runtime.ts before enabling real tools.',
      }),
    )
  }
  for (const file of sandboxToolFiles) {
    const sf = fileSources.get(file)
    if (sf === undefined) continue
    const hostExecution = /from\s+["'](?:node:)?child_process["']|Bun\.spawn(?:Sync)?\s*\(/.exec(
      sf.getFullText(),
    )
    if (hostExecution === null) continue
    violations.push(
      makeViolation({
        ruleId: 'ARCH-REAL-TOOL-SANDBOX-ONLY',
        file,
        line: sf.getLineAndCharacterOfPosition(hostExecution.index).line + 1,
        message: 'Sandbox-capability tools must execute through SandboxManager, never a host process',
        remediation:
          'Remove host process execution from the file declaring a sandbox tool; run commands through SandboxManager.',
      }),
    )
  }
}

export interface CargoMetadataDependency {
  name: string
  kind?: string | null
  path?: string | null
}

export interface CargoMetadataPackage {
  id: string
  name: string
  manifest_path: string
  dependencies: CargoMetadataDependency[]
}

export interface CargoMetadataPayload {
  packages?: CargoMetadataPackage[]
  workspace_members?: string[]
}

function normalizeCrateName(name: string): string {
  return name.trim().toLowerCase().replaceAll('_', '-')
}

export function validateCargoMetadataPackages(
  metadata: CargoMetadataPayload,
  nativeRelDir: string,
  violations: ArchitectureViolation[],
): void {
  const packages = metadata.packages ?? []
  const workspaceSet = new Set(metadata.workspace_members ?? [])
  const memberPackages =
    workspaceSet.size > 0
      ? packages.filter((pkg) => workspaceSet.has(pkg.id))
      : packages.filter((pkg) => pkg.manifest_path.replaceAll('\\', '/').includes(nativeRelDir))

  const targetPackages = memberPackages.length > 0 ? memberPackages : packages.slice(0, 1)
  const manifestFile = `${nativeRelDir}/Cargo.toml`

  for (const pkg of targetPackages) {
    for (const dep of pkg.dependencies ?? []) {
      const normalized = normalizeCrateName(dep.name)
      if (FORBIDDEN_NATIVE_UI_CRATES.has(normalized)) {
        violations.push(
          makeViolation({
            ruleId: 'DEP-DENY-10',
            file: manifestFile,
            line: 1,
            edge: { fromLayer: 'native-desktop', toLayerOrClass: normalized, specifier: dep.name, kind: 'manifest' },
            message: `Forbidden direct dependency "${dep.name}" in ${manifestFile}; native desktop must use gpui-kit alone for UI`,
            remediation: 'Remove the forbidden UI/Tauri/WebView crate from apps/desktop/native/Cargo.toml and use gpui-kit.',
          }),
        )
      }
      if (FORBIDDEN_RUST_CRATES.includes(normalized)) {
        violations.push(
          makeViolation({
            ruleId: 'DEP-DENY-11',
            file: manifestFile,
            line: 1,
            edge: { fromLayer: 'native-desktop', toLayerOrClass: normalized, specifier: dep.name, kind: 'manifest' },
            message: `Forbidden provider/container crate "${dep.name}" in ${manifestFile}`,
            remediation: 'Keep provider HTTP clients and container APIs inside apps/sidecar.',
          }),
        )
      }
      if (dep.path) {
        const depPath = dep.path.replaceAll('\\', '/')
        if (depPath.includes('packages/ai') || depPath.includes('apps/sidecar') || depPath.includes('apps/desktop/src')) {
          violations.push(
            makeViolation({
              ruleId: 'DEP-DENY-10',
              file: manifestFile,
              line: 1,
              edge: { fromLayer: 'native-desktop', toLayerOrClass: depPath, specifier: depPath, kind: 'manifest' },
              message: `Forbidden local path dependency "${dep.path}" in ${manifestFile}`,
              remediation: 'Keep apps/desktop/native isolated from packages/ai and apps/sidecar.',
            }),
          )
        }
      }
    }
  }
}

function classifyNativeModuleLayer(relFile: string): string | null {
  const prefix = 'apps/desktop/native/src/'
  if (!relFile.startsWith(prefix)) return null
  const inner = relFile.slice(prefix.length)
  if (inner === 'main.rs') return 'main'
  if (inner === 'app.rs') return 'app'
  if (inner === 'contracts.rs' || inner.startsWith('contracts/')) return 'contracts'
  if (inner === 'transport.rs' || inner.startsWith('transport/')) return 'transport'
  if (inner === 'platform.rs' || inner.startsWith('platform/')) return 'platform'
  const featureMatch = /^features\/([^/.]+)(?:\.rs|\/)/.exec(inner)
  if (featureMatch?.[1]) return `feature:${featureMatch[1]}`
  return null
}

function expandRustCrateUsePaths(lineText: string): string[] {
  const paths: string[] = []
  const singleMatch = /\buse\s+crate::([a-zA-Z0-9_:]+)\s*;/.exec(lineText)
  if (singleMatch?.[1] && !singleMatch[1].includes('{')) {
    paths.push(singleMatch[1])
    return paths
  }
  const groupMatch = /\buse\s+crate::([a-zA-Z0-9_:]+)::\{([^}]+)\}/.exec(lineText)
  if (groupMatch?.[1] && groupMatch[2]) {
    const base = groupMatch[1]
    for (const part of groupMatch[2].split(',')) {
      const cleaned = part.trim().split(/\s+as\s+/)[0]?.trim() ?? ''
      if (cleaned && cleaned !== 'self') paths.push(`${base}::${cleaned}`)
      else if (cleaned === 'self') paths.push(base)
    }
    return paths
  }
  const rootGroupMatch = /\buse\s+crate::\{([^}]+)\}/.exec(lineText)
  if (rootGroupMatch?.[1]) {
    for (const part of rootGroupMatch[1].split(',')) {
      const cleaned = part.trim().split(/\s+as\s+/)[0]?.trim() ?? ''
      if (cleaned) paths.push(cleaned)
    }
  }
  const inlineRefs = lineText.matchAll(/\bcrate::([a-zA-Z0-9_:]+)/g)
  for (const m of inlineRefs) {
    if (m[1]) paths.push(m[1])
  }
  return paths
}

function isAllowedNativeCrateImport(sourceLayer: string, targetPath: string): { allowed: boolean; reason?: string } {
  const segs = targetPath.split('::').filter(Boolean)
  const top = segs[0] ?? ''
  if (!top) return { allowed: true }

  if (sourceLayer === 'contracts') {
    if (top !== 'contracts') {
      return { allowed: false, reason: `contracts must remain a pure leaf module and cannot import crate::${targetPath}` }
    }
    return { allowed: true }
  }
  if (sourceLayer === 'transport' || sourceLayer === 'platform') {
    if (top !== 'contracts' && top !== sourceLayer) {
      return { allowed: false, reason: `${sourceLayer} may depend only on contracts (cannot import crate::${targetPath})` }
    }
    return { allowed: true }
  }
  if (sourceLayer.startsWith('feature:')) {
    const ownFeature = sourceLayer.slice('feature:'.length)
    if (top === 'app' || top === 'main') {
      return { allowed: false, reason: `feature "${ownFeature}" must not depend on shell module crate::${top}` }
    }
    if (top === 'features') {
      const targetFeature = segs[1]
      if (targetFeature && targetFeature !== ownFeature && segs.length > 2) {
        return {
          allowed: false,
          reason: `feature "${ownFeature}" must not deep-import internal module crate::${targetPath} of sibling feature "${targetFeature}"`,
        }
      }
    }
    return { allowed: true }
  }
  return { allowed: true }
}

function evaluateNativeDesktopRules(
  config: LoadedConfig,
  violations: ArchitectureViolation[],
  exceptionsApplied: ExceptionApplied[],
): void {
  const nativeRelDir = 'apps/desktop/native'
  const nativeAbsDir = join(config.root, nativeRelDir)
  // The old desktop lived beside the native crate, outside its web-file scan.
  for (const entry of ['src', 'src-tauri', 'test', 'index.html', 'package.json', 'vite.config.ts', 'tsconfig.json', 'bunfig.toml']) {
    const file = `apps/desktop/${entry}`
    if (!existsSync(join(config.root, file))) continue
    violations.push(
      makeViolation({
        ruleId: 'DEP-DENY-12',
        file,
        line: 1,
        message: `Retired desktop path "${file}" has been restored`,
        remediation: 'Keep desktop code and tests in apps/desktop/native and historical records in specs/.',
      }),
    )
  }
  if (!existsSync(nativeAbsDir)) {
    return
  }

  // DEP-DENY-12: Forbid web frontend files inside apps/desktop/native
  const visitWebCheck = (dir: string): void => {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      if (entry.isDirectory()) {
        if (entry.name === 'target' || entry.name === '.git') continue
        visitWebCheck(join(dir, entry.name))
        continue
      }
      if (!entry.isFile()) continue
      const lower = entry.name.toLowerCase()
      const relFile = toRepoPath(config.root, join(dir, entry.name))
      const isForbiddenExt = FORBIDDEN_NATIVE_WEB_EXTENSIONS.some((ext) => lower.endsWith(ext))
      if (isForbiddenExt || FORBIDDEN_NATIVE_WEB_FILENAMES.has(lower)) {
        violations.push(
          makeViolation({
            ruleId: 'DEP-DENY-12',
            file: relFile,
            line: 1,
            edge: { fromLayer: 'native-desktop', toLayerOrClass: 'web-frontend-files', specifier: entry.name, kind: 'manifest' },
            message: `Forbidden web frontend file "${entry.name}" inside native desktop path ${nativeRelDir}`,
            remediation: 'Keep React/TS/JS/HTML/CSS/Vite/Tailwind files out of apps/desktop/native/.',
          }),
        )
      }
    }
  }
  visitWebCheck(nativeAbsDir)

  // Cargo metadata verification for direct UI/backend dependencies (never banning transitive gpui-kit internals)
  const cargoPath = join(nativeAbsDir, 'Cargo.toml')
  if (existsSync(cargoPath)) {
    const proc = spawnSync('cargo', ['metadata', '--no-deps', '--format-version', '1', '--manifest-path', resolve(cargoPath)], {
      encoding: 'utf8',
    })
    if (proc.status !== 0 || proc.error) {
      const detail = proc.stderr?.trim() || proc.error?.message || `exit ${String(proc.status)}`
      violations.push(
        makeViolation({
          ruleId: 'ARCH-CARGO-METADATA-FAILED',
          file: `${nativeRelDir}/Cargo.toml`,
          line: 1,
          message: `cargo metadata --no-deps failed for ${nativeRelDir}/Cargo.toml: ${detail}`,
          remediation: 'Fix apps/desktop/native/Cargo.toml so Cargo metadata succeeds cleanly.',
        }),
      )
    } else {
      try {
        const parsed = JSON.parse(proc.stdout) as CargoMetadataPayload
        validateCargoMetadataPackages(parsed, nativeRelDir, violations)
      } catch (error) {
        violations.push(
          makeViolation({
            ruleId: 'ARCH-CARGO-METADATA-FAILED',
            file: `${nativeRelDir}/Cargo.toml`,
            line: 1,
            message: `Unable to parse cargo metadata JSON: ${(error as Error).message}`,
            remediation: 'Verify Cargo output for apps/desktop/native/Cargo.toml.',
          }),
        )
      }
    }
  }

  const deny10 = findRule(config, 'DEP-DENY-10')
  const deny11 = findRule(config, 'DEP-DENY-11')
  const rustFiles = [...walkRustFiles(config.root, `${nativeRelDir}/src`), ...walkRustFiles(config.root, `${nativeRelDir}/tests`)]

  for (const file of rustFiles) {
    const text = readFileSync(join(config.root, file), 'utf8')
    const lines = text.split(/\r?\n/)
    const sourceLayer = classifyNativeModuleLayer(file)

    for (let i = 0; i < lines.length; i += 1) {
      const lineText = lines[i] ?? ''
      const trimmed = lineText.trim()
      if (trimmed.startsWith('//')) continue

      for (const forbiddenCratePath of FORBIDDEN_NATIVE_RUST_PATHS) {
        const re = new RegExp(`(^|[^a-zA-Z0-9_])${forbiddenCratePath}::`)
        if (re.test(lineText)) {
          if (!checkException(deny10, file, exceptionsApplied)) {
            violations.push(
              makeViolation({
                ruleId: 'DEP-DENY-10',
                file,
                line: i + 1,
                edge: { fromLayer: 'native-desktop', toLayerOrClass: forbiddenCratePath, specifier: `${forbiddenCratePath}::`, kind: 'rust-symbol' },
                message: `Forbidden direct crate path "${forbiddenCratePath}::" in native desktop; import through gpui_kit::*`,
                remediation: 'Use gpui_kit::* / gpui_kit::{component, base, assets, platform} exclusively.',
              }),
            )
          }
        }
      }

      if (
        lineText.includes('@openagent/ai') ||
        lineText.includes('apps/sidecar') ||
        lineText.includes('packages/ai') ||
        lineText.includes('apps/desktop/src')
      ) {
        if (!checkException(deny10, file, exceptionsApplied)) {
          violations.push(
            makeViolation({
              ruleId: 'DEP-DENY-10',
              file,
              line: i + 1,
              edge: { fromLayer: 'native-desktop', toLayerOrClass: 'cross-runtime', specifier: trimmed, kind: 'rust-symbol' },
              message: 'Native desktop source references forbidden AI SDK, sidecar source, or a removed web frontend path',
              remediation: 'Communicate with the sidecar solely via authenticated loopback HTTP/SSE.',
            }),
          )
        }
      }

      for (const crate of FORBIDDEN_RUST_CRATES) {
        if (new RegExp(`(^|[^a-zA-Z0-9_])${crate}::`).test(lineText)) {
          if (!checkException(deny11, file, exceptionsApplied)) {
            violations.push(
              makeViolation({
                ruleId: 'DEP-DENY-11',
                file,
                line: i + 1,
                edge: { fromLayer: 'native-desktop', toLayerOrClass: crate, specifier: crate, kind: 'rust-symbol' },
                message: `Forbidden crate/symbol "${crate}" in native desktop`,
                remediation: 'Keep provider HTTP and container calls inside apps/sidecar.',
              }),
            )
          }
        }
      }

      for (const procSym of FORBIDDEN_RUST_PROCESS_CRATES) {
        if (lineText.includes(procSym) || /\bCommand::new\s*\(/.test(lineText)) {
          if (!checkException(deny11, file, exceptionsApplied)) {
            violations.push(
              makeViolation({
                ruleId: 'DEP-DENY-11',
                file,
                line: i + 1,
                edge: { fromLayer: 'native-desktop', toLayerOrClass: 'process-spawn', specifier: 'Command::new', kind: 'rust-symbol' },
                message: 'Unallowlisted child-process spawn in native desktop Rust source',
                remediation: 'Restrict Command::new to allowlisted platform/supervisor.rs, platform/gateway.rs, platform/gateway/container.rs, platform/hound.rs, platform/browser.rs, and the live gateway container test.',
              }),
            )
          }
          break
        }
      }

      if (sourceLayer) {
        for (const cratePath of expandRustCrateUsePaths(lineText)) {
          const check = isAllowedNativeCrateImport(sourceLayer, cratePath)
          if (!check.allowed) {
            violations.push(
              makeViolation({
                ruleId: 'ARCH-NATIVE-LAYER-BOUNDARY',
                file,
                line: i + 1,
                edge: { fromLayer: sourceLayer, toLayerOrClass: cratePath, specifier: `crate::${cratePath}`, kind: 'rust-symbol' },
                message: check.reason ?? `Invalid native module dependency crate::${cratePath}`,
                remediation: 'Preserve downward capability boundaries: main/app -> features -> {transport, platform} -> contracts.',
              }),
            )
          }
        }
      }
    }
  }
}

const NATIVE_RAW_INTERACTION_TOKENS = [
  '.on_mouse_down(',
  '.on_mouse_up(',
  '.on_scroll_wheel(',
  '.cursor_pointer()',
]
const NATIVE_COMPONENT_POLICY_SURFACES: Array<{ file: string; modules: string[] }> = [
  {
    file: 'apps/desktop/native/src/features/chat/turn.rs',
    modules: ['alert', 'attachment', 'bubble', 'clipboard', 'description_list', 'marker', 'message'],
  },
  {
    file: 'apps/desktop/native/src/features/chat/activity.rs',
    modules: ['alert', 'collapsible', 'description_list', 'group_box', 'marker', 'tag'],
  },
  {
    file: 'apps/desktop/native/src/features/chat/sources.rs',
    modules: ['avatar', 'group_box', 'hover_card'],
  },
  {
    file: 'apps/desktop/native/src/features/chat/chat_view.rs',
    modules: ['alert', 'attachment', 'empty', 'input', 'marker', 'message_scroller', 'popover'],
  },
  {
    file: 'apps/desktop/native/src/features/workspace/mod.rs',
    modules: ['select'],
  },
  {
    file: 'apps/desktop/native/src/features/workspace/sidebar.rs',
    modules: ['button', 'sidebar'],
  },
  {
    file: 'apps/desktop/native/src/features/workspace/settings.rs',
    modules: ['alert', 'form', 'group_box', 'kbd', 'marker', 'radio', 'select'],
  },
  {
    file: 'apps/desktop/native/src/features/workspace/runtime.rs',
    modules: ['clipboard', 'description_list', 'status_bar'],
  },
  {
    file: 'apps/desktop/native/src/features/providers/mod.rs',
    modules: ['alert', 'collapsible', 'empty', 'input', 'skeleton', 'tag'],
  },
  {
    file: 'apps/desktop/native/src/features/providers/connections_view.rs',
    modules: ['alert', 'empty', 'form', 'input', 'marker', 'radio', 'skeleton', 'tag'],
  },
]


function evaluateNativeComponentPolicy(
  root: string,
  violations: ArchitectureViolation[],
  exceptionsApplied: ExceptionApplied[],
): void {
  const policyRule: DependencyRule = {
    id: 'ARCH-NATIVE-COMPONENT-POLICY',
    from: 'native-desktop',
    targets: ['gpui-kit-component'],
    kind: 'deny',
    rationale: 'Native desktop UI must use official GPUI Kit components, not hand-rolled interactive elements',
    enforcement: 'manifest',
    exceptions: [],
  }
  const nativeRelDir = 'apps/desktop/native'

  for (const file of walkRustFiles(root, `${nativeRelDir}/src`)) {
    const text = readFileSync(join(root, file), 'utf8')
    const lines = text.split(/\r?\n/)
    for (let i = 0; i < lines.length; i += 1) {
      const lineText = lines[i] ?? ''
      if (lineText.trim().startsWith('//')) continue
      for (const token of NATIVE_RAW_INTERACTION_TOKENS) {
        if (lineText.includes(token)) {
          if (!checkException(policyRule, file, exceptionsApplied)) {
            violations.push(
              makeViolation({
                ruleId: 'ARCH-NATIVE-COMPONENT-POLICY',
                file,
                line: i + 1,
                edge: { fromLayer: 'native-desktop', toLayerOrClass: 'gpui-kit-component', specifier: token, kind: 'rust-symbol' },
                message: `Hand-rolled interaction "${token}" in native desktop; use the GPUI Kit component that owns this behavior`,
                remediation: 'Search gpui_kit::component for the component (Button, Input, Radio, Select, Checkbox, Switch, etc.) and use it instead of raw pointer styling.',
              }),
            )
          }
        }
      }
    }
  }

  for (const surface of NATIVE_COMPONENT_POLICY_SURFACES) {
    if (!existsSync(join(root, surface.file))) continue
    const text = readFileSync(join(root, surface.file), 'utf8')
    for (const moduleName of surface.modules) {
      const pattern = new RegExp(`(^|[^a-zA-Z0-9_])${moduleName}::`, 'm')
      if (!pattern.test(text)) {
        if (!checkException(policyRule, surface.file, exceptionsApplied)) {
          violations.push(
            makeViolation({
              ruleId: 'ARCH-NATIVE-COMPONENT-POLICY',
              file: surface.file,
              line: 1,
              edge: { fromLayer: 'native-desktop', toLayerOrClass: 'gpui-kit-component', specifier: `gpui_kit::component::${moduleName}`, kind: 'rust-symbol' },
              message: `Native surface no longer composes official GPUI Kit module "${moduleName}"`,
              remediation: 'Restore the official gpui_kit::component replacement or document an exception with upstream catalog evidence.',
            }),
          )
        }
      }
    }
  }
}

export function evaluateRules(config: LoadedConfig, edges: ImportEdge[], files: string[]): RuleEvalResult {
  const violations: ArchitectureViolation[] = []
  const exceptionsApplied: ExceptionApplied[] = []

  evaluateManifestRules(config, violations)
  evaluateImportEdges(config, edges, violations, exceptionsApplied)
  evaluateAstSourceRules(config, files, violations, exceptionsApplied)
  evaluateNativeDesktopRules(config, violations, exceptionsApplied)
  evaluateNativeComponentPolicy(config.root, violations, exceptionsApplied)
  evaluateOwnershipRules(config, violations)
  evaluateContractRules(config, violations)
  evaluateAuthorityAndReadiness(config, edges, violations)

  return { violations, exceptionsApplied }
}
