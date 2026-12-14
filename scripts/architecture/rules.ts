/**
 * @file Architecture rule evaluators (013 T015).
 *
 * Enforces DEP-ALLOW-01..05, DEP-DENY-01..09, ownership registry invariants
 * (ARCH-OWNERSHIP-*), contract drift invariants (ARCH-CONTRACT-*), and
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
const FORBIDDEN_PRESENTATION_PLATFORM = new Set([
  'node:fs',
  'node:child_process',
  'node:net',
  'node:http',
  'child_process',
  'fs',
  'net',
  'http',
])
const ALLOWED_SIDECAR_CLIENT = 'apps/desktop/src/transport/sidecar-client.ts'
const ALLOWED_TAURI_IPC = 'apps/desktop/src/transport/tauri-ipc.ts'
const ALLOWED_TOOL_DISPATCH = new Set([
  'apps/sidecar/src/agent-tools.ts',
  'apps/sidecar/src/tool-dispatch.ts',
])
const ALLOWED_SANDBOX_OWNER = 'apps/sidecar/src/sandbox-manager.ts'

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

function readPackageDeps(root: string, memberDir: string): string[] {
  const pkgPath = join(root, memberDir, 'package.json')
  if (!existsSync(pkgPath)) return []
  const pkg = readJson(pkgPath) as {
    dependencies?: Record<string, string>
    devDependencies?: Record<string, string>
    peerDependencies?: Record<string, string>
  }
  return [
    ...Object.keys(pkg.dependencies ?? {}),
    ...Object.keys(pkg.devDependencies ?? {}),
    ...Object.keys(pkg.peerDependencies ?? {}),
  ].sort()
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

  const desktopDeps = readRuntimeDeps(config.root, 'apps/desktop')
  const allowedDesktopRuntime = (name: string): boolean =>
    name === 'react' ||
    name === 'react-dom' ||
    name.startsWith('@astryxdesign/') ||
    name === '@tauri-apps/api' ||
    name === '@stylexjs/stylex' ||
    name === 'lucide-react'
  for (const [dep, version] of Object.entries(desktopDeps)) {
    if (version.startsWith('workspace:') || dep.startsWith('@openagent/') || !allowedDesktopRuntime(dep)) {
      violations.push(
        makeViolation({
          ruleId: version.startsWith('workspace:') || dep.startsWith('@openagent/') ? 'DEP-ALLOW-03' : 'ARCH-MANIFEST-EDGE',
          file: 'apps/desktop/package.json',
          line: 1,
          edge: { fromLayer: 'presentation', toLayerOrClass: dep, specifier: dep, kind: 'manifest' },
          message: `apps/desktop dependency "${dep}" violates DEP-ALLOW-03`,
          remediation: 'Keep apps/desktop dependencies restricted to approved presentation libraries.',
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
  const deny04 = findRule(config, 'DEP-DENY-04')
  const deny05 = findRule(config, 'DEP-DENY-05')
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
          fromFile === 'apps/sidecar/src/agent-runtime.ts' ||
          fromFile === 'apps/sidecar/src/agent-routes.ts'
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
        (toTarget.variant === 'layer' && (toTarget.layerId === 'presentation' || toTarget.layerId === 'native-shell')) ||
        (toTarget.variant === 'external' &&
          (toTarget.packageId === 'react' ||
            toTarget.packageId === 'react-dom' ||
            toTarget.packageId.startsWith('@astryxdesign/') ||
            toTarget.packageId.startsWith('@tauri-apps/')))
      ) {
        if (!checkException(deny03, fromFile, exceptionsApplied)) {
          const targetLabel = toTarget.variant === 'layer' ? toTarget.layerId : toTarget.packageId
          violations.push(
            makeViolation({
              ruleId: 'DEP-DENY-03',
              file: fromFile,
              line,
              edge: { fromLayer, toLayerOrClass: targetLabel, specifier, kind },
              message: `Sidecar must not import presentation/UI target "${targetLabel}"`,
              remediation: 'Keep UI rendering and Tauri bindings strictly inside apps/desktop.',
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

    // DEP-DENY-04, DEP-DENY-05, DEP-DENY-09 (from presentation)
    if (fromLayer === 'presentation') {
      const crossesToAiOrSidecar =
        (toTarget.variant === 'entry' && (toTarget.packageId === '@openagent/ai' || toTarget.packageId === '@openagent/sidecar')) ||
        (toTarget.variant === 'layer' && (toTarget.layerId === 'ai' || toTarget.layerId === 'sidecar')) ||
        specifier === '@openagent/ai' ||
        specifier.startsWith('@openagent/ai/') ||
        specifier === '@openagent/sidecar'
      if (crossesToAiOrSidecar) {
        if (toTarget.variant === 'entry' && toTarget.entry === '@openagent/ai/internal') {
          if (!checkException(deny09, fromFile, exceptionsApplied)) {
            violations.push(
              makeViolation({
                ruleId: 'DEP-DENY-09',
                file: fromFile,
                line,
                edge: { fromLayer, toLayerOrClass: '@openagent/ai/internal', specifier, kind },
                message: 'Presentation must not import "@openagent/ai/internal"',
                remediation: 'Call the sidecar over HTTP/SSE via transport/sidecar-client.ts instead.',
              }),
            )
          }
        }
        if (!checkException(deny04, fromFile, exceptionsApplied)) {
          const targetLabel =
            toTarget.variant === 'layer'
              ? toTarget.layerId
              : toTarget.variant === 'entry'
                ? toTarget.packageId
                : specifier
          violations.push(
            makeViolation({
              ruleId: 'DEP-DENY-04',
              file: fromFile,
              line,
              edge: { fromLayer, toLayerOrClass: targetLabel, specifier, kind },
              message: 'Presentation code imports the AI SDK or sidecar source directly.',
              remediation: 'Call the sidecar through transport/sidecar-client.ts instead.',
            }),
          )
        }
      }

      const isPresentationTest = fromFile.startsWith('apps/desktop/test/')
      if (!isPresentationTest && toTarget.variant === 'platform') {
        const mod = toTarget.module
        if (FORBIDDEN_PRESENTATION_PLATFORM.has(mod) || mod.startsWith('bun:')) {
          if (!checkException(deny05, fromFile, exceptionsApplied)) {
            violations.push(
              makeViolation({
                ruleId: 'DEP-DENY-05',
                file: fromFile,
                line,
                edge: { fromLayer, toLayerOrClass: `platform:${mod}`, specifier, kind },
                message: `Presentation code must not import platform module "${mod}"`,
                remediation: 'Delegate filesystem or process operations to sidecar HTTP or Tauri IPC.',
              }),
            )
          }
        }
      }
    }

    const targetsNativeDesktop =
      (toTarget.variant === 'layer' && toTarget.layerId === 'native-desktop') ||
      (toTarget.variant === 'layer' && Boolean(toTarget.file?.startsWith('apps/desktop/native/'))) ||
      specifier.includes('apps/desktop/native') ||
      (fromLayer === 'presentation' && (specifier.startsWith('../native/') || specifier.startsWith('./native/')))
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
            remediation: 'Keep legacy presentation, sidecar, and AI SDK decoupled from apps/desktop/native.',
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
  const deny05 = findRule(config, 'DEP-DENY-05')
  const deny06 = findRule(config, 'DEP-DENY-06')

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

    if (layer === 'presentation' && file.startsWith('apps/desktop/src/')) {
      const visitPres = (node: ts.Node): void => {
        if (ts.isCallExpression(node)) {
          if (ts.isIdentifier(node.expression)) {
            const callee = node.expression.text
            if (callee === 'fetch' && file !== ALLOWED_SIDECAR_CLIENT) {
              if (!checkException(deny06, file, exceptionsApplied)) {
                violations.push(
                  makeViolation({
                    ruleId: 'DEP-DENY-06',
                    file,
                    line: lineOf(node),
                    edge: { fromLayer: 'presentation', toLayerOrClass: 'off-transport-fetch', specifier: 'fetch', kind: 'ast-call' },
                    message: 'Off-transport fetch() call outside transport/sidecar-client.ts',
                    remediation: 'Route all sidecar HTTP calls through apps/desktop/src/transport/sidecar-client.ts.',
                  }),
                )
              }
            } else if (callee === 'invoke' && file !== ALLOWED_TAURI_IPC) {
              if (!checkException(deny06, file, exceptionsApplied)) {
                violations.push(
                  makeViolation({
                    ruleId: 'DEP-DENY-06',
                    file,
                    line: lineOf(node),
                    edge: { fromLayer: 'presentation', toLayerOrClass: 'off-transport-invoke', specifier: 'invoke', kind: 'ast-call' },
                    message: 'Off-transport invoke() call outside transport/tauri-ipc.ts',
                    remediation: 'Route all Tauri IPC calls through apps/desktop/src/transport/tauri-ipc.ts.',
                  }),
                )
              }
            }
          } else if (
            ts.isPropertyAccessExpression(node.expression) &&
            ts.isIdentifier(node.expression.expression) &&
            node.expression.expression.text === 'Bun' &&
            node.expression.name.text === 'spawn'
          ) {
            if (!checkException(deny05, file, exceptionsApplied)) {
              violations.push(
                makeViolation({
                  ruleId: 'DEP-DENY-05',
                  file,
                  line: lineOf(node),
                  edge: { fromLayer: 'presentation', toLayerOrClass: 'Bun.spawn', specifier: 'Bun.spawn', kind: 'ast-call' },
                  message: 'Presentation code must not call Bun.spawn()',
                  remediation: 'Remove process spawning from apps/desktop/src/.',
                }),
              )
            }
          }
        } else if (ts.isNewExpression(node) && ts.isIdentifier(node.expression)) {
          const ctor = node.expression.text
          if ((ctor === 'EventSource' || ctor === 'XMLHttpRequest') && file !== ALLOWED_SIDECAR_CLIENT) {
            if (!checkException(deny06, file, exceptionsApplied)) {
              violations.push(
                makeViolation({
                  ruleId: 'DEP-DENY-06',
                  file,
                  line: lineOf(node),
                  edge: { fromLayer: 'presentation', toLayerOrClass: 'off-transport-fetch', specifier: ctor, kind: 'ast-call' },
                  message: `Off-transport new ${ctor}() outside transport/sidecar-client.ts`,
                  remediation: 'Route all streaming/HTTP transport through apps/desktop/src/transport/sidecar-client.ts.',
                }),
              )
            }
          }
        }
        ts.forEachChild(node, visitPres)
      }
      visitPres(sf)
    }
  }
}

function evaluateNativeShellRules(
  config: LoadedConfig,
  violations: ArchitectureViolation[],
  exceptionsApplied: ExceptionApplied[],
): { commandsFound: string[] } {
  const deny07 = findRule(config, 'DEP-DENY-07')
  const cargoPath = join(config.root, 'apps', 'desktop', 'src-tauri', 'Cargo.toml')
  if (existsSync(cargoPath)) {
    const cargoText = readFileSync(cargoPath, 'utf8')
    const lines = cargoText.split(/\r?\n/)
    for (const [idx, lineText] of lines.entries()) {
      for (const crate of FORBIDDEN_RUST_CRATES) {
        if (new RegExp(`^\\s*${crate}\\s*=`).test(lineText)) {
          violations.push(
            makeViolation({
              ruleId: 'DEP-DENY-07',
              file: 'apps/desktop/src-tauri/Cargo.toml',
              line: idx + 1,
              edge: { fromLayer: 'native-shell', toLayerOrClass: crate, specifier: crate, kind: 'manifest' },
              message: `Forbidden provider/container crate "${crate}" in native shell Cargo.toml`,
              remediation: 'Keep HTTP provider calls and container execution inside apps/sidecar.',
            }),
          )
        }
      }
    }
  }

  const commandsFound: string[] = []
  const rustFiles = walkRustFiles(config.root, 'apps/desktop/src-tauri/src')
  for (const file of rustFiles) {
    const text = readFileSync(join(config.root, file), 'utf8')
    const lines = text.split(/\r?\n/)
    for (let i = 0; i < lines.length; i += 1) {
      const lineText = lines[i] ?? ''
      if (/^\s*#\[tauri::command\]/.test(lineText)) {
        for (let j = i + 1; j < Math.min(lines.length, i + 6); j += 1) {
          const fnMatch = /^\s*(?:pub\s+)?(?:async\s+)?fn\s+([a-zA-Z0-9_]+)\s*\(/.exec(lines[j] ?? '')
          if (fnMatch?.[1]) {
            commandsFound.push(fnMatch[1])
            break
          }
        }
      }
      for (const crate of FORBIDDEN_RUST_CRATES) {
        if (new RegExp(`\\b${crate}\\b`).test(lineText)) {
          if (!checkException(deny07, file, exceptionsApplied)) {
            violations.push(
              makeViolation({
                ruleId: 'DEP-DENY-07',
                file,
                line: i + 1,
                edge: { fromLayer: 'native-shell', toLayerOrClass: crate, specifier: crate, kind: 'rust-symbol' },
                message: `Forbidden crate/symbol "${crate}" in native shell`,
                remediation: 'Keep provider HTTP and container calls in apps/sidecar.',
              }),
            )
          }
        }
      }
      for (const procSym of FORBIDDEN_RUST_PROCESS_CRATES) {
        if (lineText.includes(procSym) || /\bCommand::new\s*\(/.test(lineText)) {
          if (!checkException(deny07, file, exceptionsApplied)) {
            violations.push(
              makeViolation({
                ruleId: 'DEP-DENY-07',
                file,
                line: i + 1,
                edge: { fromLayer: 'native-shell', toLayerOrClass: 'process-spawn', specifier: 'Command::new', kind: 'rust-symbol' },
                message: 'Unallowlisted child-process spawn in native shell Rust source',
                remediation: 'Restrict Command::new to allowlisted supervisor.rs and browser.rs.',
              }),
            )
          }
          break
        }
      }
    }
  }
  return { commandsFound }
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
  commandsFound: string[],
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

  const agentTypesPath = join(config.root, 'apps', 'sidecar', 'src', 'agent-types.ts')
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
                  file: 'apps/sidecar/src/agent-types.ts',
                  line: agentSf.getLineAndCharacterOfPosition(member.getStart(agentSf)).line + 1,
                  message: `Agent SSE event "${evName}" missing from docs/architecture/contracts.json sseEvents`,
                  remediation: 'Keep agent-types.ts SSE events and contracts.json sseEvents synchronized.',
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
                  file: 'apps/sidecar/src/agent-types.ts',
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

  const rustSrcDir = join(config.root, 'apps', 'desktop', 'src-tauri', 'src')
  if (existsSync(rustSrcDir) && (commandsFound.length > 0 || config.contracts.ipcCommands.length > 0)) {
    const contractIpc = new Set(config.contracts.ipcCommands.map((c) => c.name))
    const foundSet = new Set(commandsFound)
    for (const cmd of commandsFound) {
      if (!contractIpc.has(cmd)) {
        violations.push(
          makeViolation({
            ruleId: 'ARCH-CONTRACT-IPC-DRIFT',
            file: 'apps/desktop/src-tauri/src/commands.rs',
            line: 1,
            message: `Rust #[tauri::command] "${cmd}" missing from docs/architecture/contracts.json ipcCommands`,
            remediation: 'Register or remove the IPC command so Rust and contracts.json match.',
          }),
        )
      }
    }
    for (const cmd of contractIpc) {
      if (!foundSet.has(cmd)) {
        violations.push(
          makeViolation({
            ruleId: 'ARCH-CONTRACT-IPC-DRIFT',
            file: 'docs/architecture/contracts.json',
            line: 1,
            message: `Contract IPC command "${cmd}" not found as #[tauri::command] in Rust source`,
            remediation: 'Align docs/architecture/contracts.json ipcCommands with Rust #[tauri::command] handlers.',
          }),
        )
      }
    }
  }
}

function evaluateAuthorityAndReadiness(
  config: LoadedConfig,
  edges: ImportEdge[],
  violations: ArchitectureViolation[],
): void {
  const sidecarFiles = walkTsFiles(config.root, 'apps/sidecar/src')

  // ARCH-TOOL-AUTHORITY & ARCH-SANDBOX-AUTHORITY & ARCH-READINESS-REAL-TOOL
  let hasRealToolRegistration = false
  let hasSandboxInRun = false

  for (const file of sidecarFiles) {
    const text = readFileSync(join(config.root, file), 'utf8')
    const sf = ts.createSourceFile(file, text, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS)
    const lineOf = (n: ts.Node): number => sf.getLineAndCharacterOfPosition(n.getStart(sf)).line + 1

    const visit = (node: ts.Node): void => {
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
          const argText = node.arguments[0]?.getText(sf) ?? ''
          if (
            (objText.includes('registry') || objText.includes('Registry') || objText.includes('Tools')) &&
            argText !== 'fixtureEchoTool' &&
            argText !== 'tool'
          ) {
            hasRealToolRegistration = true
            if (!config.layers.readiness.realToolsEnabled) {
              violations.push(
                makeViolation({
                  ruleId: 'ARCH-READINESS-REAL-TOOL',
                  file,
                  line: lineOf(node),
                  message: `Non-fixture tool "${argText}" registered while readiness.realToolsEnabled is false`,
                  remediation: 'Keep real tools disabled until sandbox integration and permission engine gates pass.',
                }),
              )
            }
          }
        }
      }
      ts.forEachChild(node, visit)
    }
    visit(sf)
  }

  for (const edge of edges) {
    if (
      edge.fromFile.startsWith('apps/sidecar/src/') &&
      edge.toTarget.variant === 'layer' &&
      edge.toTarget.file === 'apps/sidecar/src/docker-sandbox-backend.ts' &&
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
      (edge.fromFile === 'apps/sidecar/src/agent-runtime.ts' || edge.fromFile === 'apps/sidecar/src/server.ts') &&
      edge.toTarget.variant === 'layer' &&
      edge.toTarget.file === ALLOWED_SANDBOX_OWNER
    ) {
      hasSandboxInRun = true
    }
  }

  const r = config.layers.readiness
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
              remediation: 'Keep apps/desktop/native isolated from packages/ai, apps/sidecar, and legacy desktop JS sources.',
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
              message: 'Native desktop source references forbidden AI SDK, sidecar source, or legacy presentation path',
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
                remediation: 'Restrict Command::new to allowlisted platform/supervisor.rs and platform/browser.rs.',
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

export function evaluateRules(config: LoadedConfig, edges: ImportEdge[], files: string[]): RuleEvalResult {
  const violations: ArchitectureViolation[] = []
  const exceptionsApplied: ExceptionApplied[] = []

  evaluateManifestRules(config, violations)
  evaluateImportEdges(config, edges, violations, exceptionsApplied)
  evaluateAstSourceRules(config, files, violations, exceptionsApplied)
  const { commandsFound } = evaluateNativeShellRules(config, violations, exceptionsApplied)
  evaluateNativeDesktopRules(config, violations, exceptionsApplied)
  evaluateOwnershipRules(config, violations)
  evaluateContractRules(config, commandsFound, violations)
  evaluateAuthorityAndReadiness(config, edges, violations)

  return { violations, exceptionsApplied }
}
