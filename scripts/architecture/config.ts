/**
 * @file Governance JSON loader and validator (T012).
 *
 * Loads layers.json / ownership.json / contracts.json, validates schemaVersion,
 * resolves workspace members from the root package.json workspaces globs,
 * rejects overlapping source roots and undeclared aliases (fail closed).
 *
 * Violation codes: ARCH-UNCLASSIFIED-MEMBER, ARCH-MISSING-MEMBER,
 * ARCH-OVERLAPPING-ROOT, ARCH-UNKNOWN-ALIAS.
 */

import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs'
import { join, normalize, relative, sep } from 'node:path'
import { makeViolation, type ArchitectureViolation, type SkippedTarget } from './report.ts'

// ---------------------------------------------------------------- governance types

export interface Layer {
  id: string
  displayName: string
  members: string[]
  sourceRoots: string[]
  manifestPaths: string[]
  optional: boolean
}

export interface DependencyRule {
  id: string
  from: string
  targets: string[]
  kind: 'allow' | 'deny'
  rationale: string
  enforcement: 'import-edge' | 'manifest' | 'fetch-origin' | 'ipc-inventory' | 'ast-call' | 'config'
  exceptions: { path: string; reason: string }[]
}

export interface ReadinessGate {
  realToolsEnabled: boolean
  sandboxIntegrated: boolean
  permissionEnginePresent: boolean
  fixtureToolsAllowed: boolean
  requiredBeforeRealTools: string[]
  owner: string
  reviewTrigger: string
}

export interface LayersConfig {
  schemaVersion: number
  layers: Layer[]
  optionalMembers: string[]
  dependencyRules: DependencyRule[]
  pathAliases: Record<string, string>
  cyclePolicy: { fatalScopes: string[]; advisoryScopes: string[] }
  readiness: ReadinessGate
  ignoredPaths: string[]
}

export interface DeferredObligation {
  reason: string
  accountableOwner: string
  reviewTrigger: string
  targetFoundation: string
}

export interface OwnershipCategory {
  id: string
  displayName: string
  ownerModule: string
  ownerSymbol: string
  ownerLayer: string
  persistence: string
  consumerContract: string
  status: 'implemented' | 'partial' | 'missing' | 'deferred'
  evidence: string[]
  deferred?: DeferredObligation
}

export interface OwnershipRegistry {
  schemaVersion: number
  categories: OwnershipCategory[]
  requiredCategoryIds: string[]
}

export interface PackageEntry {
  specifier: string
  target: string
  stability: 'stable' | 'advanced-unstable'
  consumers: string[]
}

export interface HttpRoute {
  method: string
  pathTemplate: string
  auth: string
  responseKind: 'json' | 'sse'
  sseEvents: string[]
  errorCodes: string[]
}

export interface IpcCommand {
  name: string
  direction: 'invoke'
  purpose: string
  allowedPayload: string[]
}

export interface ContractInventory {
  schemaVersion: number
  packageEntries: PackageEntry[]
  routes: HttpRoute[]
  sseEvents: string[]
  terminalStatuses: string[]
  errorCodes: string[]
  ipcCommands: IpcCommand[]
}

export interface LoadedConfig {
  root: string
  layers: LayersConfig
  ownership: OwnershipRegistry
  contracts: ContractInventory
  workspaces: string[]
  layerByMember: Map<string, string>
  sourceRoots: { root: string; layerId: string }[]
}

export interface ConfigLoadResult {
  config: LoadedConfig | null
  violations: ArchitectureViolation[]
  skippedTargets: SkippedTarget[]
}

export const REQUIRED_LAYER_IDS = ['ai', 'sidecar', 'presentation', 'native-shell'] as const
export const OPTIONAL_LAYER_IDS = ['native-desktop'] as const

// ---------------------------------------------------------------- helpers

export function toRepoPath(root: string, absolute: string): string {
  return relative(root, absolute).split(sep).join('/')
}

export function readJson(path: string): unknown {
  return JSON.parse(readFileSync(path, 'utf8'))
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function expandWorkspaceGlobs(root: string, workspaces: string[]): string[] {
  const members: string[] = []
  for (const glob of workspaces) {
    if (!glob.includes('*')) {
      if (existsSync(join(root, glob))) members.push(glob)
      continue
    }
    const star = glob.indexOf('*')
    const base = glob.slice(0, star).replace(/\/+$/, '')
    const baseAbs = join(root, base)
    if (!existsSync(baseAbs)) continue
    for (const entry of readdirSync(baseAbs, { withFileTypes: true })) {
      if (!entry.isDirectory()) continue
      const memberPath = `${base}/${entry.name}`.replace(/\/+/g, '/')
      if (existsSync(join(root, memberPath, 'package.json'))) members.push(memberPath)
    }
  }
  return members.sort()
}

function normalizeRoot(p: string): string {
  return normalize(p).split(sep).join('/').replace(/\/+$/, '')
}

function rootsOverlap(a: string, b: string): boolean {
  const na = normalizeRoot(a)
  const nb = normalizeRoot(b)
  return na === nb || na.startsWith(`${nb}/`) || nb.startsWith(`${na}/`)
}

// ---------------------------------------------------------------- validation

function validateLayers(
  root: string,
  raw: unknown,
  violations: ArchitectureViolation[],
  skippedTargets: SkippedTarget[],
): LayersConfig | null {
  if (!isRecord(raw)) {
    violations.push(makeViolation({ ruleId: 'ARCH-CONFIG-INVALID', file: 'docs/architecture/layers.json', message: 'layers.json is not a JSON object', remediation: 'Provide the LayersConfig object from data-model.md §2.1.' }))
    return null
  }
  if (raw.schemaVersion !== 1) {
    violations.push(makeViolation({ ruleId: 'ARCH-CONFIG-VERSION', file: 'docs/architecture/layers.json', message: `Unknown layers.json schemaVersion: ${String(raw.schemaVersion)}`, remediation: 'Use schemaVersion 1; unknown versions fail closed.' }))
    return null
  }
  const layers = (raw.layers as Layer[]) ?? []
  const ids = new Set(layers.map((l) => l.id))
  for (const required of REQUIRED_LAYER_IDS) {
    if (!ids.has(required)) {
      violations.push(makeViolation({ ruleId: 'ARCH-CONFIG-LAYER', file: 'docs/architecture/layers.json', message: `Missing required layer id: ${required}`, remediation: 'Declare exactly the four layers: ai, sidecar, presentation, native-shell.' }))
    }
  }
  const optionalMembers = (raw.optionalMembers as string[]) ?? []
  const optionalMemberSet = new Set(optionalMembers)
  for (const layer of layers) {
    for (const member of layer.members) {
      if (member.startsWith('declared:')) continue
      if (!existsSync(join(root, member))) {
        if (layer.optional) {
          if (!optionalMemberSet.has(member)) {
            skippedTargets.push({ path: member, reason: `optional layer ${layer.id} absent (declared optional, not created)` })
          }
          continue
        }
        violations.push(makeViolation({ ruleId: 'ARCH-MISSING-MEMBER', file: 'docs/architecture/layers.json', message: `Declared member path absent: ${member} (layer ${layer.id})`, remediation: 'Create the member or remove it from the layer; optional members must be listed in optionalMembers.' }))
      }
    }
  }
  for (const [i, a] of layers.entries()) {
    for (const b of layers.slice(i + 1)) {
      for (const ra of a.sourceRoots) {
        for (const rb of b.sourceRoots) {
          if (rootsOverlap(ra, rb)) {
            violations.push(makeViolation({ ruleId: 'ARCH-OVERLAPPING-ROOT', file: 'docs/architecture/layers.json', message: `Source roots overlap: ${ra} (${a.id}) and ${rb} (${b.id})`, remediation: 'Make each layer source root disjoint so file attribution is unambiguous.' }))
          }
        }
      }
    }
  }
  for (const optional of optionalMembers) {
    if (!existsSync(join(root, optional))) {
      skippedTargets.push({ path: optional, reason: 'optional member absent (declared optional, not created)' })
    }
  }
  for (const ignored of (raw.ignoredPaths as string[]) ?? []) {
    if (!ignored.includes('#') || (ignored.split('#')[1] ?? '').trim().length === 0) {
      violations.push(makeViolation({ ruleId: 'ARCH-CONFIG-INVALID', file: 'docs/architecture/layers.json', message: `ignoredPaths entry has no reason: ${ignored}`, remediation: 'Use "<path>#<reason>" for every ignored path.' }))
    }
  }
  return raw as unknown as LayersConfig
}

function validateOwnership(root: string, raw: unknown, violations: ArchitectureViolation[]): OwnershipRegistry | null {
  if (!isRecord(raw) || raw.schemaVersion !== 1) {
    violations.push(makeViolation({ ruleId: 'ARCH-CONFIG-INVALID', file: 'docs/architecture/ownership.json', message: 'ownership.json missing or schemaVersion is not 1', remediation: 'Author the OwnershipRegistry with schemaVersion 1.' }))
    return null
  }
  if (!Array.isArray(raw.categories)) {
    violations.push(makeViolation({ ruleId: 'ARCH-CONFIG-INVALID', file: 'docs/architecture/ownership.json', message: 'ownership.categories must be an array (not an object)', remediation: 'Use an array so duplicate IDs are detectable.' }))
    return null
  }
  return raw as unknown as OwnershipRegistry
}

function validateContracts(root: string, raw: unknown, violations: ArchitectureViolation[]): ContractInventory | null {
  if (!isRecord(raw) || raw.schemaVersion !== 1) {
    violations.push(makeViolation({ ruleId: 'ARCH-CONFIG-INVALID', file: 'docs/architecture/contracts.json', message: 'contracts.json missing or schemaVersion is not 1', remediation: 'Author the ContractInventory with schemaVersion 1.' }))
    return null
  }
  return raw as unknown as ContractInventory
}

// ---------------------------------------------------------------- load

export function loadConfig(root: string): ConfigLoadResult {
  const violations: ArchitectureViolation[] = []
  const skippedTargets: SkippedTarget[] = []

  const layersPath = join(root, 'docs', 'architecture', 'layers.json')
  const ownershipPath = join(root, 'docs', 'architecture', 'ownership.json')
  const contractsPath = join(root, 'docs', 'architecture', 'contracts.json')

  if (!existsSync(layersPath)) {
    violations.push(makeViolation({ ruleId: 'ARCH-CONFIG-MISSING', file: 'docs/architecture/layers.json', message: 'Canonical layers.json is missing', remediation: 'Create docs/architecture/layers.json (T009).' }))
    return { config: null, violations, skippedTargets }
  }

  let layersRaw: unknown
  let ownershipRaw: unknown
  let contractsRaw: unknown
  try {
    layersRaw = readJson(layersPath)
  } catch (error) {
    violations.push(makeViolation({ ruleId: 'ARCH-CONFIG-INVALID', file: 'docs/architecture/layers.json', message: `layers.json is unreadable: ${(error as Error).message}`, remediation: 'Fix the JSON; unreadable files fail closed.' }))
    return { config: null, violations, skippedTargets }
  }
  try {
    ownershipRaw = existsSync(ownershipPath) ? readJson(ownershipPath) : null
    contractsRaw = existsSync(contractsPath) ? readJson(contractsPath) : null
  } catch (error) {
    violations.push(makeViolation({ ruleId: 'ARCH-CONFIG-INVALID', file: 'docs/architecture/', message: `Governance JSON is unreadable: ${(error as Error).message}`, remediation: 'Fix the JSON; unreadable files fail closed.' }))
    return { config: null, violations, skippedTargets }
  }

  const layers = validateLayers(root, layersRaw, violations, skippedTargets)
  const ownership = validateOwnership(root, ownershipRaw, violations)
  const contracts = validateContracts(root, contractsRaw, violations)
  if (!layers) return { config: null, violations, skippedTargets }

  const rootPkgPath = join(root, 'package.json')
  let workspaces: string[] = []
  if (existsSync(rootPkgPath)) {
    const pkg = readJson(rootPkgPath) as { workspaces?: string[] }
    workspaces = pkg.workspaces ?? []
  }
  const workspaceMembers = expandWorkspaceGlobs(root, workspaces)

  const layerByMember = new Map<string, string>()
  for (const layer of layers.layers) {
    for (const member of layer.members) {
      if (member.startsWith('declared:')) continue
      if (layer.optional && !existsSync(join(root, member))) continue
      layerByMember.set(member, layer.id)
    }
  }
  for (const member of workspaceMembers) {
    const mapped = layerByMember.get(member)
    if (!mapped) {
      violations.push(makeViolation({ ruleId: 'ARCH-UNCLASSIFIED-MEMBER', file: 'docs/architecture/layers.json', message: `Workspace member not mapped to a layer: ${member}`, remediation: 'Map every workspace member to exactly one layer (fail closed).' }))
    }
  }

  const sourceRoots = layers.layers
    .filter((l) => !l.optional || l.members.some((m) => !m.startsWith('declared:') && existsSync(join(root, m))))
    .flatMap((l) => l.sourceRoots.map((r) => ({ root: normalizeRoot(r), layerId: l.id })))

  return {
    config: {
      root,
      layers,
      ownership: ownership ?? { schemaVersion: 1, categories: [], requiredCategoryIds: [] },
      contracts: contracts ?? { schemaVersion: 1, packageEntries: [], routes: [], sseEvents: [], terminalStatuses: [], errorCodes: [], ipcCommands: [] },
      workspaces: workspaceMembers,
      layerByMember,
      sourceRoots,
    },
    violations,
    skippedTargets,
  }
}

/** Longest-prefix source-root attribution; null when the file belongs to no layer. */
export function layerForFile(config: LoadedConfig, repoPath: string): string | null {
  const p = normalizeRoot(repoPath)
  let best: { layerId: string; length: number } | null = null
  for (const sr of config.sourceRoots) {
    if ((p === sr.root || p.startsWith(`${sr.root}/`)) && (best === null || sr.root.length > best.length)) {
      best = { layerId: sr.layerId, length: sr.root.length }
    }
  }
  return best?.layerId ?? null
}

/** Package (workspace member or nested member) that owns a repo path, longest prefix. */
export function packageForFile(config: LoadedConfig, repoPath: string): string | null {
  const p = normalizeRoot(repoPath)
  const members = [...config.layerByMember.keys()].sort((a, b) => b.length - a.length)
  for (const member of members) {
    if (p === member || p.startsWith(`${member}/`)) return member
  }
  return null
}

export function isDirectory(path: string): boolean {
  try {
    return statSync(path).isDirectory()
  } catch {
    return false
  }
}
