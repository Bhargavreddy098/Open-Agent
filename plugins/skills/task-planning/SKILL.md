---
name: task-planning
description: >
  Break complex requests into minimal, dependency-ordered vertical slices with
  explicit verification gates and risk checks before editing code.
license: MIT
metadata:
  category: planning
  pack: openagent-core
---
# Task Planning

1. Restate the goal and identify the smallest change that satisfies it.
2. Inspect affected files first and list existing helpers to reuse.
3. Define core data structures and boundaries before writing logic.
4. Sequence work into small verifiable phases where each slice ends with passing tests, lints, and a concrete live check.
5. Flag irreversible operations, security boundaries, and unresolved product decisions upfront.
