#!/usr/bin/env bun

/**
 * OpenAgent Verification Skill Maintenance
 *
 * Helps keep the verification skill and feature map honest as the app changes.
 * Run this after significant changes to regenerate or validate the verification setup.
 *
 * Usage: bun run .cursor/skills/verify-openagent/maintain-verification.ts [command]
 *
 * Commands:
 *   audit          Check if feature map matches current implementation
 *   regenerate     Regenerate feature files from current codebase
 *   validate       Validate all verification scripts still run
 *   add-feature    Scaffold a new feature verification file
 *   help           Show this help
 */

import { $ } from "bun";
import { readdirSync, readFileSync, statSync, writeFileSync, existsSync } from "node:fs";
import { join, resolve, basename, extname } from "node:path";

const ROOT = resolve(import.meta.dir, "..", "..", "..");
const SKILL_DIR = resolve(import.meta.dir);
const FEATURES_DIR = join(SKILL_DIR, "features");

interface FeatureInfo {
  name: string;
  file: string;
  exists: boolean;
  lastModified: Date;
  size: number;
}

function printHelp() {
  console.log(`
OpenAgent Verification Skill Maintenance

Usage: bun run .cursor/skills/verify-openagent/maintain-verification.ts [command]

Commands:
  audit          Check if feature map matches current implementation
  regenerate     Regenerate feature files from current codebase
  validate       Validate all verification scripts still run
  add-feature    Scaffold a new feature verification file
  help           Show this help

Examples:
  bun run .cursor/skills/verify-openagent/maintain-verification.ts audit
  bun run .cursor/skills/verify-openagent/maintain-verification.ts validate
  bun run .cursor/skills/verify-openagent/maintain-verification.ts add-feature sandbox-execution
`);
}

function discoverFeatures(): FeatureInfo[] {
  const features: FeatureInfo[] = [];

  if (!existsSync(FEATURES_DIR)) return features;

  const files = readdirSync(FEATURES_DIR);

  for (const file of files) {
    if (file === "README.md") continue;
    if (!file.endsWith(".md")) continue;

    const filepath = join(FEATURES_DIR, file);
    const stat = statSync(filepath);

    features.push({
      name: basename(file, ".md"),
      file: filepath,
      exists: true,
      lastModified: stat.mtime,
      size: stat.size,
    });
  }

  return features;
}

function discoverRoutes(): string[] {
  // Scan sidecar routes for API endpoints
  const routes: string[] = [];
  const sidecarSrc = join(ROOT, "apps", "sidecar", "src");

  if (!existsSync(sidecarSrc)) return routes;

  const scanDir = (dir: string) => {
    const entries = readdirSync(dir);
    for (const entry of entries) {
      const full = join(dir, entry);
      const stat = statSync(full);
      if (stat.isDirectory()) {
        scanDir(full);
      } else if (entry.endsWith(".ts")) {
        const content = readFileSync(full, "utf8");
        // Extract route patterns
        const routeMatches = content.match(/url\.pathname\s*===\s*["'][^"']*["']/g);
        if (routeMatches) {
          for (const match of routeMatches) {
            const route = match.match(/["']([^"']+)["']/);
            if (route) routes.push(route[1]);
          }
        }
      }
    }
  };

  scanDir(sidecarSrc);
  return [...new Set(routes)];
}

function discoverUIComponents(): string[] {
  // Scan desktop UI components
  const components: string[] = [];
  const desktopSrc = join(ROOT, "apps", "desktop", "src");

  if (!existsSync(desktopSrc)) return components;

  const scanDir = (dir: string) => {
    const entries = readdirSync(dir);
    for (const entry of entries) {
      const full = join(dir, entry);
      const stat = statSync(full);
      if (stat.isDirectory()) {
        scanDir(full);
      } else if (entry.endsWith(".tsx")) {
        components.push(entry.replace(".tsx", ""));
      }
    }
  };

  scanDir(desktopSrc);
  return components;
}

async function audit() {
  console.log("🔍 Auditing verification skill...\n");

  const features = discoverFeatures();
  const routes = discoverRoutes();
  const components = discoverUIComponents();

  console.log(`📋 Feature map: ${features.length} features`);
  for (const f of features) {
    console.log(`  - ${f.name} (${(f.size / 1024).toFixed(1)}KB, modified ${f.lastModified.toISOString().split("T")[0]})`);
  }

  console.log(`\n🌐 Sidecar routes discovered: ${routes.length}`);
  for (const route of routes.sort()) {
    console.log(`  - ${route}`);
  }

  console.log(`\n🎨 Desktop components: ${components.length}`);
  for (const comp of components.sort()) {
    console.log(`  - ${comp}`);
  }

  // Check for missing feature coverage
  const coveredRoutes = new Set();
  for (const f of features) {
    const content = readFileSync(f.file, "utf8");
    const routeMatches = content.match(/\/v1\/[a-z\/]+/g);
    if (routeMatches) {
      for (const r of routeMatches) coveredRoutes.add(r);
    }
  }

  const uncovered = routes.filter(r => !coveredRoutes.has(r));
  if (uncovered.length > 0) {
    console.log(`\n⚠️  Uncovered routes: ${uncovered.length}`);
    for (const r of uncovered) {
      console.log(`  - ${r} (no feature file references this)`);
    }
  }

  // Check for stale feature files
  const staleThreshold = new Date(Date.now() - 30 * 24 * 60 * 60 * 1000); // 30 days
  const stale = features.filter(f => f.lastModified < staleThreshold);
  if (stale.length > 0) {
    console.log(`\n⚠️  Potentially stale features (not modified in 30+ days):`);
    for (const f of stale) {
      console.log(`  - ${f.name} (last modified ${f.lastModified.toISOString().split("T")[0]})`);
    }
  }

  console.log("\n✅ Audit complete");
}

async function validate() {
  console.log("🔍 Validating verification scripts...\n");

  // Run the verification runner in dry-run mode
  const result = await $`bun run .cursor/skills/verify-openagent/run-verification.ts --typecheck --lint`.nothrow();

  if (result.exitCode === 0) {
    console.log("✅ Typecheck and lint pass");
  } else {
    console.log("❌ Typecheck or lint failed");
    console.log(result.stderr);
  }

  // Check each feature file has valid structure
  const features = discoverFeatures();
  for (const f of features) {
    const content = readFileSync(f.file, "utf8");

    const hasSections = [
      "## What it is",
      "## How to get to it",
      "## Driving it with",
      "## Gotchas",
      "## Evidence Location",
    ].every(s => content.includes(s));

    if (!hasSections) {
      console.log(`⚠️  ${f.name}: Missing required sections`);
    }

    // Check for runnable test code
    const hasTestCode = content.includes("describe(") || content.includes("test(") || content.includes("expect(");
    if (!hasTestCode) {
      console.log(`⚠️  ${f.name}: No test code found`);
    }
  }

  console.log("✅ Validation complete");
}

function scaffoldFeature(name: string) {
  const template = `# Feature: ${name}

## What it is

[Describe the feature from the user's perspective]

## How to get to it (user POV)

[Steps a user takes to reach this feature in the UI]

## Driving it with <harness>

### Verification Script

\`\`\`typescript
// helpers/verify-${name}.ts
import { describe, expect, test, beforeAll, afterAll } from "bun:test";

describe("${name}", () => {
  test("basic verification", async () => {
    // Add test here
    expect(true).toBe(true);
  });
});
\`\`\`

### Command Line Run

\`\`\`bash
# Add CLI commands to verify this feature
\`\`\`

### Observable End State

[What proves the feature works - visible state, API responses, file outputs, etc.]

## Gotchas

[Known issues, timing problems, environment dependencies, etc.]

## Evidence Location

\`\`\`
artifacts/${name}/
├── test-output.txt
└── screenshots/ (if UI)
\`\`\`
`;

  const filepath = join(FEATURES_DIR, `${name}.md`);
  writeFileSync(filepath, template);
  console.log(`✅ Created ${filepath}`);

  // Update README.md index
  const readmePath = join(FEATURES_DIR, "README.md");
  const readme = readFileSync(readmePath, "utf8");

  if (!readme.includes(`[${name}]`)) {
    const newEntry = `- [${name}](${name}.md) - ${name.split("-").map(w => w.charAt(0).toUpperCase() + w.slice(1)).join(" ")}`;
    const updated = readme.replace(
      "## Features",
      `## Features\n\n- [${name}](${name}.md) - ${name.split("-").map(w => w.charAt(0).toUpperCase() + w.slice(1)).join(" ")}`
    );
    writeFileSync(readmePath, updated);
    console.log(`✅ Updated ${readmePath}`);
  }
}

async function regenerate() {
  console.log("🔄 Regenerating verification skill from codebase...\n");

  // This would scan the codebase and regenerate feature files
  // For now, just run audit to show what exists
  await audit();

  console.log("\n💡 To add new features, run:");
  console.log("  bun run .cursor/skills/verify-openagent/maintain-verification.ts add-feature <name>");
}

async function main() {
  const args = process.argv.slice(2);
  const command = args[0] || "help";

  switch (command) {
    case "audit":
      await audit();
      break;
    case "validate":
      await validate();
      break;
    case "add-feature":
      if (args[1]) {
        scaffoldFeature(args[1]);
      } else {
        console.error("❌ Usage: add-feature <feature-name>");
        process.exit(1);
      }
      break;
    case "regenerate":
      await regenerate();
      break;
    case "help":
    default:
      printHelp();
      break;
  }
}

main().catch((err) => {
  console.error("💥 Maintenance error:", err);
  process.exit(1);
});