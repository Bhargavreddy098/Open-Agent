import { afterAll, beforeAll, describe, expect, test } from "bun:test"
import { mkdirSync, mkdtempSync, rmSync, truncateSync, writeFileSync } from "node:fs"
import { homedir, tmpdir } from "node:os"
import { join } from "node:path"
import {
  DOCUMENT_LIMITS,
  extractDocument,
  resolveHoundVenv,
  validateDocumentPath,
  type DocumentExtractionResult,
} from "../../src/documents/extract.ts"
import { handleDocumentRoutes } from "../../src/documents/routes.ts"

const buildPdf = (text: string): Buffer => {
  const stream = `BT /F1 12 Tf 20 100 Td (${text}) Tj ET`
  const objects = [
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 144] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>",
    `<< /Length ${stream.length} >>\nstream\n${stream}\nendstream`,
    "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
  ]
  let body = "%PDF-1.4\n"
  const offsets: number[] = []
  objects.forEach((object, index) => {
    offsets.push(body.length)
    body += `${index + 1} 0 obj\n${object}\nendobj\n`
  })
  const xrefOffset = body.length
  body += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n`
  for (const offset of offsets) {
    body += `${offset.toString().padStart(10, "0")} 00000 n \n`
  }
  body += `trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xrefOffset}\n%%EOF\n`
  return Buffer.from(body, "latin1")
}

const HOUND_HOME =
  process.env.OPENAGENT_HOUND_HOME?.trim() ||
  join(homedir(), ".openagent", "desktop", "tools", "hound", "12.4.1")

let workspace: string
let pdfPath: string

beforeAll(() => {
  workspace = mkdtempSync(join(tmpdir(), "openagent-documents-"))
  pdfPath = join(workspace, "report.pdf")
  writeFileSync(pdfPath, buildPdf("Hello OpenAgent"))
})

afterAll(() => {
  rmSync(workspace, { recursive: true, force: true })
})

const callRoute = (
  method: string,
  body: string | undefined,
  overrides: { readonly extract?: typeof extractDocument } = {},
): Promise<Response | null> =>
  handleDocumentRoutes(
    new Request("http://127.0.0.1/v1/documents/extract", { method, body }),
    new URL("http://127.0.0.1/v1/documents/extract"),
    { "Access-Control-Allow-Origin": "*" },
    {
      houndHome: undefined,
      env: { USERPROFILE: workspace },
      ...(overrides.extract !== undefined ? { extract: overrides.extract } : {}),
    },
  )

describe("document path validation", () => {
  test("accepts a user-picked absolute PDF path", async () => {
    const result = await validateDocumentPath(pdfPath, { USERPROFILE: workspace })
    expect(result.ok).toBe(true)
    if (result.ok) {
      expect(result.value.name).toBe("report.pdf")
    }
  })

  test("reads UTF-8 attachments without Hound and rejects binary data", async () => {
    const path = join(workspace, "notes.MD")
    writeFileSync(path, "x".repeat(DOCUMENT_LIMITS.maxCharacters - 1) + "🌱more")
    const response = await callRoute("POST", JSON.stringify({ path }))
    expect(response?.status).toBe(200)
    const result = await response?.json()
    expect(result).toMatchObject({ truncated: true, content: expect.stringMatching(/🌱$/u) })
    writeFileSync(path, "binary\0data")
    expect((await callRoute("POST", JSON.stringify({ path })))?.status).toBe(422)
  })

  test("rejects relative paths, wrong extensions, missing files and directories", async () => {
    expect((await validateDocumentPath("report.pdf", {})).ok).toBe(false)
    const textPath = join(workspace, "notes.exe")
    writeFileSync(textPath, "notes")
    const wrongExtension = await validateDocumentPath(textPath, { USERPROFILE: workspace })
    expect(wrongExtension.ok).toBe(false)
    const missing = await validateDocumentPath(join(workspace, "missing.pdf"), {})
    expect(missing.ok).toBe(false)
    const directory = await validateDocumentPath(workspace, {})
    expect(directory.ok).toBe(false)
  })

  test("rejects oversized and empty files", async () => {
    const empty = join(workspace, "empty.pdf")
    writeFileSync(empty, "")
    expect((await validateDocumentPath(empty, {})).ok).toBe(false)

    const big = join(workspace, "big.pdf")
    writeFileSync(big, "%PDF-1.4\n")
    truncateSync(big, DOCUMENT_LIMITS.maxBytes + 1)
    const oversized = await validateDocumentPath(big, { USERPROFILE: workspace })
    expect(oversized.ok).toBe(false)
    if (!oversized.ok) {
      expect(oversized.code).toBe("OVERSIZED_CONTENT")
    }
  })

  test("refuses files inside OpenAgent's application data", async () => {
    const dataDir = join(workspace, ".openagent")
    const houndHome = join(dataDir, "desktop", "tools", "hound", "12.4.1")
    mkdirSync(houndHome, { recursive: true })
    const secret = join(houndHome, "approval.pdf")
    writeFileSync(secret, buildPdf("secret"))
    mkdirSync(join(workspace, "data"), { recursive: true })
    const dataCopy = join(workspace, "data", "stored.pdf")
    writeFileSync(dataCopy, buildPdf("stored"))

    const blocked = await validateDocumentPath(secret, {
      USERPROFILE: workspace,
      OPENAGENT_DATA_DIR: join(workspace, "data"),
    })
    expect(blocked.ok).toBe(false)
    if (!blocked.ok) {
      expect(blocked.code).toBe("BLOCKED")
      expect(blocked.status).toBe(403)
    }
  })
})

describe("document route", () => {
  test("ignores other paths", async () => {
    const response = await handleDocumentRoutes(
      new Request("http://127.0.0.1/v1/chat/stream", { method: "POST" }),
      new URL("http://127.0.0.1/v1/chat/stream"),
      {},
      { houndHome: undefined },
    )
    expect(response).toBeNull()
  })

  test("rejects wrong methods, malformed JSON and unknown fields", async () => {
    const wrongMethod = await callRoute("GET", undefined)
    expect(wrongMethod?.status).toBe(405)

    const malformed = await callRoute("POST", "not json")
    expect(malformed?.status).toBe(400)

    const unknownKey = await callRoute("POST", JSON.stringify({ path: pdfPath, extra: true }))
    expect(unknownKey?.status).toBe(400)
  })

  test("returns the extracted document from the injected reader", async () => {
    const fakeExtract = (async (): Promise<DocumentExtractionResult> => ({
      ok: true,
      document: {
        name: "report.pdf",
        pages: 1,
        ocrUsed: false,
        qualityScore: 1,
        characters: 5,
        totalCharacters: 5,
        truncated: false,
        content: "Hello",
      },
    })) as typeof extractDocument
    const response = await callRoute("POST", JSON.stringify({ path: pdfPath }), {
      extract: fakeExtract,
    })
    expect(response?.status).toBe(200)
    const body = (await response?.json()) as { name: string; content: string }
    expect(body.name).toBe("report.pdf")
    expect(body.content).toBe("Hello")
  })

  test("maps extraction failures to typed sidecar errors", async () => {
    const fakeExtract = (async (): Promise<DocumentExtractionResult> => ({
      ok: false,
      error: { status: 422, code: "UNSUPPORTED_CONTENT", message: "No readable text" },
    })) as typeof extractDocument
    const response = await callRoute("POST", JSON.stringify({ path: pdfPath }), {
      extract: fakeExtract,
    })
    expect(response?.status).toBe(422)
    const body = (await response?.json()) as { error: { code: string } }
    expect(body.error.code).toBe("UNSUPPORTED_CONTENT")
  })
})

describe("managed venv extraction", () => {
  test("reports a missing runtime as an unavailable capability", async () => {
    const result = await extractDocument(
      pdfPath,
      { houndHome: join(workspace, "no-hound"), signal: new AbortController().signal },
      { USERPROFILE: workspace },
    )
    expect(result.ok).toBe(false)
    if (!result.ok) {
      expect(result.error.status).toBe(409)
      expect(result.error.code).toBe("CAPABILITY_UNAVAILABLE")
    }
  })

  test("extracts a local PDF through the managed Hound venv when installed", async () => {
    const venv = await resolveHoundVenv(HOUND_HOME)
    if (venv === null) {
      console.warn(`skipping managed venv extraction: no Hound manifest at ${HOUND_HOME}`)
      return
    }
    const result = await extractDocument(
      pdfPath,
      { houndHome: HOUND_HOME, signal: new AbortController().signal },
      { USERPROFILE: workspace },
    )
    if (!result.ok && result.error.code === "CAPABILITY_UNAVAILABLE") {
      console.warn("skipping managed venv extraction: documents profile not installed")
      return
    }
    expect(result.ok).toBe(true)
    if (result.ok) {
      expect(result.document.name).toBe("report.pdf")
      expect(result.document.pages).toBe(1)
      expect(result.document.content).toContain("Hello OpenAgent")
      expect(result.document.truncated).toBe(false)
      expect(result.document.characters).toBe(result.document.totalCharacters)
    }
  }, 40_000)

  test("honors an already-aborted request", async () => {
    const controller = new AbortController()
    controller.abort()
    const result = await extractDocument(
      pdfPath,
      { houndHome: HOUND_HOME, signal: controller.signal },
      { USERPROFILE: workspace },
    )
    const venv = await resolveHoundVenv(HOUND_HOME)
    if (venv !== null) {
      expect(result.ok).toBe(false)
      if (!result.ok) {
        expect(result.error.code).toBe("CANCELLED")
      }
    }
  })
})
