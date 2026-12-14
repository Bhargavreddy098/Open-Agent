import { afterEach, describe, expect, test } from 'bun:test'
import { cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { checkSkills } from './check.ts'

const REPO_ROOT = resolve(import.meta.dir, '../..')
const tempDirs: string[] = []

function makeTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix))
  tempDirs.push(dir)
  return dir
}

function createCleanSkillsFixture(): string {
  const root = makeTempDir('openagent-skills-fixture-')
  cpSync(join(REPO_ROOT, 'skills-lock.json'), join(root, 'skills-lock.json'))
  cpSync(join(REPO_ROOT, '.agents', 'skills', 'skills-manifest.json'), join(root, '.agents', 'skills', 'skills-manifest.json'))
  cpSync(join(REPO_ROOT, '.agents', 'skills', 'THIRD_PARTY_NOTICES.md'), join(root, '.agents', 'skills', 'THIRD_PARTY_NOTICES.md'))
  cpSync(join(REPO_ROOT, '.agents', 'skills', 'LICENSES'), join(root, '.agents', 'skills', 'LICENSES'), { recursive: true })
  cpSync(join(REPO_ROOT, '.agents', 'skills', 'rust-skills', 'LICENSE'), join(root, '.agents', 'skills', 'rust-skills', 'LICENSE'))

  const manifest = JSON.parse(readFileSync(join(REPO_ROOT, '.agents', 'skills', 'skills-manifest.json'), 'utf8')) as {
    requiredSkills: Array<{ name: string }>
  }
  for (const skill of manifest.requiredSkills) {
    cpSync(join(REPO_ROOT, '.agents', 'skills', skill.name), join(root, '.agents', 'skills', skill.name), { recursive: true })
  }

  for (const docPath of ['AGENTS.md', 'CLAUDE.md', 'apps/desktop/AGENTS.md', 'apps/desktop/GEMINI.md']) {
    const dest = join(root, docPath)
    mkdirSync(resolve(dest, '..'), { recursive: true })
    cpSync(join(REPO_ROOT, docPath), dest)
  }
  return root
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop()
    if (dir) rmSync(dir, { recursive: true, force: true })
  }
})

describe('scripts/skills/check.ts (Phase 1)', () => {
  test('passes on the real repository with all required skills, guides, licenses, and instruction references', () => {
    const report = checkSkills(REPO_ROOT)
    expect(report.exitCode).toBe(0)
    expect(report.violations).toEqual([])
    expect(report.checkedSkills).toBeGreaterThanOrEqual(31)
    expect(report.checkedGuides).toBeGreaterThanOrEqual(31)
    expect(report.checkedLicenses).toBeGreaterThanOrEqual(5)
    expect(report.checkedInstructions).toBe(4)
  })

  test('passes on a clean isolated fixture tree', () => {
    const root = createCleanSkillsFixture()
    const report = checkSkills(root)
    expect(report.exitCode).toBe(0)
    expect(report.violations).toEqual([])
  }, 15_000)

  test('fails when a required normative guide is missing', () => {
    const root = createCleanSkillsFixture()
    rmSync(join(root, '.agents', 'skills', 'gpui-kit-design-guides', 'references', 'design-guides.md'))
    const report = checkSkills(root)
    expect(report.exitCode).toBe(1)
    expect(report.violations.some((v) => v.ruleId === 'SKILL-GUIDE-MISSING')).toBe(true)
  }, 15_000)

  test('fails when a normative guide or skills-lock.json hash is tampered', () => {
    const root = createCleanSkillsFixture()
    const codingGuidePath = join(root, '.agents', 'skills', 'gpui-kit', 'references', 'coding-guides.md')
    writeFileSync(codingGuidePath, readFileSync(codingGuidePath, 'utf8') + '\n<!-- tampered -->\n', 'utf8')

    const lockPath = join(root, 'skills-lock.json')
    const lock = JSON.parse(readFileSync(lockPath, 'utf8')) as {
      skills: Record<string, { computedHash: string }>
    }
    if (lock.skills['rust-module-layout']) {
      lock.skills['rust-module-layout'].computedHash = '0'.repeat(64)
    }
    writeFileSync(lockPath, JSON.stringify(lock, null, 2), 'utf8')

    const report = checkSkills(root)
    expect(report.exitCode).toBe(1)
    expect(
      report.violations.some(
        (v) => v.ruleId === 'SKILL-HASH-MISMATCH' && v.file.includes('coding-guides.md'),
      ),
    ).toBe(true)
    expect(
      report.violations.some(
        (v) => v.ruleId === 'SKILL-HASH-MISMATCH' && v.file === 'skills-lock.json',
      ),
    ).toBe(true)
  }, 15_000)

  test('fails when a redistribution license notice is missing', () => {
    const root = createCleanSkillsFixture()
    rmSync(join(root, '.agents', 'skills', 'LICENSES', 'longbridge-gpui-kit-LICENSE-APACHE.txt'))
    const report = checkSkills(root)
    expect(report.exitCode).toBe(1)
    expect(report.violations.some((v) => v.ruleId === 'SKILL-LICENSE-MISSING')).toBe(true)
  }, 15_000)

  test('fails when an agent instruction file drops required normative guide references', () => {
    const root = createCleanSkillsFixture()
    writeFileSync(join(root, 'apps', 'desktop', 'AGENTS.md'), '# Empty\n', 'utf8')
    const report = checkSkills(root)
    expect(report.exitCode).toBe(1)
    expect(
      report.violations.some(
        (v) => v.ruleId === 'SKILL-GUIDE-UNREFERENCED' && v.file === 'apps/desktop/AGENTS.md',
      ),
    ).toBe(true)
  }, 15_000)
})
