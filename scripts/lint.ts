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
const TARGET_DIRS = [
  join(ROOT, "packages", "ai", "src"),
  join(ROOT, "packages", "ai", "test"),
  join(ROOT, "apps", "sidecar", "src"),
  join(ROOT, "apps", "sidecar", "test"),
  join(ROOT, "apps", "desktop", "src"),
  join(ROOT, "apps", "desktop", "test"),
]

const collectTsFiles = (dir: string): ReadonlyArray<string> => {
  const entries = readdirSync(dir)
  const files: Array<string> = []
  for (const entry of entries) {
    const full = join(dir, entry)
    const stat = statSync(full)
    if (stat.isDirectory()) {
      files.push(...collectTsFiles(full))
    } else if ((entry.endsWith(".ts") || entry.endsWith(".tsx")) && !entry.endsWith(".d.ts")) {
      files.push(full)
    }
  }
  return files
}

const isAiPackageFile = (relPath: string): boolean => relPath.startsWith("packages/ai/")
const isDesktopFrontendFile = (relPath: string): boolean => relPath.startsWith("apps/desktop/")
const isDesktopAstryxGuardedFile = (relPath: string): boolean => {
  const normalized = relPath.replaceAll("\\", "/")
  return (
    normalized.startsWith("apps/desktop/src/") &&
    !normalized.includes("/test/") &&
    !normalized.includes("/tests/") &&
    normalized !== "apps/desktop/src/astryx-themes.ts"
  )
}

const FORBIDDEN_UI_LIBRARIES = [
  "@mui/",
  "@chakra-ui/",
  "antd",
  "@radix-ui/",
  "@headlessui/",
  "@mantine/",
  "@nextui-org/",
  "@heroui/",
  "primereact",
  "daisyui",
] as const

const FORBIDDEN_NATIVE_HTML_CONTROLS = new Set([
  "button",
  "input",
  "textarea",
  "select",
  "dialog",
])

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
  const sourceLines = sourceText.split(/\r?\n/)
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
        isAiPackageFile(relPath) &&
        (mod === "react" ||
          mod.startsWith("react/") ||
          mod === "react-dom" ||
          mod.startsWith("react-dom/") ||
          mod.startsWith("@tauri-apps/"))
      ) {
        pushViolation(node, "ui-tauri-isolation", `Forbidden UI/Tauri import: ${mod}`)
      }
      if (isDesktopFrontendFile(relPath) && (mod === "@openagent/ai" || mod.startsWith("@openagent/ai/"))) {
        pushViolation(
          node,
          "frontend-ai-sdk-isolation",
          `Forbidden @openagent/ai import in desktop frontend: ${mod}`,
        )
      }
      if (isDesktopAstryxGuardedFile(relPath)) {
        const matchedUiLib = FORBIDDEN_UI_LIBRARIES.find((pkg) =>
          pkg.endsWith("/") ? mod.startsWith(pkg) : mod === pkg || mod.startsWith(`${pkg}/`),
        )
        if (matchedUiLib !== undefined) {
          pushViolation(
            node,
            "astryx-no-competing-ui",
            `Competing UI library import "${mod}" is forbidden in apps/desktop/src; use @astryxdesign/core/*`,
          )
        }
        if (mod === "@astryxdesign/core") {
          pushViolation(
            node,
            "astryx-subpath-import",
            'Bare "@astryxdesign/core" barrel import is forbidden; import per-component subpath "@astryxdesign/core/<Component>"',
          )
        }
      }
    }

    if (
      isDesktopAstryxGuardedFile(relPath) &&
      relPath.endsWith(".tsx") &&
      (ts.isJsxOpeningElement(node) || ts.isJsxSelfClosingElement(node)) &&
      ts.isIdentifier(node.tagName) &&
      FORBIDDEN_NATIVE_HTML_CONTROLS.has(node.tagName.text)
    ) {
      const { line } = sourceFile.getLineAndCharacterOfPosition(node.getStart(sourceFile))
      const prevLine = line > 0 ? (sourceLines[line - 1] ?? "") : ""
      if (!prevLine.includes("// astryx-allow-native:")) {
        pushViolation(
          node,
          "astryx-no-native-control",
          `Raw HTML <${node.tagName.text}> is forbidden; use @astryxdesign/core component (or justify with "// astryx-allow-native: <reason>" on the preceding line)`,
        )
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
      const code =
        typeof error === "object" && error !== null && "code" in error
          ? String((error as { code?: unknown }).code)
          : ""
      if (code === "ENOENT") {
        return []
      }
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
