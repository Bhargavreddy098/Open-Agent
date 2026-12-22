// Phase 0.2 documentation continuity checks. Runs on Bun or Node >= 18 from the repo root.
//
// 1. Link check: every relative markdown link [text](target) in root *.md, docs/**/*.md, and
//    plugins/**/*.md resolves to an existing file or directory relative to the doc. Images,
//    percent-encoded paths, and #anchor / ?query suffixes are handled. Links inside fenced code
//    blocks and inline code spans are ignored, as are http(s)://, mailto:, other schemes, and
//    pure #anchors.
// 2. Symbol check: every entry in scripts/guardrails/doc-symbols.json names an existing doc, an
//    existing source file, a symbol defined in that source (fn/struct/enum/trait/const/static/
//    type/mod/macro_rules! or a `pub use` re-export), and a symbol the doc still references.
//    Missing files fail closed.
// 3. Stale count check: hardcoded counts removed from the docs must not silently return.
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";

const root = process.cwd();
const errors = [];

// Specific known-stale count phrases removed from docs (kept tiny and literal on purpose).
const staleCountPhrases = [
  "97 `#[test]` functions",
  "34,398 lines",
  "41 `.rs` files",
  "reports 13 files",
];
// Files outside this tranche's ownership that still carry stale counts. This list only shrinks:
// an entry with no remaining stale phrase is an error. Owned docs (AGENTS.md, ARCHITECTURE.md,
// docs/development/guardrails-and-testing.md) and everything else under docs/ fail immediately.
const pendingCountCleanup = new Set(["README.md", "FEATURES.md"]);

const skipDir = (name) =>
  name === "target" ||
  name === "node_modules" ||
  name === ".git" ||
  name.startsWith(".audit-");

const walkMarkdown = (dir, acc) => {
  if (!existsSync(dir)) return;
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) {
      if (!skipDir(entry.name)) walkMarkdown(full, acc);
    } else if (entry.isFile() && entry.name.endsWith(".md")) {
      acc.push(relative(root, full).replace(/\\/g, "/"));
    }
  }
};

const docFiles = [];
for (const entry of readdirSync(root, { withFileTypes: true })) {
  if (entry.isFile() && entry.name.endsWith(".md")) docFiles.push(entry.name);
}
walkMarkdown(join(root, "docs"), docFiles);
walkMarkdown(join(root, "plugins"), docFiles);
docFiles.sort();

const docTexts = new Map();
const docCache = (rel) => {
  if (!docTexts.has(rel)) docTexts.set(rel, readFileSync(join(root, rel), "utf8"));
  return docTexts.get(rel);
};

// --- 1. Link check -------------------------------------------------------------------------
let linkCount = 0;
const linkPattern = /!?\[[^\]]*\]\(([^)]+)\)/g;
const fencePattern = /^\s{0,3}(`{3,}|~{3,})(.*)$/;

for (const rel of docFiles) {
  const lines = docCache(rel).split(/\r?\n/);
  const docDir = dirname(join(root, rel));
  let fenceChar = null;
  let fenceLen = 0;
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    const fenceMatch = fencePattern.exec(line);
    if (fenceMatch) {
      const marker = fenceMatch[1];
      if (!fenceChar) {
        fenceChar = marker[0];
        fenceLen = marker.length;
        continue;
      }
      if (marker[0] === fenceChar && marker.length >= fenceLen && fenceMatch[2].trim() === "") {
        fenceChar = null;
        fenceLen = 0;
        continue;
      }
    }
    if (fenceChar) continue;

    const outsideCode = line.replace(/`[^`]*`/g, "");
    linkPattern.lastIndex = 0;
    let match;
    while ((match = linkPattern.exec(outsideCode)) !== null) {
      let target = match[1].trim();
      if (target.startsWith("<") && target.endsWith(">")) target = target.slice(1, -1).trim();
      else target = target.split(/\s+/)[0];
      if (!target) continue;
      if (/^[a-z][a-z0-9+.-]*:/i.test(target)) continue; // scheme: http, https, mailto, ...
      if (target.startsWith("#")) continue; // pure anchor

      const pathPart = target.split("#")[0].split("?")[0];
      if (!pathPart) continue;

      let decoded = pathPart;
      try {
        decoded = decodeURIComponent(pathPart);
      } catch {
        // Keep the raw path; it will fail resolution if malformed.
      }
      linkCount++;

      const resolved = decoded.startsWith("/")
        ? resolve(root, decoded.replace(/^\/+/, ""))
        : resolve(docDir, decoded);
      if (!existsSync(resolved)) {
        errors.push(
          `${rel}:${i + 1}: broken link "${target}" does not resolve to a file or directory (${resolved})`,
        );
      }
    }
  }
}

// --- 2. Symbol table check -----------------------------------------------------------------
const symbolsFile = join(root, "scripts", "guardrails", "doc-symbols.json");
let symbolEntries = [];
if (!existsSync(symbolsFile)) {
  errors.push('scripts/guardrails/doc-symbols.json is missing (fail closed).');
} else {
  let parsed;
  try {
    parsed = JSON.parse(readFileSync(symbolsFile, "utf8"));
  } catch (err) {
    errors.push(`scripts/guardrails/doc-symbols.json is not valid JSON: ${err.message}`);
  }
  if (parsed !== undefined && !Array.isArray(parsed)) {
    errors.push("scripts/guardrails/doc-symbols.json must be a JSON array of entries.");
  } else if (Array.isArray(parsed)) {
    symbolEntries = parsed;
  }
}

const escapeRegExp = (value) => value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
const seenEntries = new Set();
const sourceTexts = new Map();
const readSource = (rel) => {
  if (!sourceTexts.has(rel)) sourceTexts.set(rel, readFileSync(join(root, rel), "utf8"));
  return sourceTexts.get(rel);
};

for (let index = 0; index < symbolEntries.length; index++) {
  const entry = symbolEntries[index];
  const label = `doc-symbols.json[${index}]`;
  if (
    !entry ||
    typeof entry.doc !== "string" ||
    typeof entry.symbol !== "string" ||
    typeof entry.source !== "string" ||
    !entry.doc ||
    !entry.symbol ||
    !entry.source
  ) {
    errors.push(`${label}: entry must have non-empty string fields doc, symbol, source.`);
    continue;
  }
  const { doc, symbol, source } = entry;
  const key = `${doc}\u0000${symbol}`;
  if (seenEntries.has(key)) {
    errors.push(`${label}: duplicate entry for symbol "${symbol}" in "${doc}".`);
  }
  seenEntries.add(key);

  const docPath = join(root, doc);
  const sourcePath = join(root, source);
  if (!existsSync(docPath)) {
    errors.push(`${label}: doc "${doc}" does not exist.`);
  }
  if (!existsSync(sourcePath)) {
    errors.push(`${label}: source "${source}" does not exist (fail closed for symbol "${symbol}").`);
    continue;
  }

  const escaped = escapeRegExp(symbol);
  const defPattern = new RegExp(
    `\\b(?:fn|struct|enum|trait|const|static|type|mod|macro_rules!)\\s+${escaped}\\b`,
  );
  const reexportPattern = new RegExp(`\\bpub\\s+use\\b[^;]*\\b${escaped}\\b`);
  const sourceText = readSource(source);
  if (!defPattern.test(sourceText) && !reexportPattern.test(sourceText)) {
    errors.push(
      `${label}: symbol "${symbol}" is not defined in "${source}" (asserted by "${doc}").`,
    );
  }
  if (existsSync(docPath) && !new RegExp(`\\b${escaped}\\b`).test(docCache(doc))) {
    errors.push(`${label}: doc "${doc}" no longer references symbol "${symbol}"; update or remove the entry.`);
  }
}

// --- 3. Stale hardcoded counts -------------------------------------------------------------
const pendingHits = new Map([...pendingCountCleanup].map((file) => [file, 0]));
for (const rel of docFiles) {
  const raw = docCache(rel);
  for (const phrase of staleCountPhrases) {
    const pattern = new RegExp(`(?<![0-9A-Za-z])${escapeRegExp(phrase)}`);
    const match = pattern.exec(raw);
    if (!match) continue;
    if (pendingCountCleanup.has(rel)) {
      pendingHits.set(rel, pendingHits.get(rel) + 1);
      continue;
    }
    const line = raw.slice(0, match.index).split(/\r?\n/).length;
    errors.push(`${rel}:${line}: stale hardcoded count phrase "${phrase}" must not return.`);
  }
}
for (const [file, hits] of pendingHits) {
  if (hits === 0) {
    errors.push(
      `${file}: listed in pendingCountCleanup but carries no stale count phrase; remove it from the list.`,
    );
  }
}

// --- Report --------------------------------------------------------------------------------
if (errors.length > 0) {
  for (const err of errors) console.error(`ERROR: ${err}`);
  process.exit(1);
}
console.log(
  `Checked ${docFiles.length} markdown files (${linkCount} relative links, ${symbolEntries.length} symbol entries): links resolve, symbols defined, no stale counts.`,
);
