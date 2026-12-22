---
name: codebase-exploration
description: >
  Rapidly map repository architecture, entry points, module boundaries, and
  call graphs before making edits. Use when onboarding to an unfamiliar repo
  or scoping a multi-file change.
license: MIT
metadata:
  category: exploration
  pack: openagent-core
---
# Codebase Exploration

1. Start from top-level manifests and docs (`README.md`, `AGENTS.md`, `ARCHITECTURE.md`, `Cargo.toml`, `package.json`).
2. List directory structure with bounded depth and locate build, test, and lint scripts.
3. Trace entry points, core domain types, and persistence boundaries using targeted `rg` searches instead of dumping whole files.
4. Record verified facts with file paths and line numbers; separate confirmed behavior from assumptions.
5. Summarize architecture, key invariants, extension points, and risks before proposing changes.
