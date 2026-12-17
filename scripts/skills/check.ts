#!/usr/bin/env bun
/**
 * @file Automated skill integrity and normative guide verification.
 *
 * Verifies offline against skills-lock.json and .agents/skills/skills-manifest.json:
 *   - required GPUI Kit and Rust skills exist and match skills-lock.json hashes
 *   - required normative guides exist and match pinned LF-normalized SHA-256 hashes
 *   - redistribution license and attribution notices exist and match pinned hashes
 *   - repository agent instructions reference the required normative guides
 */

import { createHash } from 'node:crypto'
import { existsSync, readdirSync, readFileSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'

export interface SkillViolation {
  ruleId: string
  file: string
  message: string
  remediation: string
}

export interface SkillCheckReport {
  exitCode: 0 | 1
  checkedSkills: number
  checkedCustomSkills: number
  checkedGuides: number
  checkedLicenses: number
  checkedInstructions: number
  violations: SkillViolation[]
}

interface LockSkillEntry {
  source?: string
  sourceType?: string
  skillPath?: string
  commit?: string
  computedHash?: string
}

interface SkillsLock {
  version?: number
  skills?: Record<string, LockSkillEntry>
}

interface ManifestSkill {
  name: string
  source: string
  commit: string
  skillPath: string
  license: string
  folderHash: string
}

interface ManifestCustomSkill {
  name: string
  origin: string
  owner: string
  license: string
  skillPath: string
  requiredReferences: string[]
  folderHash: string
}

interface ManifestFileHash {
  path: string
  sha256Lf: string
}

interface ManifestInstructionCheck {
  path: string
  requiredReferences: string[]
}

interface SkillsManifest {
  schemaVersion?: number
  hashAlgorithm?: string
  requiredSkills?: ManifestSkill[]
  customSkills?: ManifestCustomSkill[]
  requiredGuides?: ManifestFileHash[]
  licenseFiles?: ManifestFileHash[]
  instructionFiles?: ManifestInstructionCheck[]
}

const EXCLUDE_FILES = new Set(['metadata.json'])
const EXCLUDE_DIRS = new Set(['.git', '__pycache__', '__pypackages__'])

function normalizeLf(content: Buffer): Buffer {
  if (content.includes(0) || !content.includes('\r\n')) return content
  return Buffer.from(content.toString('latin1').replaceAll('\r\n', '\n'), 'latin1')
}

export function sha256LfBuffer(content: Buffer): string {
  return createHash('sha256').update(normalizeLf(content)).digest('hex')
}

function collectSkillFiles(dir: string, prefix: string, out: Array<{ path: string; content: Buffer }>): void {
  const entries = readdirSync(dir, { withFileTypes: true })
  for (const entry of entries) {
    if (EXCLUDE_FILES.has(entry.name) || (entry.isDirectory() && EXCLUDE_DIRS.has(entry.name))) {
      continue
    }
    const fullPath = join(dir, entry.name)
    const relPath = prefix + entry.name
    if (entry.isDirectory()) {
      collectSkillFiles(fullPath, `${relPath}/`, out)
    } else if (entry.isFile()) {
      out.push({ path: relPath, content: readFileSync(fullPath) })
    }
  }
}

export function computeSkillFolderHash(skillDir: string): string {
  const files: Array<{ path: string; content: Buffer }> = []
  collectSkillFiles(skillDir, '', files)
  const entries = files.map((file) => ({
    path: Buffer.from(file.path.split('\\').join('/'), 'utf-8'),
    content: normalizeLf(file.content),
  }))
  entries.sort((a, b) => Buffer.compare(a.path, b.path))
  const hash = createHash('sha256')
  for (const entry of entries) {
    hash.update(entry.path)
    hash.update('\0')
    hash.update(String(entry.content.length))
    hash.update('\0')
    hash.update(entry.content)
  }
  return hash.digest('hex')
}

function readJsonFile<T>(filePath: string): T | null {
  try {
    return JSON.parse(readFileSync(filePath, 'utf8')) as T
  } catch {
    return null
  }
}

function readTextSmart(filePath: string): string {
  const buf = readFileSync(filePath)
  if (buf.length >= 2 && buf[0] === 0xff && buf[1] === 0xfe) {
    return buf.subarray(2).toString('utf16le')
  }
  if (buf.length >= 3 && buf[0] === 0xef && buf[1] === 0xbb && buf[2] === 0xbf) {
    return buf.subarray(3).toString('utf8')
  }
  return buf.toString('utf8')
}

interface ParsedFrontmatter {
  name?: string
  description?: string
  license?: string
}

function parseYamlFrontmatter(markdown: string): ParsedFrontmatter | null {
  const match = /^---\r?\n([\s\S]*?)\r?\n---(?:\r?\n|$)/.exec(markdown)
  if (!match || match[1] === undefined) {
    return null
  }
  const block = match[1]
  const lines = block.split(/\r?\n/)
  const out: ParsedFrontmatter = {}
  let currentKey: keyof ParsedFrontmatter | null = null
  const multilineLines: string[] = []

  const flushMultiline = (): void => {
    if (currentKey && multilineLines.length > 0) {
      out[currentKey] = multilineLines.join(' ').trim()
    }
    currentKey = null
    multilineLines.length = 0
  }

  for (const line of lines) {
    const keyMatch = /^([A-Za-z0-9_-]+):\s*(.*)$/.exec(line)
    if (keyMatch && !line.startsWith(' ') && !line.startsWith('\t')) {
      flushMultiline()
      const key = keyMatch[1]
      const rawValue = (keyMatch[2] ?? '').trim()
      if (key === 'name' || key === 'description' || key === 'license') {
        if (rawValue === '>' || rawValue === '|' || rawValue === '>-' || rawValue === '|-') {
          currentKey = key
        } else if (rawValue.length > 0) {
          out[key] = rawValue.replace(/^["']|["']$/g, '')
        }
      }
      continue
    }
    if (currentKey && (line.startsWith('  ') || line.startsWith('\t'))) {
      multilineLines.push(line.trim())
    }
  }
  flushMultiline()
  return out
}

function stripFencedCodeBlocks(markdown: string): string {
  return markdown.replace(/```[\s\S]*?```/g, '')
}

function checkRelativeMarkdownLinks(
  filePath: string,
  repoRelPath: string,
  violations: SkillViolation[],
): void {
  const raw = readTextSmart(filePath)
  const prose = stripFencedCodeBlocks(raw)
  const linkPattern = /\[[^\]]+\]\(([^)]+)\)/g
  let match: RegExpExecArray | null = linkPattern.exec(prose)
  while (match !== null) {
    const rawTarget = (match[1] ?? '').trim()
    const targetNoTitle = rawTarget.split(/\s+/)[0] ?? ''
    if (
      targetNoTitle.length > 0 &&
      !targetNoTitle.startsWith('http://') &&
      !targetNoTitle.startsWith('https://') &&
      !targetNoTitle.startsWith('mailto:') &&
      !targetNoTitle.startsWith('#')
    ) {
      const cleanRel = targetNoTitle.split('#')[0] ?? ''
      if (cleanRel.length > 0) {
        const resolved = resolve(dirname(filePath), cleanRel)
        if (!existsSync(resolved)) {
          violations.push({
            ruleId: 'SKILL-BROKEN-LINK',
            file: repoRelPath,
            message: `Broken relative markdown link "${rawTarget}" in ${repoRelPath}`,
            remediation: `Fix or restore target "${cleanRel}" referenced by ${repoRelPath}.`,
          })
        }
      }
    }
    match = linkPattern.exec(prose)
  }
}

function checkCustomSkillGovernance(
  markdownPath: string,
  repoRelPath: string,
  violations: SkillViolation[],
): void {
  const prose = stripFencedCodeBlocks(readTextSmart(markdownPath))
  const lines = prose.split(/\r?\n/)
  const forbiddenDirectives: Array<{ pattern: RegExp; label: string }> = [
    { pattern: /\bpnpm\s+add\b/i, label: 'pnpm add' },
    { pattern: /\bnpm\s+install\b/i, label: 'npm install' },
    { pattern: /\byarn\s+add\b/i, label: 'yarn add' },
  ]
  for (const line of lines) {
    const lower = line.toLowerCase()
    if (lower.includes('never') || lower.includes('forbidden') || lower.includes('do not')) {
      continue
    }
    for (const check of forbiddenDirectives) {
      if (check.pattern.test(line)) {
        violations.push({
          ruleId: 'SKILL-GOVERNANCE-CONFLICT',
          file: repoRelPath,
          message: `Custom skill ${repoRelPath} recommends forbidden package manager command "${check.label}"`,
          remediation: 'Use bun and existing locked dependencies per OpenAgent AGENTS.md.',
        })
      }
    }
  }
}

export function checkSkills(root: string): SkillCheckReport {
  const violations: SkillViolation[] = []
  let checkedSkills = 0
  let checkedCustomSkills = 0
  let checkedGuides = 0
  let checkedLicenses = 0
  let checkedInstructions = 0

  const lockPath = join(root, 'skills-lock.json')
  if (!existsSync(lockPath)) {
    violations.push({
      ruleId: 'SKILL-LOCK-MISSING',
      file: 'skills-lock.json',
      message: 'skills-lock.json is missing',
      remediation: 'Restore skills-lock.json with pinned skill entries.',
    })
    return {
      exitCode: 1,
      checkedSkills,
      checkedCustomSkills,
      checkedGuides,
      checkedLicenses,
      checkedInstructions,
      violations,
    }
  }

  const lock = readJsonFile<SkillsLock>(lockPath)
  if (!lock || lock.version !== 2 || !lock.skills || typeof lock.skills !== 'object') {
    violations.push({
      ruleId: 'SKILL-LOCK-INVALID',
      file: 'skills-lock.json',
      message: 'skills-lock.json must be valid JSON with version === 2 and a skills object',
      remediation: 'Fix skills-lock.json schema to version 2.',
    })
    return {
      exitCode: 1,
      checkedSkills,
      checkedCustomSkills,
      checkedGuides,
      checkedLicenses,
      checkedInstructions,
      violations,
    }
  }

  const manifestPath = join(root, '.agents', 'skills', 'skills-manifest.json')
  if (!existsSync(manifestPath)) {
    violations.push({
      ruleId: 'SKILL-MANIFEST-MISSING',
      file: '.agents/skills/skills-manifest.json',
      message: '.agents/skills/skills-manifest.json is missing',
      remediation: 'Restore .agents/skills/skills-manifest.json.',
    })
    return {
      exitCode: 1,
      checkedSkills,
      checkedCustomSkills,
      checkedGuides,
      checkedLicenses,
      checkedInstructions,
      violations,
    }
  }

  const manifest = readJsonFile<SkillsManifest>(manifestPath)
  if (
    !manifest ||
    manifest.schemaVersion !== 1 ||
    manifest.hashAlgorithm !== 'sha256-lf' ||
    !Array.isArray(manifest.requiredSkills) ||
    (manifest.customSkills !== undefined && !Array.isArray(manifest.customSkills)) ||
    !Array.isArray(manifest.requiredGuides) ||
    !Array.isArray(manifest.licenseFiles) ||
    !Array.isArray(manifest.instructionFiles)
  ) {
    violations.push({
      ruleId: 'SKILL-MANIFEST-INVALID',
      file: '.agents/skills/skills-manifest.json',
      message: 'skills-manifest.json is invalid or missing required arrays',
      remediation: 'Restore valid schemaVersion 1 structure in .agents/skills/skills-manifest.json.',
    })
    return {
      exitCode: 1,
      checkedSkills,
      checkedCustomSkills,
      checkedGuides,
      checkedLicenses,
      checkedInstructions,
      violations,
    }
  }

  const seenSkillNames = new Set<string>()
  const requiredSources = new Set<string>()

  for (const skill of manifest.requiredSkills) {
    checkedSkills += 1
    if (seenSkillNames.has(skill.name)) {
      violations.push({
        ruleId: 'SKILL-DUPLICATE-NAME',
        file: '.agents/skills/skills-manifest.json',
        message: `Duplicate skill name "${skill.name}" in skills-manifest.json`,
        remediation: `Ensure "${skill.name}" appears only once.`,
      })
    }
    seenSkillNames.add(skill.name)
    requiredSources.add(skill.source)

    if (!skill.license || skill.license.trim().length === 0) {
      violations.push({
        ruleId: 'SKILL-LICENSE-MISSING',
        file: '.agents/skills/skills-manifest.json',
        message: `Upstream skill "${skill.name}" is missing license metadata`,
        remediation: `Record the upstream SPDX license for "${skill.name}".`,
      })
    }

    const lockEntry = lock.skills[skill.name]
    const skillDir = join(root, '.agents', 'skills', skill.name)
    const skillMdPath = join(skillDir, 'SKILL.md')

    if (!lockEntry) {
      violations.push({
        ruleId: 'SKILL-LOCK-ENTRY-MISSING',
        file: 'skills-lock.json',
        message: `Required skill "${skill.name}" is missing from skills-lock.json`,
        remediation: `Pin "${skill.name}" in skills-lock.json.`,
      })
    } else {
      if (lockEntry.source !== skill.source || lockEntry.commit !== skill.commit || lockEntry.skillPath !== skill.skillPath) {
        violations.push({
          ruleId: 'SKILL-PROVENANCE-MISMATCH',
          file: 'skills-lock.json',
          message: `Skill "${skill.name}" provenance in skills-lock.json does not match skills-manifest.json`,
          remediation: `Align source, commit, and skillPath for "${skill.name}".`,
        })
      }
      if (lockEntry.computedHash !== skill.folderHash) {
        violations.push({
          ruleId: 'SKILL-HASH-MISMATCH',
          file: 'skills-lock.json',
          message: `Skill "${skill.name}" computedHash in skills-lock.json differs from skills-manifest.json`,
          remediation: `Verify unmodified upstream contents and update hashes for "${skill.name}".`,
        })
      }
    }

    if (!existsSync(skillMdPath)) {
      violations.push({
        ruleId: 'SKILL-DIR-MISSING',
        file: `.agents/skills/${skill.name}/SKILL.md`,
        message: `Required skill directory or SKILL.md is missing for "${skill.name}"`,
        remediation: `Restore .agents/skills/${skill.name}/ from pinned source ${skill.source}@${skill.commit}.`,
      })
      continue
    }

    const frontmatter = parseYamlFrontmatter(readTextSmart(skillMdPath))
    if (!frontmatter || frontmatter.name !== skill.name || !frontmatter.description) {
      violations.push({
        ruleId: 'SKILL-FRONTMATTER-INVALID',
        file: `.agents/skills/${skill.name}/SKILL.md`,
        message: `Skill "${skill.name}" has missing or mismatched YAML frontmatter (name/description)`,
        remediation: `Ensure SKILL.md starts with YAML frontmatter declaring name: ${skill.name} and description.`,
      })
    }

    const actualFolderHash = computeSkillFolderHash(skillDir)
    if (actualFolderHash !== skill.folderHash) {
      violations.push({
        ruleId: 'SKILL-HASH-MISMATCH',
        file: `.agents/skills/${skill.name}`,
        message: `Skill "${skill.name}" folder hash mismatch (expected ${skill.folderHash}, got ${actualFolderHash})`,
        remediation: `Restore unmodified skill "${skill.name}" from ${skill.source}@${skill.commit}.`,
      })
    }
  }

  for (const skill of manifest.customSkills ?? []) {
    checkedCustomSkills += 1
    if (seenSkillNames.has(skill.name)) {
      violations.push({
        ruleId: 'SKILL-DUPLICATE-NAME',
        file: '.agents/skills/skills-manifest.json',
        message: `Custom skill "${skill.name}" collides with another skill entry`,
        remediation: `Give "${skill.name}" a unique local name.`,
      })
    }
    seenSkillNames.add(skill.name)

    if (skill.origin !== 'local') {
      violations.push({
        ruleId: 'SKILL-CUSTOM-ORIGIN-INVALID',
        file: '.agents/skills/skills-manifest.json',
        message: `Custom skill "${skill.name}" must declare origin "local"`,
        remediation: `Set origin: "local" for "${skill.name}".`,
      })
    }

    if (lock.skills[skill.name] !== undefined) {
      violations.push({
        ruleId: 'SKILL-CUSTOM-IN-LOCK',
        file: 'skills-lock.json',
        message: `Local custom skill "${skill.name}" must not be registered as an upstream entry in skills-lock.json`,
        remediation: `Remove "${skill.name}" from skills-lock.json and govern it solely under customSkills.`,
      })
    }

    const expectedSkillPath = `.agents/skills/${skill.name}/SKILL.md`
    if (skill.skillPath !== expectedSkillPath) {
      violations.push({
        ruleId: 'SKILL-PROVENANCE-MISMATCH',
        file: '.agents/skills/skills-manifest.json',
        message: `Custom skill "${skill.name}" skillPath must be "${expectedSkillPath}"`,
        remediation: `Set skillPath to "${expectedSkillPath}".`,
      })
    }

    const skillDir = join(root, '.agents', 'skills', skill.name)
    const skillMdPath = join(skillDir, 'SKILL.md')
    if (!existsSync(skillMdPath)) {
      violations.push({
        ruleId: 'SKILL-DIR-MISSING',
        file: expectedSkillPath,
        message: `Custom skill directory or SKILL.md is missing for "${skill.name}"`,
        remediation: `Restore ${expectedSkillPath}.`,
      })
      continue
    }

    const frontmatter = parseYamlFrontmatter(readTextSmart(skillMdPath))
    if (
      !frontmatter ||
      frontmatter.name !== skill.name ||
      !frontmatter.description ||
      frontmatter.license !== skill.license
    ) {
      violations.push({
        ruleId: 'SKILL-FRONTMATTER-INVALID',
        file: expectedSkillPath,
        message: `Custom skill "${skill.name}" has invalid YAML frontmatter (expected name "${skill.name}", non-empty description, license "${skill.license}")`,
        remediation: `Fix YAML frontmatter in ${expectedSkillPath}.`,
      })
    }

    checkRelativeMarkdownLinks(skillMdPath, expectedSkillPath, violations)
    checkCustomSkillGovernance(skillMdPath, expectedSkillPath, violations)

    for (const refPath of skill.requiredReferences) {
      const normalizedPrefix = `.agents/skills/${skill.name}/`
      if (!refPath.startsWith(normalizedPrefix)) {
        violations.push({
          ruleId: 'SKILL-REF-MISSING',
          file: '.agents/skills/skills-manifest.json',
          message: `Required reference "${refPath}" must stay inside "${normalizedPrefix}"`,
          remediation: `Move supporting reference under "${normalizedPrefix}".`,
        })
        continue
      }
      const absRef = join(root, refPath)
      if (!existsSync(absRef)) {
        violations.push({
          ruleId: 'SKILL-REF-MISSING',
          file: refPath,
          message: `Required supporting reference file is missing: ${refPath}`,
          remediation: `Restore ${refPath}.`,
        })
        continue
      }
      checkRelativeMarkdownLinks(absRef, refPath, violations)
      checkCustomSkillGovernance(absRef, refPath, violations)
    }

    const actualFolderHash = computeSkillFolderHash(skillDir)
    if (actualFolderHash !== skill.folderHash) {
      violations.push({
        ruleId: 'SKILL-HASH-MISMATCH',
        file: `.agents/skills/${skill.name}`,
        message: `Custom skill "${skill.name}" folder hash mismatch (expected ${skill.folderHash}, got ${actualFolderHash})`,
        remediation: `Update folderHash in skills-manifest.json after verifying edits to "${skill.name}".`,
      })
    }
  }

  for (const guide of manifest.requiredGuides) {
    checkedGuides += 1
    const abs = join(root, guide.path)
    if (!existsSync(abs)) {
      violations.push({
        ruleId: 'SKILL-GUIDE-MISSING',
        file: guide.path,
        message: `Required normative guide file is missing: ${guide.path}`,
        remediation: `Restore ${guide.path} from the pinned skill archive.`,
      })
      continue
    }
    const actualHash = sha256LfBuffer(readFileSync(abs))
    if (actualHash !== guide.sha256Lf) {
      violations.push({
        ruleId: 'SKILL-HASH-MISMATCH',
        file: guide.path,
        message: `Normative guide hash mismatch for ${guide.path} (expected ${guide.sha256Lf}, got ${actualHash})`,
        remediation: `Restore unmodified normative guide ${guide.path}.`,
      })
    }
  }

  for (const lic of manifest.licenseFiles) {
    checkedLicenses += 1
    const abs = join(root, lic.path)
    if (!existsSync(abs)) {
      violations.push({
        ruleId: 'SKILL-LICENSE-MISSING',
        file: lic.path,
        message: `Required license or attribution file is missing: ${lic.path}`,
        remediation: `Restore ${lic.path} to preserve redistribution compliance.`,
      })
      continue
    }
    const actualHash = sha256LfBuffer(readFileSync(abs))
    if (actualHash !== lic.sha256Lf) {
      violations.push({
        ruleId: 'SKILL-HASH-MISMATCH',
        file: lic.path,
        message: `License/notice hash mismatch for ${lic.path}`,
        remediation: `Restore unmodified license/notice file ${lic.path}.`,
      })
    }
  }

  const noticesPath = join(root, '.agents', 'skills', 'THIRD_PARTY_NOTICES.md')
  if (existsSync(noticesPath)) {
    const noticesText = readTextSmart(noticesPath)
    for (const source of requiredSources) {
      if (!noticesText.includes(source)) {
        violations.push({
          ruleId: 'SKILL-NOTICE-UNATTRIBUTED',
          file: '.agents/skills/THIRD_PARTY_NOTICES.md',
          message: `THIRD_PARTY_NOTICES.md does not attribute upstream source "${source}"`,
          remediation: `Document "${source}" license and commit in .agents/skills/THIRD_PARTY_NOTICES.md.`,
        })
      }
    }
  }

  for (const doc of manifest.instructionFiles) {
    checkedInstructions += 1
    const abs = join(root, doc.path)
    if (!existsSync(abs)) {
      violations.push({
        ruleId: 'SKILL-INSTRUCTION-MISSING',
        file: doc.path,
        message: `Required agent instruction file is missing: ${doc.path}`,
        remediation: `Restore ${doc.path} with required normative skill references.`,
      })
      continue
    }
    const text = readTextSmart(abs)
    for (const ref of doc.requiredReferences) {
      if (!text.includes(ref)) {
        violations.push({
          ruleId: 'SKILL-GUIDE-UNREFERENCED',
          file: doc.path,
          message: `Instruction file ${doc.path} does not reference required guide/path "${ref}"`,
          remediation: `Add explicit reference to "${ref}" in ${doc.path}.`,
        })
      }
    }
  }

  return {
    exitCode: violations.length > 0 ? 1 : 0,
    checkedSkills,
    checkedCustomSkills,
    checkedGuides,
    checkedLicenses,
    checkedInstructions,
    violations,
  }
}

function formatReport(report: SkillCheckReport): string {
  const lines: string[] = []
  for (const v of report.violations) {
    lines.push(`${v.file} [${v.ruleId}] ${v.message}`)
    lines.push(`  remediation: ${v.remediation}`)
  }
  lines.push(
    `skills-check: skills=${report.checkedSkills} customSkills=${report.checkedCustomSkills} guides=${report.checkedGuides} licenses=${report.checkedLicenses} instructions=${report.checkedInstructions} violations=${report.violations.length} exitCode=${report.exitCode}`,
  )
  return lines.join('\n')
}

if (import.meta.main) {
  const rootArg = process.argv.findIndex((a) => a === '--root' || a.startsWith('--root='))
  let root = process.cwd()
  if (rootArg !== -1) {
    const arg = process.argv[rootArg]
    if (arg !== undefined) {
      root = arg.startsWith('--root=') ? arg.slice('--root='.length) : (process.argv[rootArg + 1] ?? process.cwd())
    }
  }
  const json = process.argv.includes('--json')
  const report = checkSkills(root)
  if (json) {
    console.log(JSON.stringify(report, null, 2))
  } else {
    console.log(formatReport(report))
  }
  process.exit(report.exitCode)
}
