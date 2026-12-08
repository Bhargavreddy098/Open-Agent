import { readdirSync, readFileSync, statSync } from "node:fs"
import { join, relative } from "node:path"
import ts from "typescript"

interface LintViolation {
  readonly file: string
  readonly line: number
  readonly rule: string
  readonly message: string
}

const ROOT = process.cwd()
const PACKAGE_DIR = join(ROOT, "packages", "ai")
const TARGET_DIRS = [join(PACKAGE_DIR, "src"), join(PACKAGE_DIR, "test")]

const collectTsFiles = (dir: string): ReadonlyArray<string> => {
  const entries = readdirSync(dir)
  const files: Array<string> = []
  for (const entry of entries) {
    const full = join(dir, entry)
    const stat = statSync(full)
    if (stat.isDirectory()) {
      files.push(...collectTsFiles(full))
    } else if (entry.endsWith(".ts") && !entry.endsWith(".d.ts")) {
      files.push(full)
    }
  }
  return files
}

const isEffectInternalFile = (relPath: string): boolean => {
  const normalized = relPath.replaceAll("\\", "/")
  return (
    normalized.includes("/src/core/") ||
    normalized.includes("/src/registry/") ||
    normalized.includes("/src/runtime/executor.ts") ||
    normalized.includes("/src/runtime/ai-service.ts") ||
    normalized.includes("/src/testing/") ||
    normalized.endsWith("/src/effect.ts") ||
    normalized.endsWith("/src/internal.ts") ||
    normalized.endsWith("/src/testing.ts")
  )
}

const checkFile = (filePath: string): ReadonlyArray<LintViolation> => {
  const relPath = relative(ROOT, filePath).replaceAll("\\", "/")
  const sourceText = readFileSync(filePath, "utf8")
  const sourceFile = ts.createSourceFile(filePath, sourceText, ts.ScriptTarget.ES2022, true)
  const violations: Array<LintViolation> = []

  const pushViolation = (node: ts.Node, rule: string, message: string): void => {
    const { line } = sourceFile.getLineAndCharacterOfPosition(node.getStart(sourceFile))
    violations.push({ file: relPath, line: line + 1, rule, message })
  }

  if (sourceText.includes("@opencode/ai")) {
    violations.push({
      file: relPath,
      line: 1,
      rule: "canonical-scope",
      message: "Forbidden @opencode/ai reference found; use @openagent/ai",
    })
  }

  const visit = (node: ts.Node): void => {
    if (ts.isVariableDeclarationList(node) && (node.flags & (ts.NodeFlags.Let | ts.NodeFlags.Const)) === 0) {
      pushViolation(node, "no-var", "Legacy var declarations are forbidden")
    }

    if (node.kind === ts.SyntaxKind.AnyKeyword) {
      pushViolation(node, "no-any", "Explicit any type is forbidden")
    }

    if (
      ts.isCallExpression(node) &&
      ts.isIdentifier(node.expression) &&
      node.expression.text === "require"
    ) {
      pushViolation(node, "esm-only", "CommonJS require() is forbidden")
    }

    if (ts.isImportDeclaration(node) && ts.isStringLiteral(node.moduleSpecifier)) {
      const mod = node.moduleSpecifier.text
      if (
        mod === "react" ||
        mod.startsWith("react/") ||
        mod === "react-dom" ||
        mod.startsWith("react-dom/") ||
        mod.startsWith("@tauri-apps/")
      ) {
        pushViolation(node, "ui-tauri-isolation", `Forbidden UI/Tauri import: ${mod}`)
      }
    }

    if (ts.isCatchClause(node) && node.block.statements.length === 0) {
      pushViolation(node, "no-silent-catch", "Silent empty catch {} block is forbidden")
    }

    if (
      !isEffectInternalFile(relPath) &&
      !relPath.includes("/test/") &&
      ts.isPropertyAccessExpression(node) &&
      node.name.text === "then" &&
      ts.isCallExpression(node.parent)
    ) {
      pushViolation(node, "async-await-boundary", "Use async/await instead of .then() chains outside Effect internals")
    }

    ts.forEachChild(node, visit)
  }

  visit(sourceFile)
  return violations
}

const main = (): void => {
  const allFiles = TARGET_DIRS.flatMap((dir) => {
    try {
      return collectTsFiles(dir)
    } catch (error: unknown) {
      const msg = error instanceof Error ? error.message : String(error)
      console.error(`Skipping missing lint target ${dir}: ${msg}`)
      return []
    }
  })

  const violations = allFiles.flatMap(checkFile)
  if (violations.length > 0) {
    for (const v of violations) {
      console.error(`${v.file}:${v.line} [${v.rule}] ${v.message}`)
    }
    process.exit(1)
  }
  console.log(`Lint passed (${allFiles.length} TypeScript files checked).`)
}

main()
