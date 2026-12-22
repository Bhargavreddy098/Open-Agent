---
name: refactoring-guide
description: >
  Safely restructure code for clarity, cohesion, and reuse while preserving
  external behavior, public contracts, and test coverage.
license: MIT
metadata:
  category: refactoring
  pack: openagent-core
---
# Refactoring Guide

1. Confirm baseline tests pass before moving or rewriting code.
2. Extract cohesive modules when a file or function mixes unrelated responsibilities.
3. Collapse duplicate branches into one typed helper or registry rather than adding wrappers.
4. Keep public signatures backward compatible unless callers are migrated in the same wave.
5. Re-run tests, type checks, and lints after every structural step.
