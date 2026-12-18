//! Pure unified-diff parser with side-by-side rows for the Changes panel.

export type DiffLineKind = "context" | "add" | "remove"

export interface DiffLine {
  readonly kind: DiffLineKind
  readonly oldLine: number | null
  readonly newLine: number | null
  readonly text: string
}

export interface DiffSideBySideRow {
  readonly kind: DiffLineKind | "change"
  readonly left: { readonly line: number; readonly text: string } | null
  readonly right: { readonly line: number; readonly text: string } | null
}

export interface DiffHunk {
  readonly header: string
  readonly oldStart: number
  readonly oldCount: number
  readonly newStart: number
  readonly newCount: number
  readonly lines: ReadonlyArray<DiffLine>
  readonly sideBySide: ReadonlyArray<DiffSideBySideRow>
}

export interface ParsedFileDiff {
  readonly oldPath: string
  readonly newPath: string
  readonly binary: boolean
  readonly additions: number
  readonly deletions: number
  readonly hunks: ReadonlyArray<DiffHunk>
}

const HUNK_HEADER = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@(.*)$/

const parsePathHeader = (line: string, prefix: string): string => {
  const raw = line.slice(prefix.length).split("\t")[0] ?? ""
  if (raw === "/dev/null") return raw
  return raw.replace(/^[ab]\//, "")
}

const buildSideBySide = (lines: ReadonlyArray<DiffLine>): Array<DiffSideBySideRow> => {
  const rows: Array<DiffSideBySideRow> = []
  let index = 0
  while (index < lines.length) {
    const line = lines[index]
    if (line === undefined) break
    if (line.kind === "context") {
      rows.push({
        kind: "context",
        left: line.oldLine === null ? null : { line: line.oldLine, text: line.text },
        right: line.newLine === null ? null : { line: line.newLine, text: line.text },
      })
      index += 1
      continue
    }
    if (line.kind === "remove") {
      const removed: Array<DiffLine> = []
      while (index < lines.length && lines[index]?.kind === "remove") {
        const entry = lines[index]
        if (entry !== undefined) removed.push(entry)
        index += 1
      }
      const added: Array<DiffLine> = []
      while (index < lines.length && lines[index]?.kind === "add") {
        const entry = lines[index]
        if (entry !== undefined) added.push(entry)
        index += 1
      }
      const count = Math.max(removed.length, added.length)
      for (let offset = 0; offset < count; offset += 1) {
        const left = removed[offset]
        const right = added[offset]
        let rowKind: "change" | "remove" | "add" = "change"
        if (left !== undefined && right === undefined) rowKind = "remove"
        else if (left === undefined) rowKind = "add"
        rows.push({
          kind: rowKind,
          left: left === undefined ? null : { line: left.oldLine ?? 0, text: left.text },
          right: right === undefined ? null : { line: right.newLine ?? 0, text: right.text },
        })
      }
      continue
    }
    rows.push({
      kind: "add",
      left: null,
      right: { line: line.newLine ?? 0, text: line.text },
    })
    index += 1
  }
  return rows
}

export const parseUnifiedDiff = (raw: string): ReadonlyArray<ParsedFileDiff> => {
  const lines = raw.replace(/\r\n/g, "\n").split("\n")
  const files: Array<ParsedFileDiff> = []
  let current: {
    oldPath: string
    newPath: string
    binary: boolean
    additions: number
    deletions: number
    hunks: Array<DiffHunk>
  } | null = null
  let hunk: {
    header: string
    oldStart: number
    oldCount: number
    newStart: number
    newCount: number
    lines: Array<DiffLine>
  } | null = null
  let oldLine = 0
  let newLine = 0

  const flushHunk = (): void => {
    if (current === null || hunk === null) return
    current.hunks.push({
      header: hunk.header,
      oldStart: hunk.oldStart,
      oldCount: hunk.oldCount,
      newStart: hunk.newStart,
      newCount: hunk.newCount,
      lines: hunk.lines,
      sideBySide: buildSideBySide(hunk.lines),
    })
    hunk = null
  }

  const flushFile = (): void => {
    flushHunk()
    if (current === null) return
    const changedPath = current.newPath === "/dev/null" ? current.oldPath : current.newPath
    files.push({
      oldPath: current.oldPath === "/dev/null" ? changedPath : current.oldPath,
      newPath: changedPath,
      binary: current.binary,
      additions: current.additions,
      deletions: current.deletions,
      hunks: current.hunks,
    })
    current = null
  }

  for (const line of lines) {
    if (line.startsWith("diff --git ")) {
      flushFile()
      const parts = line.split(" ")
      current = {
        oldPath: (parts[2] ?? "").replace(/^a\//, ""),
        newPath: (parts[3] ?? "").replace(/^b\//, ""),
        binary: false,
        additions: 0,
        deletions: 0,
        hunks: [],
      }
      hunk = null
      continue
    }
    if (current === null) continue
    if (line.startsWith("--- ")) {
      current.oldPath = parsePathHeader(line, "--- ")
      continue
    }
    if (line.startsWith("+++ ")) {
      current.newPath = parsePathHeader(line, "+++ ")
      continue
    }
    if (line.startsWith("Binary files ")) {
      current.binary = true
      continue
    }
    if (line.startsWith("@@ ")) {
      flushHunk()
      const match = HUNK_HEADER.exec(line)
      if (match === null) continue
      const oldStart = Number(match[1])
      const oldCount = match[2] === undefined ? 1 : Number(match[2])
      const newStart = Number(match[3])
      const newCount = match[4] === undefined ? 1 : Number(match[4])
      hunk = { header: line, oldStart, oldCount, newStart, newCount, lines: [] }
      oldLine = oldStart
      newLine = newStart
      continue
    }
    if (hunk === null) continue
    if (line.startsWith("+")) {
      if (current !== null) current.additions += 1
      hunk.lines.push({ kind: "add", oldLine: null, newLine, text: line.slice(1) })
      newLine += 1
      continue
    }
    if (line.startsWith("-")) {
      if (current !== null) current.deletions += 1
      hunk.lines.push({ kind: "remove", oldLine, newLine: null, text: line.slice(1) })
      oldLine += 1
      continue
    }
    if (line.startsWith(" ")) {
      hunk.lines.push({ kind: "context", oldLine, newLine, text: line.slice(1) })
      oldLine += 1
      newLine += 1
      continue
    }
    if (line.startsWith("\\ No newline")) {
      continue
    }
  }
  flushFile()
  return files
}
