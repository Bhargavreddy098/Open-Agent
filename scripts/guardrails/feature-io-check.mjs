// Phase 0.7 guardrail: bans new direct I/O, process spawning, and network clients in feature
// crates. Runs on Bun or Node >= 18 from the repo root.
//
// scripts/guardrails/feature-io-grandfather.json records the exact current usage counts:
//   { "<repo-relative file>": { "<pattern>": <count> } }
// Rules:
//   - A file not in the list with any hit is an error.
//   - A file whose count for a pattern exceeds the recorded count is an error (new usage).
//   - A file whose count for a pattern is below the recorded count is an error (lower or remove
//     the entry in the same change; the list only shrinks).
//   - A recorded pattern with count 0, an unknown pattern, an empty file entry, or an entry for
//     a missing file or a file with no hits is an error.
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";

const root = process.cwd();
const errors = [];

const patterns = [
  "std::fs",
  "std::process",
  "Command::new",
  "std::net",
  "TcpStream",
  "UdpSocket",
  "reqwest::",
  "hyper::",
  "ureq::",
];
const knownPatterns = new Set(patterns);

const countOccurrences = (text, needle) => {
  let count = 0;
  let from = 0;
  for (;;) {
    const at = text.indexOf(needle, from);
    if (at === -1) return count;
    count++;
    from = at + needle.length;
  }
};

const featureFiles = [];
const walk = (dir) => {
  if (!existsSync(dir)) return;
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) {
      if (entry.name === "target" || entry.name === "node_modules") continue;
      walk(full);
    } else if (entry.isFile() && entry.name.endsWith(".rs")) {
      featureFiles.push(relative(root, full).replace(/\\/g, "/"));
    }
  }
};
walk(join(root, "features"));
featureFiles.sort();

const current = new Map();
for (const rel of featureFiles) {
  const text = readFileSync(join(root, rel), "utf8");
  const hits = {};
  for (const pattern of patterns) {
    const count = countOccurrences(text, pattern);
    if (count > 0) hits[pattern] = count;
  }
  if (Object.keys(hits).length > 0) current.set(rel, hits);
}

const grandfatherPath = join(root, "scripts", "guardrails", "feature-io-grandfather.json");
let grandfather = {};
if (!existsSync(grandfatherPath)) {
  errors.push("scripts/guardrails/feature-io-grandfather.json is missing (fail closed).");
} else {
  try {
    const parsed = JSON.parse(readFileSync(grandfatherPath, "utf8"));
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
      errors.push("feature-io-grandfather.json must be an object keyed by repo-relative file.");
    } else {
      grandfather = parsed;
    }
  } catch (err) {
    errors.push(`feature-io-grandfather.json is not valid JSON: ${err.message}`);
  }
}

let recordedTotal = 0;

for (const [file, recorded] of Object.entries(grandfather)) {
  if (!recorded || typeof recorded !== "object" || Array.isArray(recorded)) {
    errors.push(`feature-io-grandfather.json: "${file}" must map patterns to counts.`);
    continue;
  }
  const filePath = join(root, file);
  if (!existsSync(filePath)) {
    errors.push(
      `feature-io-grandfather.json: "${file}" no longer exists; remove the entry.`,
    );
    continue;
  }
  if (!file.startsWith("features/")) {
    errors.push(`feature-io-grandfather.json: "${file}" is not under features/; remove the entry.`);
  }
  const keys = Object.keys(recorded);
  if (keys.length === 0) {
    errors.push(`feature-io-grandfather.json: "${file}" has no patterns; remove the entry.`);
    continue;
  }
  const hits = current.get(file) || {};
  if (Object.keys(hits).length === 0) {
    errors.push(
      `feature-io-grandfather.json: "${file}" has no direct I/O hits; remove the entry.`,
    );
    continue;
  }
  for (const [pattern, rawCount] of Object.entries(recorded)) {
    if (!knownPatterns.has(pattern)) {
      errors.push(`feature-io-grandfather.json: "${file}" lists unknown pattern "${pattern}".`);
      continue;
    }
    if (!Number.isInteger(rawCount) || rawCount <= 0) {
      errors.push(
        `feature-io-grandfather.json: "${file}" pattern "${pattern}" must have a positive integer count; remove zero counts.`,
      );
      continue;
    }
    const actual = hits[pattern] || 0;
    if (actual > rawCount) {
      errors.push(
        `new usage in feature crate: ${file} has ${actual} "${pattern}" occurrence(s), grandfathered ${rawCount}. Route it through openagent-runtime instead.`,
      );
    } else if (actual < rawCount) {
      errors.push(
        `${file}: "${pattern}" count dropped from ${rawCount} to ${actual}; lower or remove the entry in feature-io-grandfather.json.`,
      );
    } else {
      recordedTotal += rawCount;
    }
  }
  for (const [pattern, actual] of Object.entries(hits)) {
    if (!(pattern in recorded)) {
      errors.push(
        `new usage in feature crate: ${file} has ${actual} "${pattern}" occurrence(s) that are not grandfathered.`,
      );
    }
  }
}

for (const [file, hits] of current) {
  if (!(file in grandfather)) {
    const summary = Object.entries(hits)
      .map(([pattern, count]) => `${pattern} x${count}`)
      .join(", ");
    errors.push(`new usage in feature crate: ${file} has ${summary}, not grandfathered.`);
  }
}

if (errors.length > 0) {
  for (const err of errors) console.error(`ERROR: ${err}`);
  process.exit(1);
}
console.log(
  `Checked ${featureFiles.length} feature .rs files: ${current.size} grandfathered file(s), ${recordedTotal} recorded direct I/O usage(s), no new usage.`,
);
