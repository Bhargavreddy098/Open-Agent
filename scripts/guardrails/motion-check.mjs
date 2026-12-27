// Motion guardrail: feature and app crates must animate through openagent-theme's
// motion API, never by naming a GPUI animation primitive or a spring config.
// Runs on Bun or Node >= 18 from the repo root.
//
// scripts/guardrails/motion-grandfather.json records current usage counts:
//   { "<repo-relative file>": <count> }
// Rules:
//   - A file not in the list with any hit is an error.
//   - A count above the recorded one is an error (new raw animation).
//   - A count below the recorded one is an error (lower or remove the entry).
//   - An entry for a missing file, a zero count, or a file with no hits is an error.
//
// The design system crate is exempt: it owns the motion API.
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";

const root = process.cwd();
const errors = [];

const banned = [
  "with_animation(",
  "Animation::new(",
  "SpringConfig::new(",
  "with_easing(",
  "repeat_synced(",
  "pulsating_between(",
  "ease_in_out(",
];

const scanFiles = [];
const walk = (dir) => {
  if (!existsSync(dir)) return;
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) {
      if (entry.name === "target" || entry.name === "node_modules") continue;
      walk(full);
    } else if (entry.isFile() && entry.name.endsWith(".rs")) {
      scanFiles.push(relative(root, full).replace(/\\/g, "/"));
    }
  }
};
walk(join(root, "features"));
walk(join(root, "apps"));
scanFiles.sort();

const countHits = (text) => {
  let total = 0;
  for (const needle of banned) {
    let from = 0;
    for (;;) {
      const at = text.indexOf(needle, from);
      if (at === -1) break;
      total += 1;
      from = at + needle.length;
    }
  }
  return total;
};

const current = new Map();
for (const rel of scanFiles) {
  const text = readFileSync(join(root, rel), "utf8");
  const count = countHits(text);
  if (count > 0) current.set(rel, count);
}

const grandfatherPath = join(root, "scripts/guardrails/motion-grandfather.json");
const recorded = existsSync(grandfatherPath)
  ? JSON.parse(readFileSync(grandfatherPath, "utf8"))
  : {};

for (const [rel, count] of current) {
  const allowed = recorded[rel];
  if (allowed === undefined) {
    errors.push(`${rel}: ${count} raw animation call(s). Use the openagent-theme motion API.`);
  } else if (count > allowed) {
    errors.push(`${rel}: ${count} raw animation calls, recorded ${allowed}.`);
  } else if (count < allowed) {
    errors.push(`${rel}: ${count} raw animation calls, recorded ${allowed}. Lower the entry.`);
  }
}

for (const [rel, allowed] of Object.entries(recorded)) {
  if (!allowed || allowed <= 0) {
    errors.push(`${rel}: grandfather entry must record a positive count.`);
    continue;
  }
  if (!current.has(rel)) {
    if (!existsSync(join(root, rel))) {
      errors.push(`${rel}: grandfather entry for a missing file.`);
    } else {
      errors.push(`${rel}: grandfather entry recorded ${allowed} but the file has none. Remove it.`);
    }
  }
}

const remaining = [...current.values()].reduce((sum, count) => sum + count, 0);

for (const error of errors) console.error(error);

if (errors.length > 0) {
  console.error(`motion-check failed with ${errors.length} error(s).`);
  process.exit(1);
}

console.log(
  `Checked ${scanFiles.length} feature and app files: ${remaining} raw animation call(s), all grandfathered.`,
);
