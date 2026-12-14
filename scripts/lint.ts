import { existsSync, readdirSync, readFileSync, statSync } from "node:fs"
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
const isAppSourceFile = (relPath: string): boolean => {
  const normalized = relPath.replaceAll("\\", "/")
  return (
    (normalized.startsWith("apps/desktop/src/") || normalized.startsWith("apps/sidecar/src/")) &&
    !normalized.includes("/test/") &&
    !normalized.includes("/tests/")
  )
}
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

const getTypeReferenceText = (typeNode: ts.TypeNode): string => {
  if (!ts.isTypeReferenceNode(typeNode)) {
    return ""
  }
  const collectName = (name: ts.EntityName): string => {
    if (ts.isIdentifier(name)) {
      return name.text
    }
    return `${collectName(name.left)}.${name.right.text}`
  }
  return collectName(typeNode.typeName)
}

const unwrapParens = (expr: ts.Expression): ts.Expression => {
  let current = expr
  while (ts.isParenthesizedExpression(current)) {
    current = current.expression
  }
  return current
}

const FORBIDDEN_JSX_RETURN_TYPES = new Set([
  "JSX.Element",
  "React.JSX.Element",
  "ReactElement",
  "React.ReactElement",
])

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
      ts.isTypeReferenceNode(node) &&
      ts.isIdentifier(node.typeName) &&
      node.typeName.text === "Parameters" &&
      node.typeArguments?.some(
        (arg) =>
          ts.isTypeReferenceNode(arg) &&
          ts.isIdentifier(arg.typeName) &&
          arg.typeName.text === "Parameters",
      )
    ) {
      pushViolation(
        node,
        "no-nested-parameters-type",
        "Nested Parameters<Parameters<...>> type gymnastics are forbidden; import the concrete type directly",
      )
    }

    if (
      isDesktopAstryxGuardedFile(relPath) &&
      ts.isTypeReferenceNode(node) &&
      ((ts.isQualifiedName(node.typeName) &&
        ts.isIdentifier(node.typeName.left) &&
        node.typeName.left.text === "React" &&
        node.typeName.right.text === "FC") ||
        (ts.isIdentifier(node.typeName) && node.typeName.text === "FC"))
    ) {
      pushViolation(
        node,
        "no-react-fc",
        "React.FC / FC is forbidden; type component props directly on the parameter",
      )
    }

    if (
      isAppSourceFile(relPath) &&
      (ts.isArrowFunction(node) || ts.isFunctionExpression(node) || ts.isFunctionDeclaration(node)) &&
      node.type !== undefined &&
      FORBIDDEN_JSX_RETURN_TYPES.has(getTypeReferenceText(node.type))
    ) {
      pushViolation(
        node.type,
        "no-jsx-return-annotation",
        "Explicit JSX.Element / React.JSX.Element / ReactElement return annotation is forbidden; let TypeScript infer it",
      )
    }

    if (
      isAppSourceFile(relPath) &&
      ts.isCallExpression(node) &&
      ts.isIdentifier(node.expression) &&
      node.typeArguments !== undefined &&
      node.typeArguments.length > 0
    ) {
      const hookName = node.expression.text
      if (hookName === "useCallback" || hookName === "useMemo") {
        pushViolation(
          node,
          "no-redundant-hook-generic",
          `Explicit ${hookName}<...> generic is forbidden; type parameters directly instead`,
        )
      }
      if (hookName === "useState" && node.typeArguments.length === 1 && node.arguments.length === 1) {
        const typeArg = node.typeArguments[0]
        const initArg = node.arguments[0]
        if (typeArg !== undefined && initArg !== undefined) {
          const isRedundantBoolean =
            typeArg.kind === ts.SyntaxKind.BooleanKeyword &&
            (initArg.kind === ts.SyntaxKind.TrueKeyword || initArg.kind === ts.SyntaxKind.FalseKeyword)
          const isRedundantString =
            typeArg.kind === ts.SyntaxKind.StringKeyword && ts.isStringLiteralLike(initArg)
          const isRedundantNumber =
            typeArg.kind === ts.SyntaxKind.NumberKeyword && ts.isNumericLiteral(initArg)

          if (isRedundantBoolean || isRedundantString || isRedundantNumber) {
            pushViolation(
              node,
              "no-redundant-usestate-generic",
              "Redundant useState<...> generic is forbidden when TypeScript infers the type from the initial value",
            )
          }
        }
      }
    }

    if (
      isAppSourceFile(relPath) &&
      ts.isConditionalExpression(node) &&
      (ts.isConditionalExpression(unwrapParens(node.whenTrue)) ||
        ts.isConditionalExpression(unwrapParens(node.whenFalse)))
    ) {
      pushViolation(
        node,
        "no-nested-ternary",
        "Nested ternary expressions are forbidden; use if/else, switch, or a small helper function",
      )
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

const FORBIDDEN_NATIVE_WEB_EXTENSIONS = [
  ".ts",
  ".tsx",
  ".js",
  ".jsx",
  ".mjs",
  ".cjs",
  ".html",
  ".htm",
  ".css",
  ".scss",
  ".sass",
  ".less",
] as const

const FORBIDDEN_NATIVE_WEB_FILENAMES = new Set([
  "package.json",
  "package-lock.json",
  "bun.lock",
  "tsconfig.json",
  "vite.config.ts",
  "vite.config.js",
  "vite.config.mts",
  "tailwind.config.js",
  "tailwind.config.ts",
  "postcss.config.js",
  "postcss.config.cjs",
])

export const collectNativeWebViolations = (rootDir: string): ReadonlyArray<LintViolation> => {
  const nativeRoot = join(rootDir, "apps", "desktop", "native")
  if (!existsSync(nativeRoot)) {
    return []
  }
  const violations: Array<LintViolation> = []
  const visit = (dir: string): void => {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      if (entry.isDirectory()) {
        if (entry.name === "target" || entry.name === ".git") {
          continue
        }
        visit(join(dir, entry.name))
        continue
      }
      if (!entry.isFile()) {
        continue
      }
      const fullPath = join(dir, entry.name)
      const relPath = relative(rootDir, fullPath).replaceAll("\\", "/")
      const lower = entry.name.toLowerCase()
      const isForbiddenExt = FORBIDDEN_NATIVE_WEB_EXTENSIONS.some((ext) => lower.endsWith(ext))
      if (isForbiddenExt || FORBIDDEN_NATIVE_WEB_FILENAMES.has(lower)) {
        violations.push({
          file: relPath,
          line: 1,
          rule: "native-no-web-files",
          message: `Web frontend file "${entry.name}" is forbidden inside native Rust path apps/desktop/native/`,
        })
      }
    }
  }
  visit(nativeRoot)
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

  const violations = [...allFiles.flatMap(checkFile), ...collectNativeWebViolations(ROOT)]
  if (violations.length > 0) {
    for (const v of violations) {
      console.error(`${v.file}:${v.line} [${v.rule}] ${v.message}`)
    }
    process.exit(1)
  }
  console.log(`Lint passed (${allFiles.length} TypeScript files checked).`)
}

if (import.meta.main) {
  main()
}
