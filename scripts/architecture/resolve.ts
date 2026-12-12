/**
 * @file Import specifier resolution (T013).
 *
 * Uses the TypeScript compiler API (no new dependency: `typescript` is already
 * a devDependency of scripts/lint.ts) to turn every import form into an
 * ImportEdge with a ClassifiedTarget:
 *   named imports, `import type`, `export … from` re-exports,
 *   literal `await import()`, and `require`.
 *
 * Relative paths are resolved to real repository paths; workspace entries are
 * classified by their package.json `exports`. Never silently ignores an
 * unresolved import:
 *   ARCH-UNRESOLVED-IMPORT, ARCH-RESOLVE-ESCAPE, ARCH-DYNAMIC-UNRESOLVED,
 *   ARCH-UNKNOWN-ALIAS, ARCH-CJS-EDGE.
 */

import { existsSync, readdirSync, readFileSync } from 'node:fs'
import { dirname, extname, join, normalize, resolve } from 'node:path'
import ts from 'typescript'
import { layerForFile, packageForFile, readJson, toRepoPath, type LoadedConfig } from './config.ts'
import { makeViolation, type ArchitectureViolation } from './report.ts'

export type ImportKind = 'import' | 'type-only' | 're-export' | 'dynamic' | 'require'

export type ClassifiedTarget =
  | { variant: 'layer'; layerId: string; workspace: string; file?: string }
  | { variant: 'external'; packageId: string }
  | { variant: 'platform'; module: string }
  | { variant: 'entry'; packageId: string; entry: string; stability: 'stable' | 'advanced-unstable' }
  | { variant: 'unknown'; raw: string }

export interface ImportEdge {
  fromFile: string
  fromLayer: string
  specifier: string
  kind: ImportKind
  line: number
  toTarget: ClassifiedTarget
  resolution: 'resolved' | 'external' | 'unresolved'
}

export interface ResolveResult {
  edges: ImportEdge[]
  violations: ArchitectureViolation[]
  files: string[]
}

const SOURCE_EXTENSIONS = ['.ts', '.tsx', '.mts', '.cts', '.js', '.jsx', '.mjs', '.cjs', '.json']
const PLATFORM_PREFIXES = ['node:', 'bun:', 'bun:test']
const NODE_BUILTINS = new Set(['fs', 'path', 'os', 'child_process', 'net', 'http', 'https', 'crypto', 'url', 'util', 'stream', 'events', 'buffer', 'process', 'assert', 'zlib', 'tty', 'worker_threads', 'readline', 'dns', 'tls', 'dgram', 'v8', 'vm', 'perf_hooks', 'timers', 'querystring', 'string_decoder', 'punycode', 'repl', 'cluster', 'constants', 'domain', 'inspector', 'module', 'sea', 'sqlite', 'test', 'trace_events', 'wasi', 'watchdog'])

function walkFiles(root: string, dir: string, out: string[], ignored: string[]): void {
  let entries
  try {
    entries = readdirSync(dir, { withFileTypes: true })
  } catch {
    return
  }
  for (const entry of entries) {
    const abs = join(dir, entry.name)
    const rel = toRepoPath(root, abs)
    if (ignored.some((ig) => rel === ig || rel.startsWith(`${ig}/`))) continue
    if (entry.isDirectory()) {
      walkFiles(root, abs, out, ignored)
    } else if (entry.isFile() && SOURCE_EXTENSIONS.includes(extname(entry.name)) && !entry.name.endsWith('.json')) {
      out.push(rel)
    }
  }
}

/** Enumerate every source file under the declared layer source roots. */
export function enumerateSourceFiles(config: LoadedConfig): string[] {
  const files: string[] = []
  const ignored = config.layers.ignoredPaths.map((entry) => (entry.split('#')[0] ?? '').trim())
  for (const sr of config.sourceRoots) {
    walkFiles(config.root, join(config.root, sr.root), files, ignored)
  }
  return [...new Set(files)].sort()
}

interface RawImport {
  specifier: string
  kind: ImportKind
  line: number
  nonLiteralDynamic: boolean
}

/** Extract every import form from one file using the TypeScript AST. */
export function extractImports(text: string, fileName: string): RawImport[] {
  const sf = ts.createSourceFile(fileName, text, ts.ScriptTarget.Latest, true, fileName.endsWith('.tsx') ? ts.ScriptKind.TSX : ts.ScriptKind.TS)
  const imports: RawImport[] = []
  const lineOf = (node: ts.Node): number => sf.getLineAndCharacterOfPosition(node.getStart(sf)).line + 1

  const visit = (node: ts.Node): void => {
    if (ts.isImportDeclaration(node) && ts.isStringLiteral(node.moduleSpecifier)) {
      const typeOnly = node.importClause?.isTypeOnly === true
      imports.push({ specifier: node.moduleSpecifier.text, kind: typeOnly ? 'type-only' : 'import', line: lineOf(node), nonLiteralDynamic: false })
    } else if (ts.isExportDeclaration(node) && node.moduleSpecifier && ts.isStringLiteral(node.moduleSpecifier)) {
      imports.push({ specifier: node.moduleSpecifier.text, kind: 're-export', line: lineOf(node), nonLiteralDynamic: false })
    } else if (ts.isCallExpression(node)) {
      const isDynamic = node.expression.kind === ts.SyntaxKind.ImportKeyword
      const isRequire = ts.isIdentifier(node.expression) && node.expression.text === 'require'
      if (isDynamic || isRequire) {
        const arg = node.arguments[0]
        if (arg && ts.isStringLiteral(arg)) {
          imports.push({ specifier: arg.text, kind: isDynamic ? 'dynamic' : 'require', line: lineOf(node), nonLiteralDynamic: false })
        } else {
          imports.push({ specifier: arg ? arg.getText(sf) : '(missing)', kind: isDynamic ? 'dynamic' : 'require', line: lineOf(node), nonLiteralDynamic: true })
        }
      }
    }
    ts.forEachChild(node, visit)
  }
  visit(sf)
  return imports
}

function resolveRelative(root: string, fromFile: string, specifier: string): { file: string | null; escapes: boolean } {
  const base = resolve(root, dirname(fromFile), specifier)
  const candidates = [base, ...SOURCE_EXTENSIONS.map((e) => base + e), ...SOURCE_EXTENSIONS.map((e) => join(base, `index${e}`))]
  for (const candidate of candidates) {
    if (existsSync(candidate) && extname(candidate) !== '' && !candidate.endsWith('/')) {
      const rel = toRepoPath(root, candidate)
      if (rel.startsWith('..') || rel.includes('..')) return { file: null, escapes: true }
      return { file: rel, escapes: false }
    }
  }
  const rel = toRepoPath(root, base)
  return { file: null, escapes: rel.startsWith('..') }
}

function packageNameOf(specifier: string): string {
  const parts = specifier.split('/')
  return specifier.startsWith('@') ? parts.slice(0, 2).join('/') : (parts[0] ?? '')
}

export function resolveImports(config: LoadedConfig): ResolveResult {
  const files = enumerateSourceFiles(config)
  const edges: ImportEdge[] = []
  const violations: ArchitectureViolation[] = []

  // workspace package name -> member dir
  const nameToMember = new Map<string, string>()
  for (const member of config.layerByMember.keys()) {
    const pkgPath = join(config.root, member, 'package.json')
    if (existsSync(pkgPath)) {
      const pkg = readJson(pkgPath) as { name?: string }
      if (pkg.name) nameToMember.set(pkg.name, member)
    }
  }

  const entryBySpecifier = new Map(config.contracts.packageEntries.map((e) => [e.specifier, e]))

  for (const file of files) {
    const fromLayer = layerForFile(config, file)
    if (!fromLayer) continue
    const text = readFileSync(join(config.root, file), 'utf8')
    for (const raw of extractImports(text, file)) {
      const line = raw.line
      const base = { fromFile: file, fromLayer, specifier: raw.specifier, kind: raw.kind, line }

      if (raw.nonLiteralDynamic) {
        violations.push(makeViolation({ ruleId: 'ARCH-DYNAMIC-UNRESOLVED', file, line, message: `Non-literal dynamic import cannot be classified: ${raw.specifier}`, remediation: 'Use a string literal specifier so the import can be resolved statically.' }))
        edges.push({ ...base, toTarget: { variant: 'unknown', raw: raw.specifier }, resolution: 'unresolved' })
        continue
      }

      if (raw.kind === 'require') {
        violations.push(makeViolation({ ruleId: 'ARCH-CJS-EDGE', file, line, message: `CommonJS require() edge: ${raw.specifier}`, remediation: 'Use an ESM import; require is forbidden (Constitution III).' }))
      }

      // declared alias
      const alias = Object.entries(config.layers.pathAliases).find(([k]) => raw.specifier === k || raw.specifier.startsWith(`${k}/`))
      if (alias && alias[0]) {
        const [aliasKey, mapped] = alias
        const rest = raw.specifier.slice(aliasKey.length).replace(/^\//, '')
        const target = rest ? `${mapped.replace(/\/$/, '')}/${rest}` : mapped
        const { file: resolved, escapes } = resolveRelative(config.root, 'package.json', target)
        if (escapes) {
          violations.push(makeViolation({ ruleId: 'ARCH-RESOLVE-ESCAPE', file, line, message: `Alias ${raw.specifier} escapes the repository root`, remediation: 'Keep every alias target inside the repository.' }))
        } else if (!resolved) {
          violations.push(makeViolation({ ruleId: 'ARCH-UNRESOLVED-IMPORT', file, line, message: `Alias ${raw.specifier} does not resolve (declared -> ${mapped})`, remediation: 'Fix the alias mapping or the import path.' }))
        }
        edges.push({ ...base, toTarget: resolved ? { variant: 'layer', layerId: layerForFile(config, resolved) ?? 'unknown', workspace: packageForFile(config, resolved) ?? 'unknown', file: resolved } : { variant: 'unknown', raw: raw.specifier }, resolution: resolved ? 'resolved' : 'unresolved' })
        continue
      }
      if (/^@\//.test(raw.specifier) || /^~\//.test(raw.specifier)) {
        violations.push(makeViolation({ ruleId: 'ARCH-UNKNOWN-ALIAS', file, line, message: `Alias not declared in pathAliases: ${raw.specifier}`, remediation: 'Declare the alias in layers.json pathAliases or use a relative/package specifier.' }))
        edges.push({ ...base, toTarget: { variant: 'unknown', raw: raw.specifier }, resolution: 'unresolved' })
        continue
      }

      // relative
      if (raw.specifier.startsWith('.')) {
        const { file: resolved, escapes } = resolveRelative(config.root, file, raw.specifier)
        if (escapes) {
          violations.push(makeViolation({ ruleId: 'ARCH-RESOLVE-ESCAPE', file, line, message: `Relative import escapes the repository root: ${raw.specifier}`, remediation: 'Keep imports inside the repository.' }))
          edges.push({ ...base, toTarget: { variant: 'unknown', raw: raw.specifier }, resolution: 'unresolved' })
        } else if (!resolved) {
          violations.push(makeViolation({ ruleId: 'ARCH-UNRESOLVED-IMPORT', file, line, message: `Relative import does not resolve: ${raw.specifier}`, remediation: 'Fix the path; unresolved imports are never silently dropped.' }))
          edges.push({ ...base, toTarget: { variant: 'unknown', raw: raw.specifier }, resolution: 'unresolved' })
        } else {
          const targetLayer = layerForFile(config, resolved)
          edges.push({ ...base, toTarget: { variant: 'layer', layerId: targetLayer ?? 'unknown', workspace: packageForFile(config, resolved) ?? 'unknown', file: resolved }, resolution: 'resolved' })
        }
        continue
      }

      // platform
      if (PLATFORM_PREFIXES.some((p) => raw.specifier.startsWith(p)) || NODE_BUILTINS.has(raw.specifier.split('/')[0] ?? '')) {
        edges.push({ ...base, toTarget: { variant: 'platform', module: raw.specifier }, resolution: 'external' })
        continue
      }

      // workspace package
      const pkgName = packageNameOf(raw.specifier)
      const member = nameToMember.get(pkgName)
      if (member) {
        const entry = entryBySpecifier.get(raw.specifier)
        if (entry) {
          edges.push({ ...base, toTarget: { variant: 'entry', packageId: pkgName, entry: raw.specifier, stability: entry.stability }, resolution: 'resolved' })
        } else {
          const memberLayer = config.layerByMember.get(member) ?? 'unknown'
          edges.push({ ...base, toTarget: { variant: 'layer', layerId: memberLayer, workspace: member }, resolution: 'resolved' })
        }
        continue
      }

      // external (npm) package
      edges.push({ ...base, toTarget: { variant: 'external', packageId: pkgName }, resolution: 'external' })
    }
  }

  return { edges, violations, files }
}

export function targetLabel(target: ClassifiedTarget): string {
  switch (target.variant) {
    case 'layer':
      return target.layerId
    case 'external':
      return target.packageId
    case 'platform':
      return `platform:${target.module}`
    case 'entry':
      return target.entry
    case 'unknown':
      return target.raw
  }
}
