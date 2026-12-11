# Contract: Ownership Registry

**Feature**: `010-architecture-boundaries` | **Version**: 1 | **Canonical data**: `docs/architecture/ownership.json`

Every responsibility and state category has exactly one authoritative owner. This contract makes that statement machine-checkable.

---

## 1. Document Shape

```json
{
  "schemaVersion": 1,
  "categories": [
    {
      "id": "agent-run-lifecycle",
      "displayName": "Agent run lifecycle, abort scope, terminal status, budgets",
      "ownerModule": "apps/sidecar/src/agent-runtime.ts",
      "ownerSymbol": "AgentRunManager",
      "ownerLayer": "sidecar",
      "persistence": "memory",
      "consumerContract": "SSE run-start / turn-start / tool-result / turn-finish / run-finish; POST /v1/agent/runs/:id/cancel",
      "status": "implemented",
      "evidence": [
        "apps/sidecar/src/agent-runtime.ts",
        "apps/sidecar/test/agent.test.ts"
      ]
    }
  ],
  "requiredCategoryIds": [
    "provider-abstractions",
    "agent-run-lifecycle",
    "harness-orchestration",
    "tool-registration",
    "tool-dispatch",
    "permission-decisions",
    "sandbox-execution",
    "workspace-runtime",
    "session-lifecycle",
    "checkpoint-coordination",
    "provider-records",
    "model-discovery-cache",
    "plugin-registry",
    "secrets",
    "http-sse-transport",
    "sidecar-supervision",
    "desktop-presentation-state",
    "desktop-native-authority"
  ]
}
```

`categories` is an **array**, not an object: duplicate keys in a JSON object are silently collapsed by parsers, which would defeat the duplicate-owner check.

---

## 2. Field Rules

| Field | Required | Rule |
|---|---|---|
| `id` | yes | `^[a-z][a-z0-9-]{2,63}$`; unique across the array |
| `displayName` | yes | 1-120 characters |
| `ownerModule` | yes | Repo-relative, normalized with `/`; must exist on disk |
| `ownerSymbol` | yes | Non-empty; the exported symbol must appear in `ownerModule` (textual export check) |
| `ownerLayer` | yes | One of `ai`, `sidecar`, `presentation`, `native-shell`; must equal the layer of `ownerModule` |
| `persistence` | yes | `none`, `memory`, `sidecar-json`, `os-keychain`, or `future:<name>` |
| `consumerContract` | yes | Non-empty; names the route, event, IPC command, or props boundary |
| `status` | yes | `implemented`, `partial`, `missing`, `deferred` |
| `evidence` | when `implemented`/`partial` | At least one existing repo path |
| `deferred` | when `missing`/`deferred` | `{ reason, accountableOwner, reviewTrigger, targetFoundation }`, all non-empty |

`persistence: "future:*"` is allowed only when `status` is `missing` or `deferred`. A non-deferred category may not claim a persistence location that does not exist.

---

## 3. Uniqueness and Completeness Invariants

1. **Exactly once**: every ID in `requiredCategoryIds` appears exactly once in `categories`; every category ID appears in `requiredCategoryIds` (no unlisted categories).
2. **One owner per state category**: no two categories may share the same non-`none`, non-`memory` persistence path or the same `ownerModule` + `ownerSymbol` pair. `memory` is allowed to repeat only for distinct state slices, and the check reports the pair for review.
3. **Owner exists**: `ownerModule` resolves inside the repository and inside `ownerLayer`.
4. **Layer agreement**: `ownerLayer` equals the layer mapping in `docs/architecture/layers.json`.
5. **Deferred obligations complete**: `reason`, `accountableOwner`, `reviewTrigger`, and `targetFoundation` are non-empty; a deferred entry with a missing trigger fails.
6. **Evidence exists**: each `evidence` path exists. A missing evidence path is a failure, not a warning.
7. **No implementation claims for absent code**: `status: "implemented"` with a `future:*` persistence or a missing evidence path fails.

---

## 4. Required Initial Classification

| Category ID | Owner at specification | Status |
|---|---|---|
| `provider-abstractions` | `packages/ai/src/index.ts` (`ai`, `Provider`, `Api`, `Message`, `StreamEvent`) | implemented |
| `agent-run-lifecycle` | `apps/sidecar/src/agent-runtime.ts` (`AgentRunManager`) | implemented |
| `harness-orchestration` | `declared:apps/sidecar/src/harness-orchestration.ts` (future module layered on `AgentRunManager`) | deferred |
| `tool-registration` | `apps/sidecar/src/tool-registry.ts` (`AgentToolRegistry`, after the R-09 split) | partial |
| `tool-dispatch` | `apps/sidecar/src/tool-dispatch.ts` (`executeToolCall`, after the R-09 split) | partial |
| `permission-decisions` | `apps/sidecar/src/tool-policy.ts` (`authorizeToolCall`, decision only) | partial (allowlist only; no approval engine) |
| `sandbox-execution` | `apps/sidecar/src/sandbox-manager.ts` (`SandboxManager`) | partial (implemented, unwired) |
| `workspace-runtime` | `declared:apps/sidecar/src/workspace-runtime.ts` | deferred |
| `session-lifecycle` | `apps/sidecar/src/agent-runtime.ts` (per-run only) | partial |
| `checkpoint-coordination` | `declared:apps/sidecar/src/checkpoint-coordinator.ts` | deferred |
| `provider-records` | `apps/sidecar/src/provider-manager.ts` + `storage.ts` | implemented |
| `model-discovery-cache` | `apps/sidecar/src/model-discovery.ts` + `storage.ts` | implemented |
| `plugin-registry` | `apps/sidecar/src/plugin-registry.ts` + `storage.ts` | implemented |
| `secrets` | `apps/sidecar/src/secret-vault.ts` + Tauri `vault.rs`/`keychain.rs` | implemented |
| `http-sse-transport` | `apps/sidecar/src/server.ts` + `sse.ts` + `validation.ts` | implemented |
| `sidecar-supervision` | `apps/desktop/src-tauri/src/supervisor.rs` + `token.rs` | implemented |
| `desktop-presentation-state` | `apps/desktop/src/chat-session.ts` (`useChatSession`) | implemented |
| `desktop-native-authority` | `apps/desktop/src-tauri/src/commands.rs` | implemented |

**Important**: a deferred category names a *declared owner location* that does not exist yet. The checker must therefore allow `missing`/`deferred` entries to reference a module that does not exist **only** when `ownerModule` is marked with a `declared:` prefix (for example `"declared:apps/sidecar/src/tool-policy.ts"`). This exception is limited to deferred entries and is printed in the report. An implemented category may never use `declared:`.

**Sequencing note**: `tool-registration`, `tool-dispatch`, and `permission-decisions` point at the R-09 modules above **after** Step 4 of the plan. At Step 3 (registry authored before the split), they point at `apps/sidecar/src/agent-tools.ts` with the same symbols, and Step 4 re-points them in the same change that creates the modules. This keeps every `ownerModule` resolvable at every step.

---

## 5. Violation Codes

| Code | Condition |
|---|---|
| `ARCH-OWNERSHIP-MISSING` | Required ID absent from `categories` |
| `ARCH-OWNERSHIP-DUPLICATE` | Same ID appears more than once |
| `ARCH-OWNERSHIP-UNKNOWN-MODULE` | `ownerModule` does not exist and is not a deferred `declared:` path |
| `ARCH-OWNERSHIP-LAYER-MISMATCH` | `ownerLayer` disagrees with `layers.json` |
| `ARCH-OWNERSHIP-DEFERRED-INCOMPLETE` | Missing `reason`, `accountableOwner`, `reviewTrigger`, or `targetFoundation` |
| `ARCH-OWNERSHIP-EVIDENCE-MISSING` | `evidence` path absent or empty for `implemented`/`partial` |
| `ARCH-OWNERSHIP-STATUS-CLAIM` | `implemented` + `future:*` persistence, or `implemented` with `declared:` owner |

---

## 6. Change Rules

- Adding a category requires adding it to `requiredCategoryIds` in the same change.
- Moving ownership requires updating `ownerModule`, `ownerSymbol`, and `consumerContract` together; reviewers must confirm no second writer exists.
- Deleting a category requires a specification amendment and a migration note (FR-022 / NFR-003).
- Status promotion to `implemented` requires evidence paths and a green test that exercises the owner.
