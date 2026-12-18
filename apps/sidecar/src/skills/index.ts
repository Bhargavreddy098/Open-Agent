//! Host-owned Agent Skills discovery, CRUD and per-skill project trust.
//!
//! Only `SKILL.md` files are read; install scripts are never executed. Project
//! skills are usable by the model only while their exact content digest is
//! trusted. Responses expose relative paths, never host absolute paths.

import { createHash, randomUUID } from "node:crypto"
import {
  existsSync,
  lstatSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  realpathSync,
  renameSync,
  rmSync,
  writeFileSync,
} from "node:fs"
import { dirname, join, relative, resolve, sep } from "node:path"
import type { LifecycleStore } from "../sessions/store.ts"

const SKILL_NAME_PATTERN = /^[a-z0-9][a-z0-9-]{0,63}$/
const MAX_SKILL_BYTES = 64 * 1024
const MAX_FRONT_MATTER_CHARS = 8000
const MAX_DESCRIPTION_CHARS = 500
const PROJECT_ROOTS = [".agents/skills", ".freehand/skills"] as const

export type SkillScope = "user" | "project"

export interface SkillRecord {
  readonly name: string
  readonly description: string
  readonly scope: SkillScope
  readonly relativePath: string
  readonly digest: string
  readonly trusted: boolean
  readonly disableModelInvocation: boolean
  readonly modelInvocable: boolean
}

export interface SkillWriteInput {
  readonly name: string
  readonly description: string
  readonly body: string
  readonly disableModelInvocation?: boolean
}

export interface SkillUpdateInput {
  readonly description?: string
  readonly body?: string
  readonly disableModelInvocation?: boolean
}

export class SkillError extends Error {
  readonly status: number
  readonly code: string

  constructor(status: number, code: string, message: string) {
    super(message)
    this.name = "SkillError"
    this.status = status
    this.code = code
  }
}

export interface SkillCatalogOptions {
  readonly store: LifecycleStore
  readonly userRoot: string
  readonly projectRoot?: string
}

export interface SkillCatalog {
  list(): ReadonlyArray<SkillRecord>
  create(input: SkillWriteInput): SkillRecord
  update(name: string, input: SkillUpdateInput): SkillRecord
  remove(name: string): void
  setTrust(name: string, trusted: boolean): SkillRecord
  resolveForModel(): ReadonlyArray<SkillRecord>
  load(name: string): { readonly name: string; readonly description: string; readonly body: string }
}

interface RootSpec {
  readonly scope: SkillScope
  readonly root: string
  readonly display: string
}

interface ParsedSkill {
  readonly meta: Record<string, string>
  readonly body: string
}

const validateName = (name: unknown): string => {
  if (typeof name !== "string" || !SKILL_NAME_PATTERN.test(name)) {
    throw new SkillError(400, "INVALID_SKILL_NAME", "Skill name must be lowercase letters, digits or hyphens")
  }
  return name
}

const validateDescription = (description: unknown): string => {
  if (typeof description !== "string") {
    throw new SkillError(400, "INVALID_SKILL_DESCRIPTION", "Skill description must be a string")
  }
  const normalized = description.replace(/\s+/g, " ").trim()
  if (normalized.length === 0 || normalized.length > MAX_DESCRIPTION_CHARS ||
    /[\u0000-\u001f\u007f]/.test(normalized)) {
    throw new SkillError(400, "INVALID_SKILL_DESCRIPTION", `Skill description must be 1..${MAX_DESCRIPTION_CHARS} characters`)
  }
  return normalized
}

const validateBody = (body: unknown): string => {
  if (typeof body !== "string" || body.trim().length === 0) {
    throw new SkillError(400, "INVALID_SKILL_BODY", "Skill body must be a nonempty string")
  }
  if (Buffer.byteLength(body, "utf8") > MAX_SKILL_BYTES) {
    throw new SkillError(400, "INVALID_SKILL_BODY", "Skill body exceeds the 64 KiB limit")
  }
  return body.replace(/\r\n/g, "\n")
}

const validateDisable = (value: unknown): boolean => {
  if (value === undefined) return false
  if (typeof value !== "boolean") {
    throw new SkillError(400, "INVALID_SKILL_FLAG", "disableModelInvocation must be a boolean")
  }
  return value
}

const parseFrontMatter = (text: string): ParsedSkill => {
  const normalized = text.replace(/\r\n/g, "\n")
  if (!normalized.startsWith("---\n")) {
    return { meta: {}, body: normalized }
  }
  const close = normalized.indexOf("\n---", 4)
  if (close < 0) {
    return { meta: {}, body: normalized }
  }
  const header = normalized.slice(4, close).slice(0, MAX_FRONT_MATTER_CHARS)
  const bodyStart = normalized.indexOf("\n", close + 1)
  const body = bodyStart < 0 ? "" : normalized.slice(bodyStart + 1)
  const meta: Record<string, string> = {}
  let currentKey: string | null = null
  for (const rawLine of header.split("\n")) {
    const line = rawLine.trimEnd()
    if (line.trim().length === 0) {
      currentKey = null
      continue
    }
    if (line.startsWith(" ") || line.startsWith("\t")) {
      if (currentKey !== null) {
        meta[currentKey] = `${meta[currentKey] ?? ""} ${line.trim()}`.trim()
      }
      continue
    }
    const colon = line.indexOf(":")
    if (colon <= 0) continue
    const key = line.slice(0, colon).trim()
    if (key.startsWith("#")) continue
    const value = line.slice(colon + 1).trim()
    meta[key] = value === ">" || value === "|" || value === ">-" || value === "|-"
      ? ""
      : value.replace(/^["']|["']$/g, "")
    currentKey = key
  }
  return { meta, body }
}

const modelInvocationAllowed = (value: string | undefined): boolean => {
  const normalized = (value ?? "").trim().toLowerCase()
  return normalized !== "true" && normalized !== "yes" && normalized !== "1"
}

const renderSkillFile = (name: string, description: string, body: string, disable: boolean): string => {
  const quotedDescription = JSON.stringify(description)
  const front = [
    "---",
    `name: ${name}`,
    `description: ${quotedDescription}`,
    ...(disable ? ["disable-model-invocation: true"] : []),
    "---",
    "",
  ].join("\n")
  return front + body.replace(/\r\n/g, "\n").replace(/\n*$/, "\n")
}

const digestOf = (content: Buffer): string => createHash("sha256").update(content).digest("hex")

const isInside = (root: string, candidate: string): boolean => {
  const rel = relative(root, candidate)
  return rel.length > 0 && !rel.startsWith("..") && !rel.startsWith(sep) && !rel.includes(`..${sep}`)
}

const safeRealRoot = (root: string): string | null => {
  if (!existsSync(root)) return null
  const stat = lstatSync(root)
  if (!stat.isDirectory() || stat.isSymbolicLink()) return null
  const resolved = realpathSync(root)
  if (!lstatSync(resolved).isDirectory()) return null
  return resolved
}

const readRegularSkillFile = (skillDir: string, skillFile: string): Buffer | null => {
  const dirStat = lstatSync(skillDir)
  if (!dirStat.isDirectory() || dirStat.isSymbolicLink()) return null
  const fileStat = lstatSync(skillFile)
  if (!fileStat.isFile() || fileStat.isSymbolicLink()) return null
  if (fileStat.size > MAX_SKILL_BYTES) return null
  return readFileSync(skillFile)
}

export const createSkillCatalog = (options: SkillCatalogOptions): SkillCatalog => {
  const roots: Array<RootSpec> = [
    { scope: "user", root: resolve(options.userRoot), display: "user" },
  ]
  if (options.projectRoot !== undefined) {
    const project = resolve(options.projectRoot)
    for (const relativeRoot of PROJECT_ROOTS) {
      roots.push({ scope: "project", root: resolve(project, relativeRoot), display: relativeRoot })
    }
  }

  const scanRoot = (spec: RootSpec): Array<{ record: SkillRecord; absoluteFile: string }> => {
    const realRoot = safeRealRoot(spec.root)
    if (realRoot === null) return []
    const out: Array<{ record: SkillRecord; absoluteFile: string }> = []
    for (const entry of readdirSync(realRoot, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))) {
      if (entry.isSymbolicLink() || !entry.isDirectory()) continue
      if (!SKILL_NAME_PATTERN.test(entry.name)) continue
      const name = entry.name
      const skillDir = join(realRoot, name)
      const skillFile = join(skillDir, "SKILL.md")
      if (!existsSync(skillFile)) continue
      let bytes: Buffer | null
      try {
        bytes = readRegularSkillFile(skillDir, skillFile)
      } catch {
        bytes = null
      }
      if (bytes === null) continue
      const realFile = realpathSync(skillFile)
      if (!isInside(realRoot, realFile)) continue
      const parsed = parseFrontMatter(bytes.toString("utf8"))
      const declaredName = parsed.meta["name"]
      const skillName = declaredName !== undefined && SKILL_NAME_PATTERN.test(declaredName) ? declaredName : name
      const description = validateDescription((parsed.meta["description"] ?? "").slice(0, MAX_DESCRIPTION_CHARS) || skillName)
      const digest = digestOf(bytes)
      const disable = !modelInvocationAllowed(parsed.meta["disable-model-invocation"])
      const trusted = spec.scope === "user" || options.store.isSkillTrusted(realFile, digest)
      out.push({
        absoluteFile: realFile,
        record: {
          name: skillName,
          description,
          scope: spec.scope,
          relativePath: `${spec.display}/${relative(spec.root, join(skillDir, "SKILL.md")).replaceAll("\\", "/")}`,
          digest,
          trusted,
          disableModelInvocation: disable,
          modelInvocable: !disable && trusted,
        },
      })
    }
    return out
  }

  const discover = (): Array<{ record: SkillRecord; absoluteFile: string }> => {
    const byName = new Map<string, { record: SkillRecord; absoluteFile: string }>()
    for (const spec of roots) {
      for (const found of scanRoot(spec)) {
        byName.set(found.record.name, found)
      }
    }
    return Array.from(byName.values()).sort((a, b) => a.record.name.localeCompare(b.record.name))
  }

  const userRootCandidate = (name: string): string => {
    const root = resolve(options.userRoot)
    const skillDir = resolve(root, name)
    if (!isInside(root, skillDir)) {
      throw new SkillError(400, "INVALID_SKILL_NAME", "Skill path escapes the user skills directory")
    }
    return skillDir
  }

  const readUserSkill = (name: string): { skillDir: string; skillFile: string; parsed: ParsedSkill; digest: string } => {
    const root = safeRealRoot(options.userRoot)
    if (root === null) throw new SkillError(404, "SKILL_NOT_FOUND", "User skill does not exist")
    const skillDir = join(root, name)
    const skillFile = join(skillDir, "SKILL.md")
    if (!existsSync(skillFile)) throw new SkillError(404, "SKILL_NOT_FOUND", "User skill does not exist")
    const bytes = readRegularSkillFile(skillDir, skillFile)
    if (bytes === null) throw new SkillError(400, "UNSAFE_SKILL_PATH", "Skill contains a symlink or unsupported file")
    const realFile = realpathSync(skillFile)
    if (!isInside(root, realFile)) {
      throw new SkillError(400, "UNSAFE_SKILL_PATH", "Skill path escapes the user skills directory")
    }
    return { skillDir, skillFile, parsed: parseFrontMatter(bytes.toString("utf8")), digest: digestOf(bytes) }
  }

  const userRecord = (name: string, description: string, body: string, disable: boolean, digest: string): SkillRecord => ({
    name,
    description,
    scope: "user",
    relativePath: `user/${name}/SKILL.md`,
    digest,
    trusted: true,
    disableModelInvocation: disable,
    modelInvocable: !disable,
  })

  return {
    list: () => discover().map((entry) => entry.record),

    resolveForModel: () => discover().map((entry) => entry.record).filter((record) => record.modelInvocable),

    load: (rawName) => {
      const name = validateName(rawName)
      const found = discover().find((entry) => entry.record.name === name)
      if (found === undefined || !found.record.modelInvocable) {
        throw new SkillError(404, "SKILL_NOT_FOUND", "Skill not found or not trusted")
      }
      const bytes = readRegularSkillFile(dirname(found.absoluteFile), found.absoluteFile)
      if (bytes === null) {
        throw new SkillError(404, "SKILL_NOT_FOUND", "Skill not found or not trusted")
      }
      const parsed = parseFrontMatter(bytes.toString("utf8"))
      return {
        name: found.record.name,
        description: found.record.description,
        body: parsed.body.trim(),
      }
    },

    create: (input) => {
      const name = validateName(input.name)
      const description = validateDescription(input.description)
      const body = validateBody(input.body)
      const disable = validateDisable(input.disableModelInvocation)
      mkdirSync(options.userRoot, { recursive: true })
      const root = safeRealRoot(options.userRoot)
      if (root === null) throw new SkillError(500, "SKILLS_UNAVAILABLE", "User skills directory is unavailable")
      const skillDir = userRootCandidate(name)
      if (existsSync(skillDir)) {
        const stat = lstatSync(skillDir)
        if (stat.isSymbolicLink() || !stat.isDirectory()) {
          throw new SkillError(400, "UNSAFE_SKILL_PATH", "Skill directory is a symlink or unsupported file")
        }
        throw new SkillError(409, "SKILL_EXISTS", "A user skill with this name already exists")
      }
      mkdirSync(join(root, name), { recursive: false })
      const realSkillDir = realpathSync(join(root, name))
      if (!isInside(root, realSkillDir)) {
        throw new SkillError(400, "UNSAFE_SKILL_PATH", "Skill path escapes the user skills directory")
      }
      const content = renderSkillFile(name, description, body, disable)
      const tmpPath = join(realSkillDir, `.SKILL.md.${randomUUID()}.tmp`)
      const skillFile = join(realSkillDir, "SKILL.md")
      writeFileSync(tmpPath, content, { encoding: "utf8", mode: 0o600 })
      renameSync(tmpPath, skillFile)
      return userRecord(name, description, body, disable, digestOf(Buffer.from(content, "utf8")))
    },

    update: (rawName, input) => {
      const name = validateName(rawName)
      const existing = readUserSkill(name)
      let nextDescription = name
      if (input.description !== undefined) {
        nextDescription = validateDescription(input.description)
      } else if (existing.parsed.meta["description"] !== undefined && existing.parsed.meta["description"].length > 0) {
        nextDescription = validateDescription(existing.parsed.meta["description"])
      }
      let nextBody = "No instructions provided."
      if (input.body !== undefined) {
        nextBody = validateBody(input.body)
      } else if (existing.parsed.body.trim().length > 0) {
        nextBody = existing.parsed.body
      }
      const existingDisable = !modelInvocationAllowed(existing.parsed.meta["disable-model-invocation"])
      const nextDisable = input.disableModelInvocation !== undefined
        ? validateDisable(input.disableModelInvocation)
        : existingDisable
      const content = renderSkillFile(name, nextDescription, nextBody, nextDisable)
      const tmpPath = join(existing.skillDir, `.SKILL.md.${randomUUID()}.tmp`)
      writeFileSync(tmpPath, content, { encoding: "utf8", mode: 0o600 })
      renameSync(tmpPath, existing.skillFile)
      return userRecord(name, nextDescription, nextBody, nextDisable, digestOf(Buffer.from(content, "utf8")))
    },

    remove: (rawName) => {
      const name = validateName(rawName)
      const existing = readUserSkill(name)
      const root = safeRealRoot(options.userRoot)
      if (root === null) throw new SkillError(404, "SKILL_NOT_FOUND", "User skill does not exist")
      const realDir = realpathSync(existing.skillDir)
      if (!isInside(root, realDir)) {
        throw new SkillError(400, "UNSAFE_SKILL_PATH", "Skill path escapes the user skills directory")
      }
      rmSync(realDir, { recursive: true, force: false })
    },

    setTrust: (rawName, trusted) => {
      if (typeof trusted !== "boolean") {
        throw new SkillError(400, "INVALID_TRUST", "trusted must be a boolean")
      }
      const name = validateName(rawName)
      const projectSpecs = roots.filter((spec) => spec.scope === "project")
      let target: { record: SkillRecord; absoluteFile: string; spec: RootSpec } | undefined
      for (const spec of projectSpecs) {
        for (const entry of scanRoot(spec)) {
          if (entry.record.name === name) target = { ...entry, spec }
        }
      }
      if (target === undefined) {
        throw new SkillError(404, "SKILL_NOT_FOUND", "Project skill does not exist")
      }
      options.store.setSkillTrust(target.absoluteFile, target.record.digest, trusted)
      const refreshed = scanRoot(target.spec).find((entry) => entry.absoluteFile === target.absoluteFile)
      return refreshed?.record ?? { ...target.record, trusted }
    },
  }
}
