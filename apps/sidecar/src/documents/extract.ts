import { readFile, realpath, stat } from "node:fs/promises"
import { basename, extname, isAbsolute, join, resolve, sep } from "node:path"

/**
 * Local document reading for the chat composer.
 *
 * The user picks a file through the desktop dialog; the path arrives here and
 * is the only filesystem access granted. Extraction runs in the managed Hound
 * venv (pdfplumber + pypdfium2 + rapidocr) with a minimal environment, no
 * network, a byte cap, and a hard timeout. Files inside OpenAgent's own data
 * directories are refused so a picked path can never read application secrets.
 */

export const DOCUMENT_LIMITS = {
  maxBytes: 25 * 1024 * 1024,
  maxCharacters: 60_000,
  timeoutMs: 60_000,
  maxOutputBytes: 8 * 1024 * 1024,
} as const

export interface ExtractedDocument {
  readonly name: string
  readonly pages: number
  readonly ocrUsed: boolean
  readonly qualityScore: number
  readonly characters: number
  readonly totalCharacters: number
  readonly truncated: boolean
  readonly content: string
}

export interface DocumentExtractionError {
  readonly status: number
  readonly code: string
  readonly message: string
}

export type DocumentExtractionResult =
  | { readonly ok: true; readonly document: ExtractedDocument }
  | { readonly ok: false; readonly error: DocumentExtractionError }

const fail = (status: number, code: string, message: string): DocumentExtractionResult => ({
  ok: false,
  error: { status, code, message },
})

const EXTRACTION_SCRIPT = `
import json, sys
try:
    from master_fetch.pdf_extractor import extract_pdf
except ImportError:
    print(json.dumps({"capabilityMissing": True}))
    sys.exit(3)
from master_fetch.ocr import ocr_available, ocr_pdf

LIMIT = ${DOCUMENT_LIMITS.maxBytes}
with open(sys.argv[1], "rb") as handle:
    body = handle.read(LIMIT + 1)
if len(body) > LIMIT:
    print(json.dumps({"oversized": True}))
    sys.exit(4)

result = extract_pdf(body)
if result.scanned and not result.encrypted and ocr_available():
    ocr_result = ocr_pdf(body)
    if ocr_result.content and not ocr_result.error:
        result.content = ocr_result.content
        result.error = ""
        result.scanned = False
        result.ocr_fallback_used = True
        result.quality_score = max(result.quality_score, 0.9)
        result.content_ok = True
    elif ocr_result.error:
        result.error = ocr_result.error

print(json.dumps({
    "pages": getattr(result, "pages_total", 0) or 0,
    "qualityScore": float(getattr(result, "quality_score", 0.0) or 0.0),
    "ocrUsed": bool(getattr(result, "ocr_fallback_used", False)),
    "encrypted": bool(getattr(result, "encrypted", False)),
    "contentOk": bool(getattr(result, "content_ok", False)),
    "error": getattr(result, "error", "") or "",
    "markdown": "\\n\\n".join(result.content) if result.content else "",
}))
`.trim()

interface HoundVenv {
  readonly python: string
  readonly runtimeHome: string
}

/**
 * Resolves the managed Hound venv interpreter from the manifest the desktop
 * host validated. Only the manifest's relative `pythonExecutable` is trusted.
 */
export const resolveHoundVenv = async (
  houndHome: string | undefined,
): Promise<HoundVenv | null> => {
  if (houndHome === undefined || houndHome.trim().length === 0) {
    return null
  }
  const home = resolve(houndHome)
  try {
    const manifestText = await Bun.file(join(home, "manifest.json")).text()
    const manifest: unknown = JSON.parse(manifestText)
    if (typeof manifest !== "object" || manifest === null) {
      return null
    }
    const pythonExecutable = (manifest as { readonly pythonExecutable?: unknown }).pythonExecutable
    if (typeof pythonExecutable !== "string" || pythonExecutable.length === 0) {
      return null
    }
    if (isAbsolute(pythonExecutable) || pythonExecutable.split(/[\\/]/).includes("..")) {
      return null
    }
    const python = resolve(home, ...pythonExecutable.split("/"))
    if (!python.startsWith(`${home}${sep}`)) {
      return null
    }
    const stats = await stat(python)
    if (!stats.isFile()) {
      return null
    }
    return { python, runtimeHome: join(home, "runtime-home") }
  } catch {
    return null
  }
}

const protectedRoots = (env: Readonly<Record<string, string | undefined>>): Array<string> => {
  const roots: Array<string> = []
  const dataDir = env.OPENAGENT_DATA_DIR?.trim()
  if (dataDir !== undefined && dataDir.length > 0) {
    roots.push(resolve(dataDir))
  }
  const profile = env.USERPROFILE?.trim() || env.HOME?.trim()
  if (profile !== undefined && profile.length > 0) {
    roots.push(resolve(profile, ".openagent"))
  }
  const houndHome = env.OPENAGENT_HOUND_HOME?.trim()
  if (houndHome !== undefined && houndHome.length > 0) {
    roots.push(resolve(houndHome))
  }
  return roots
}

const isInsideRoot = (path: string, root: string): boolean => {
  const normalizedPath = path.toLowerCase()
  const normalizedRoot = root.toLowerCase()
  return normalizedPath === normalizedRoot || normalizedPath.startsWith(`${normalizedRoot}${sep}`)
}

export interface ValidatedDocumentPath {
  readonly path: string
  readonly name: string
}

export const validateDocumentPath = async (
  rawPath: unknown,
  env: Readonly<Record<string, string | undefined>>,
): Promise<{ readonly ok: true; readonly value: ValidatedDocumentPath } | {
  readonly ok: false
  readonly status: number
  readonly code: string
  readonly message: string
}> => {
  if (typeof rawPath !== "string" || rawPath.trim().length === 0) {
    return { ok: false, status: 400, code: "INVALID_REQUEST", message: "path must be a non-empty string" }
  }
  const candidate = rawPath.trim()
  if (candidate.includes("\u0000") || !isAbsolute(candidate)) {
    return { ok: false, status: 400, code: "INVALID_REQUEST", message: "path must be an absolute file path" }
  }
  const extension = extname(candidate).toLowerCase()
  if (![".pdf", ".txt", ".md", ".csv", ".json"].includes(extension)) {
    return { ok: false, status: 400, code: "INVALID_REQUEST", message: "Choose a PDF, TXT, Markdown, CSV, or JSON file" }
  }

  let real: string
  let stats: Awaited<ReturnType<typeof stat>>
  try {
    real = await realpath(candidate)
    stats = await stat(real)
  } catch {
    return { ok: false, status: 404, code: "NOT_FOUND", message: "The selected file could not be read" }
  }
  if (!stats.isFile() || extname(real).toLowerCase() !== extension) {
    return { ok: false, status: 400, code: "INVALID_REQUEST", message: "The selected path is not a file" }
  }
  if (stats.size <= 0) {
    return { ok: false, status: 400, code: "INVALID_REQUEST", message: "The selected file is empty" }
  }
  if (stats.size > DOCUMENT_LIMITS.maxBytes) {
    return {
      ok: false,
      status: 413,
      code: "OVERSIZED_CONTENT",
      message: "The selected file is larger than 25 MB",
    }
  }
  for (const root of protectedRoots(env)) {
    if (isInsideRoot(real, root)) {
      return {
        ok: false,
        status: 403,
        code: "BLOCKED",
        message: "Files inside OpenAgent's application data cannot be attached",
      }
    }
  }
  return { ok: true, value: { path: real, name: basename(real) } }
}

const minimalChildEnv = (runtimeHome: string, venvBin: string): Record<string, string> => {
  const env: Record<string, string> = {
    HOME: runtimeHome,
    USERPROFILE: runtimeHome,
    APPDATA: join(runtimeHome, "AppData", "Roaming"),
    LOCALAPPDATA: join(runtimeHome, "AppData", "Local"),
    TEMP: join(runtimeHome, "temp"),
    TMP: join(runtimeHome, "temp"),
    PYTHONNOUSERSITE: "1",
    PYTHONUTF8: "1",
    PYTHONIOENCODING: "utf-8",
    PYTHONDONTWRITEBYTECODE: "1",
    PATH: venvBin,
  }
  for (const key of ["SYSTEMROOT", "SystemRoot", "WINDIR", "ComSpec", "PATHEXT"]) {
    const value = process.env[key]
    if (value !== undefined) env[key] = value
  }
  return env
}

const pythonBinDir = (python: string): string => {
  const index = Math.max(python.lastIndexOf("/"), python.lastIndexOf("\\"))
  return index > 0 ? python.slice(0, index) : python
}

interface RawExtraction {
  readonly pages?: unknown
  readonly qualityScore?: unknown
  readonly ocrUsed?: unknown
  readonly encrypted?: unknown
  readonly contentOk?: unknown
  readonly error?: unknown
  readonly markdown?: unknown
  readonly capabilityMissing?: unknown
  readonly oversized?: unknown
}

export interface ExtractDocumentOptions {
  readonly houndHome: string | undefined
  readonly signal: AbortSignal
  readonly timeoutMs?: number
}

export const extractDocument = async (
  rawPath: unknown,
  options: ExtractDocumentOptions,
  env: Readonly<Record<string, string | undefined>> = process.env,
): Promise<DocumentExtractionResult> => {
  const validated = await validateDocumentPath(rawPath, env)
  if (!validated.ok) {
    return fail(validated.status, validated.code, validated.message)
  }
  const { name, path } = validated.value
  if (extname(path).toLowerCase() !== ".pdf") {
    let text: string
    try {
      const bytes = await readFile(path, { signal: options.signal })
      text = new TextDecoder("utf-8", { fatal: true }).decode(bytes)
    } catch (error: unknown) {
      if (options.signal.aborted) {
        return fail(499, "CANCELLED", "Reading the file was cancelled")
      }
      return fail(422, "UNSUPPORTED_CONTENT", "Could not read this file as UTF-8 text")
    }
    if (!text.trim() || text.includes("\u0000")) {
      return fail(422, "UNSUPPORTED_CONTENT", "Choose a non-empty text file")
    }
    let totalCharacters = 0
    let end = 0
    for (const character of text) {
      if (++totalCharacters <= DOCUMENT_LIMITS.maxCharacters) {
        end += character.length
      }
    }
    return {
      ok: true,
      document: {
        name, pages: 0, ocrUsed: false, qualityScore: 1,
        characters: Math.min(totalCharacters, DOCUMENT_LIMITS.maxCharacters),
        totalCharacters,
        truncated: end < text.length,
        content: text.slice(0, end),
      },
    }
  }
  const venv = await resolveHoundVenv(options.houndHome)
  if (venv === null) {
    return fail(
      409,
      "CAPABILITY_UNAVAILABLE",
      "PDF reading needs the managed Hound runtime. Run `bun run provision:hound -- --profile documents`.",
    )
  }
  if (options.signal.aborted) {
    return fail(499, "CANCELLED", "The document request was cancelled")
  }

  const timeoutMs = options.timeoutMs ?? DOCUMENT_LIMITS.timeoutMs
  let child: ReturnType<typeof Bun.spawn>
  try {
    child = Bun.spawn([venv.python, "-c", EXTRACTION_SCRIPT, validated.value.path], {
      cwd: venv.runtimeHome,
      env: minimalChildEnv(venv.runtimeHome, pythonBinDir(venv.python)),
      stdin: "ignore",
      stdout: "pipe",
      stderr: "ignore",
    })
  } catch {
    return fail(500, "INTERNAL_ERROR", "The document reader could not start")
  }

  let timer: ReturnType<typeof setTimeout> | undefined
  let onAbort: (() => void) | undefined
  const interrupted = new Promise<"timeout" | "aborted">((resolveInterrupt) => {
    timer = setTimeout(() => resolveInterrupt("timeout"), timeoutMs)
    onAbort = () => resolveInterrupt("aborted")
    options.signal.addEventListener("abort", onAbort, { once: true })
  })

  try {
    const waitForExit = async (): Promise<
      { readonly kind: "exit"; readonly code: number } | { readonly kind: "interrupted"; readonly reason: "timeout" | "aborted" }
    > => {
      const code = await child.exited
      return { kind: "exit", code }
    }
    const waitForInterrupt = async () => ({ kind: "interrupted" as const, reason: await interrupted })
    const outcome = await Promise.race([waitForExit(), waitForInterrupt()])
    if (outcome.kind === "interrupted") {
      child.kill()
      await child.exited.catch(() => undefined)
      if (outcome.reason === "aborted") {
        return fail(499, "CANCELLED", "The document request was cancelled")
      }
      return fail(504, "TIMEOUT", "Reading the PDF timed out")
    }

    const output = child.stdout as ReadableStream<Uint8Array>
    const stdout = await new Response(output).arrayBuffer()
    if (stdout.byteLength > DOCUMENT_LIMITS.maxOutputBytes) {
      return fail(413, "OVERSIZED_CONTENT", "The extracted document was too large to return safely")
    }
    let parsed: RawExtraction
    try {
      parsed = JSON.parse(new TextDecoder().decode(stdout)) as RawExtraction
    } catch {
      return fail(500, "INTERNAL_ERROR", "The document reader returned an unreadable result")
    }

    if (parsed.capabilityMissing === true) {
      return fail(
        409,
        "CAPABILITY_UNAVAILABLE",
        "PDF reading is not installed. Run `bun run provision:hound -- --profile documents`.",
      )
    }
    if (parsed.oversized === true) {
      return fail(413, "OVERSIZED_CONTENT", "The selected file is larger than 25 MB")
    }
    if (outcome.code !== 0) {
      return fail(500, "INTERNAL_ERROR", "The document reader could not read this PDF")
    }
    if (parsed.encrypted === true) {
      return fail(422, "UNSUPPORTED_CONTENT", "Password-protected PDFs are not supported")
    }
    const markdown = typeof parsed.markdown === "string" ? parsed.markdown : ""
    if (parsed.contentOk !== true || markdown.trim().length === 0) {
      return fail(
        422,
        "UNSUPPORTED_CONTENT",
        "No readable text was found in this PDF",
      )
    }

    const characters = Array.from(markdown)
    const content = characters.slice(0, DOCUMENT_LIMITS.maxCharacters).join("")
    const truncated = characters.length > DOCUMENT_LIMITS.maxCharacters
    return {
      ok: true,
      document: {
        name: validated.value.name,
        pages: typeof parsed.pages === "number" && Number.isSafeInteger(parsed.pages) ? parsed.pages : 0,
        ocrUsed: parsed.ocrUsed === true,
        qualityScore:
          typeof parsed.qualityScore === "number" && Number.isFinite(parsed.qualityScore)
            ? Math.min(Math.max(parsed.qualityScore, 0), 1)
            : 0,
        characters: Math.min(characters.length, DOCUMENT_LIMITS.maxCharacters),
        totalCharacters: characters.length,
        truncated,
        content,
      },
    }
  } finally {
    if (timer !== undefined) {
      clearTimeout(timer)
    }
    if (onAbort !== undefined) {
      options.signal.removeEventListener("abort", onAbort)
    }
  }
}
