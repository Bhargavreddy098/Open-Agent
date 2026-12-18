//! Shared workspace file panel service with strict root confinement.
//!
//! Every path is relative to the canonical workspace root. Symlinks and
//! junctions are never followed, traversal and absolute paths are rejected,
//! and previews are bounded by size, line range and entry count.

import {
  closeSync,
  existsSync,
  lstatSync,
  openSync,
  readFileSync,
  readSync,
  readdirSync,
  realpathSync,
} from "node:fs"
import { join, extname, relative, resolve, sep } from "node:path"

const MAX_PATH_CHARS = 4096
const MAX_TREE_DEPTH = 4
const MAX_TREE_ENTRIES = 1000
const MAX_PREVIEW_BYTES = 512 * 1024
const MAX_IMAGE_BYTES = 2 * 1024 * 1024
const MAX_SEARCH_FILES = 2000
const MAX_SEARCH_MATCHES = 100
const MAX_SEARCH_FILE_BYTES = 256 * 1024
const MAX_LINE_RANGE = 2000
const SKIP_DIRECTORIES = new Set([".git", "node_modules", ".venv", "venv", "__pycache__", "dist", "build", "target"])

export interface WorkspaceFileNode {
  readonly path: string
  readonly name: string
  readonly kind: "file" | "directory"
  readonly size?: number
}

export interface WorkspaceTextPreview {
  readonly kind: "text"
  readonly path: string
  readonly size: number
  readonly language: string
  readonly content: string
  readonly totalLines: number
  readonly startLine: number
  readonly endLine: number
  readonly truncated: boolean
}

export interface WorkspaceBinaryPreview {
  readonly kind: "image" | "pdf" | "binary"
  readonly path: string
  readonly size: number
  readonly mimeType: string
  readonly truncated: boolean
  readonly dataBase64?: string
}

export type WorkspaceFilePreview = WorkspaceTextPreview | WorkspaceBinaryPreview

export interface WorkspaceSearchMatch {
  readonly path: string
  readonly kind: "name" | "content"
  readonly line?: number
  readonly preview?: string
}

export class WorkspaceFileError extends Error {
  readonly status: number
  readonly code: string

  constructor(status: number, code: string, message: string) {
    super(message)
    this.name = "WorkspaceFileError"
    this.status = status
    this.code = code
  }
}

export interface WorkspaceFilesOptions {
  readonly root: string
}

export interface WorkspaceFiles {
  tree(path?: string, depth?: number): ReadonlyArray<WorkspaceFileNode>
  read(path: string, startLine?: number, endLine?: number): WorkspaceFilePreview
  search(query: string, limit?: number): ReadonlyArray<WorkspaceSearchMatch>
}

const IMAGE_MIME: Record<string, string> = {
  ".png": "image/png",
  ".jpg": "image/jpeg",
  ".jpeg": "image/jpeg",
  ".gif": "image/gif",
  ".webp": "image/webp",
}

const languageFor = (filePath: string): string => {
  const ext = extname(filePath).toLowerCase()
  switch (ext) {
    case ".ts":
    case ".tsx":
      return "typescript"
    case ".js":
    case ".jsx":
    case ".mjs":
    case ".cjs":
      return "javascript"
    case ".json":
      return "json"
    case ".md":
    case ".markdown":
      return "markdown"
    case ".csv":
      return "csv"
    case ".tsv":
      return "tsv"
    case ".rs":
      return "rust"
    case ".py":
      return "python"
    case ".yml":
    case ".yaml":
      return "yaml"
    case ".toml":
      return "toml"
    case ".html":
    case ".htm":
      return "html"
    case ".css":
      return "css"
    case ".sql":
      return "sql"
    case ".sh":
      return "shell"
    default:
      return "plaintext"
  }
}

const validateRelativePath = (raw: string): ReadonlyArray<string> => {
  if (typeof raw !== "string" || raw.length > MAX_PATH_CHARS) {
    throw new WorkspaceFileError(400, "WORKSPACE_INVALID_PATH", "Workspace path is invalid")
  }
  if (raw.includes("\u0000") || raw.includes("\\")) {
    throw new WorkspaceFileError(400, "WORKSPACE_INVALID_PATH", "Workspace path must use forward slashes")
  }
  if (raw.startsWith("/") || /^[A-Za-z]:/.test(raw)) {
    throw new WorkspaceFileError(400, "WORKSPACE_INVALID_PATH", "Workspace path must be relative")
  }
  const segments = raw.split("/").filter((segment) => segment.length > 0)
  if (segments.some((segment) => segment === "." || segment === ".." || segment.includes("\u0000"))) {
    throw new WorkspaceFileError(400, "WORKSPACE_INVALID_PATH", "Workspace path must not contain dot segments")
  }
  if (segments.some((segment) => segment.toLowerCase() === ".git")) {
    throw new WorkspaceFileError(403, "WORKSPACE_GIT_DENIED", "Git metadata is not readable through the files panel")
  }
  return segments
}

const isBinaryBuffer = (bytes: Uint8Array): boolean => {
  const sample = Math.min(bytes.byteLength, 8192)
  for (let index = 0; index < sample; index += 1) {
    const byte = bytes[index]
    if (byte === 0) return true
    if (byte !== undefined && byte < 7) return true
  }
  return false
}

const isInside = (root: string, candidate: string): boolean => {
  const rel = relative(root, candidate)
  return rel.length > 0 && !rel.startsWith("..") && !rel.startsWith(sep) && !rel.startsWith("/")
}

export const createWorkspaceFiles = (options: WorkspaceFilesOptions): WorkspaceFiles => {
  const root = realpathSync(resolve(options.root))
  if (!lstatSync(root).isDirectory()) {
    throw new Error("Workspace root must be a directory")
  }

  const resolveEntry = (raw: string, allowRoot: boolean): { absolute: string; relativePath: string } => {
    const segments = validateRelativePath(raw)
    if (segments.length === 0 && !allowRoot) {
      throw new WorkspaceFileError(400, "WORKSPACE_INVALID_PATH", "Workspace path is required")
    }
    let current = root
    for (const segment of segments) {
      current = join(current, segment)
      if (!existsSync(current)) {
        throw new WorkspaceFileError(404, "WORKSPACE_NOT_FOUND", "Workspace path does not exist")
      }
      const stat = lstatSync(current)
      if (stat.isSymbolicLink()) {
        throw new WorkspaceFileError(400, "WORKSPACE_UNSAFE_PATH", "Symbolic links are not followed")
      }
      if (current !== join(root, ...segments)) {
        if (!stat.isDirectory()) {
          throw new WorkspaceFileError(404, "WORKSPACE_NOT_FOUND", "Workspace path does not exist")
        }
      }
    }
    const real = realpathSync(current)
    if (real !== root && !isInside(root, real)) {
      throw new WorkspaceFileError(400, "WORKSPACE_UNSAFE_PATH", "Workspace path escapes the root")
    }
    return { absolute: real, relativePath: segments.join("/") }
  }

  const listTree = (baseAbsolute: string, baseRelative: string, maxDepth: number): Array<WorkspaceFileNode> => {
    const nodes: Array<WorkspaceFileNode> = []
    const queue: Array<{ dir: string; rel: string; depth: number }> = [
      { dir: baseAbsolute, rel: baseRelative, depth: 0 },
    ]
    while (queue.length > 0 && nodes.length < MAX_TREE_ENTRIES) {
      const current = queue.shift()
      if (current === undefined || current.depth >= maxDepth) continue
      const entries = readdirSync(current.dir, { withFileTypes: true })
        .sort((first, second) => first.name.localeCompare(second.name))
      for (const entry of entries) {
        if (nodes.length >= MAX_TREE_ENTRIES) break
        if (entry.isSymbolicLink()) continue
        const childRelative = current.rel.length === 0 ? entry.name : `${current.rel}/${entry.name}`
        const childAbsolute = join(current.dir, entry.name)
        if (entry.isDirectory()) {
          if (SKIP_DIRECTORIES.has(entry.name)) continue
          nodes.push({ path: childRelative, name: entry.name, kind: "directory" })
          queue.push({ dir: childAbsolute, rel: childRelative, depth: current.depth + 1 })
        } else if (entry.isFile()) {
          const stat = lstatSync(childAbsolute)
          nodes.push({ path: childRelative, name: entry.name, kind: "file", size: stat.size })
        }
      }
    }
    return nodes
  }

  const search = (query: string, limit = 50): ReadonlyArray<WorkspaceSearchMatch> => {
    if (typeof query !== "string" || query.trim().length === 0 || query.length > 200) {
      throw new WorkspaceFileError(400, "WORKSPACE_INVALID_QUERY", "Search query must be 1..200 characters")
    }
    if (!Number.isSafeInteger(limit) || limit < 1 || limit > MAX_SEARCH_MATCHES) {
      throw new WorkspaceFileError(400, "WORKSPACE_INVALID_QUERY", `Search limit must be 1..${MAX_SEARCH_MATCHES}`)
    }
    const needle = query.toLowerCase()
    const matches: Array<WorkspaceSearchMatch> = []
    const tree = listTree(root, "", 64)
    let scanned = 0
    for (const node of tree) {
      if (matches.length >= limit || scanned >= MAX_SEARCH_FILES) break
      if (node.kind !== "file") continue
      if (node.name.toLowerCase().includes(needle)) {
        matches.push({ path: node.path, kind: "name" })
        if (matches.length >= limit) break
      }
      if ((node.size ?? 0) > MAX_SEARCH_FILE_BYTES) continue
      scanned += 1
      const absolute = join(root, ...node.path.split("/"))
      let bytes: Buffer
      try {
        const stat = lstatSync(absolute)
        if (!stat.isFile() || stat.isSymbolicLink()) continue
        bytes = readFileSync(absolute)
      } catch {
        continue
      }
      if (bytes.byteLength > MAX_SEARCH_FILE_BYTES || isBinaryBuffer(bytes)) continue
      const lines = bytes.toString("utf8").split(/\r?\n/)
      for (let index = 0; index < lines.length; index += 1) {
        const line = lines[index] ?? ""
        if (line.toLowerCase().includes(needle)) {
          matches.push({
            path: node.path,
            kind: "content",
            line: index + 1,
            preview: line.trim().slice(0, 160),
          })
          break
        }
        if (matches.length >= limit) break
      }
    }
    return matches
  }

  const read = (rawPath: string, startLine?: number, endLine?: number): WorkspaceFilePreview => {
    const resolved = resolveEntry(rawPath, false)
    const stat = lstatSync(resolved.absolute)
    if (!stat.isFile()) {
      throw new WorkspaceFileError(400, "WORKSPACE_NOT_A_FILE", "Workspace path is not a file")
    }
    const ext = extname(resolved.relativePath).toLowerCase()
    const imageMime = IMAGE_MIME[ext]
    const binaryPreview = imageMime !== undefined || ext === ".pdf"
    const byteLimit = binaryPreview ? MAX_IMAGE_BYTES : MAX_PREVIEW_BYTES
    if (binaryPreview && stat.size > MAX_IMAGE_BYTES) {
      throw new WorkspaceFileError(413, "WORKSPACE_TOO_LARGE", "Binary preview exceeds the 2 MiB limit")
    }
    const bytes = Buffer.alloc(Math.min(stat.size, byteLimit))
    const fd = openSync(resolved.absolute, "r")
    try {
      readSync(fd, bytes, 0, bytes.byteLength, 0)
    } finally {
      closeSync(fd)
    }
    const truncatedBySize = stat.size > byteLimit
    if (imageMime !== undefined) {
      return {
        kind: "image",
        path: resolved.relativePath,
        size: stat.size,
        mimeType: imageMime,
        truncated: false,
        dataBase64: bytes.toString("base64"),
      }
    }
    if (ext === ".pdf") {
      return {
        kind: "pdf",
        path: resolved.relativePath,
        size: stat.size,
        mimeType: "application/pdf",
        truncated: false,
        dataBase64: bytes.toString("base64"),
      }
    }
    if (isBinaryBuffer(bytes)) {
      return {
        kind: "binary",
        path: resolved.relativePath,
        size: stat.size,
        mimeType: "application/octet-stream",
        truncated: truncatedBySize,
      }
    }
    const fullText = truncatedBySize ? bytes.toString("utf8") : bytes.toString("utf8")
    const lines = fullText.split(/\r?\n/)
    const totalLines = lines.length
    let from = 1
    let to = totalLines
    let truncated = truncatedBySize
    if (startLine !== undefined || endLine !== undefined) {
      if (startLine !== undefined && (!Number.isSafeInteger(startLine) || startLine < 1)) {
        throw new WorkspaceFileError(400, "WORKSPACE_INVALID_RANGE", "startLine must be a positive integer")
      }
      if (endLine !== undefined && (!Number.isSafeInteger(endLine) || endLine < 1)) {
        throw new WorkspaceFileError(400, "WORKSPACE_INVALID_RANGE", "endLine must be a positive integer")
      }
      from = startLine ?? 1
      to = endLine ?? Math.min(totalLines, from + MAX_LINE_RANGE - 1)
      if (from > to) {
        throw new WorkspaceFileError(400, "WORKSPACE_INVALID_RANGE", "startLine must not exceed endLine")
      }
      if (to - from + 1 > MAX_LINE_RANGE) {
        throw new WorkspaceFileError(413, "WORKSPACE_TOO_LARGE", `Line range exceeds ${MAX_LINE_RANGE} lines`)
      }
      if (from > totalLines && totalLines > 0) {
        throw new WorkspaceFileError(400, "WORKSPACE_INVALID_RANGE", "startLine is beyond the file end")
      }
      to = Math.min(to, totalLines)
      truncated = true
    }
    return {
      kind: "text",
      path: resolved.relativePath,
      size: stat.size,
      language: languageFor(resolved.relativePath),
      content: lines.slice(from - 1, to).join("\n"),
      totalLines,
      startLine: from,
      endLine: to,
      truncated,
    }
  }

  return {
    tree: (path = "", depth = 2) => {
      if (!Number.isSafeInteger(depth) || depth < 1 || depth > MAX_TREE_DEPTH) {
        throw new WorkspaceFileError(400, "WORKSPACE_INVALID_DEPTH", `Tree depth must be 1..${MAX_TREE_DEPTH}`)
      }
      const resolved = resolveEntry(path, true)
      if (!lstatSync(resolved.absolute).isDirectory()) {
        throw new WorkspaceFileError(400, "WORKSPACE_NOT_A_DIRECTORY", "Workspace path is not a directory")
      }
      return listTree(resolved.absolute, resolved.relativePath, depth)
    },
    read,
    search,
  }
}
