# Implementation Plan: Apps Skill Conformance

**Branch**: `011-apps-skill-conformance` (Spec Kit identifier in this snapshot) | **Date**: 2026-12-11 | **Spec**: [spec.md](spec.md)

**Input**: [Active feature specification](spec.md) and [OpenAgent Constitution v1.4.0](../../.specify/memory/constitution.md).

## Summary

Inventory all files under `apps/`, assess first-party code and code-bearing configuration against local skills, and correct only reproducible gaps. Keep each correction at its existing owner and prove the affected workflow across its real contract. [Research](research.md) records reuse decisions, repository limits, and alternatives.

## Technical Context

- **Language/Version** — Bun with strict ESM TypeScript 5.9, React 19, and Rust 2021 with Tauri v2.
- **Primary Dependencies** — Astryx and its CLI, Tailwind for layout, Tauri IPC, Tokio, the public Effect-backed `@openagent/ai` surface, and Bun fixture tooling. Use existing dependencies.
- **Storage** — Preserve sidecar JSON configuration and caches, SQLite lifecycle records, Desktop non-secret preferences, and OS-managed credentials. Review artifacts are documentation.
- **Testing** — Run constitutional TypeScript, declaration, lint, fixture, Rust, and applicable Desktop bundle gates in the [quickstart](quickstart.md). Use scoped dependency assertions for uncovered architecture rules.
- **Target Platform** — Windows Tauri v2 WebView2 with the authenticated Bun sidecar bound to a dynamically allocated loopback port.
- **Project Type** — React presentation, Bun sidecar, Rust desktop shell, and an SDK consumed by the sidecar.
- **Performance Goals** — SC-003 requires ten chat replay/cancel cycles with zero late updates, retained subscriptions, and avoidable control or scroll jumps. Where the existing native latency gate applies, measure its 1,000-delta, 100-keystroke workload at 1280×720 against `min(100 ms, baseline p95 × 1.10)`.
- **Constraints** — Preserve typed IPC and HTTP/SSE, supported data and provider behavior, least privilege, credential redaction, Astryx authority, fixture-first checks, and WCAG 2.2 AA targets.
- **Scale/Scope** — Inventory all of `apps/`, including tooling and support files. Review the SDK's public imports and existing tests as boundary evidence. Independent SDK work, new workflows, and unrelated moves or upgrades are outside scope.

## Constitution Check

| Principle group | Pre-research assessment | Post-design review |
| --- | --- | --- |
| Core I–II | Keep AI in the sidecar and SDK use on its published surface. | [Dependency and runtime contracts](contracts/conformance.md#dependency-and-runtime-contracts) bind source imports and runtime directions. Check public SDK boundaries and authenticated loopback. |
| Core III & V | Apply strict ESM and typed async errors, typed Tauri commands, and least-privilege Rust paths. | Fixtures check invalid input, cancellation, and cleanup. Rust gates and command checks cover touched native paths. |
| Core IV & Frontend I–III | Apply Astryx props and canonical theme and icons. Read Desktop guidance before edits. | Component and visual requirements below define states, shared primitives, and focus rules. |
| Frontend IV–VI | Preserve one owner per state, keyboard/focus/contrast, and rendering stability. | RADIO, fixture mapping, and native verification define evidence for these guarantees. |
| Core VI–VII & Frontend VII–X | Use fixture-first slices, matrix evidence, scope reopening, and native verification. | All 33 catalog rows are classified and mapped where applicable. A check stays open until evidence covers the delivered revision. |
| Workspace skills | Apply the relevant repository-local skill files. | Record the chosen skill, rule, and observed evidence for every applicable layer. Apply the gap fallback in Constitution v1.4.0 when there is no matching skill. |

Design review passes for planning. Delivery gates remain unverified. The architecture CLI analyzed zero paths in research, so this plan requires scoped evidence with real input coverage. No exception is requested.

| Layer | Local skills and review focus |
| --- | --- |
| Desktop | `vercel-composition-patterns` for composition and state ownership, `design-system-patterns` for Astryx/theme reuse, and `accessibility-compliance` for interactions. Apply `frontend-design` for new or materially revised presentation within scope, `responsive-design` for layout, and `wcag-audit-patterns` or `screen-reader-testing` for applicable evidence. |
| Sidecar | `api-design-principles` for typed HTTP/SSE contracts, `error-handling-patterns` for failures and cleanup, and `auth-implementation-patterns` for auth. Apply `openapi-spec-generation` when maintaining an existing OpenAPI contract. |
| Rust shell | `rust-async-patterns` for Tokio supervision, cancellation, and resource cleanup. Keep typed IPC, error propagation, and explicit capabilities. |
| SDK boundary and shared verification | `effect` for SDK boundary compatibility, `migration` for compatibility-sensitive corrections, `verify-openagent` for fixture and native evidence, and local Spec Kit skills for workflow gates. `mcp-builder` applies if a later approved scope includes an MCP server. |

## Project Structure

### Documentation (this feature)

```text
specs/011-apps-skill-conformance/
  spec.md
  plan.md
  research.md
  data-model.md
  contracts/conformance.md
  quickstart.md
  checklists/requirements.md
```

### Source Code (repository root)

```text
apps/desktop/src/         # Presentation, themes, wire types, transport adapters
apps/desktop/test/        # Interaction, stream, layout, and performance fixtures
apps/desktop/src-tauri/   # Native command, capabilities, supervisor, vault, and tests
apps/sidecar/src/         # HTTP/SSE, lifecycle, providers, tools, storage, and sandbox
apps/sidecar/test/        # Sidecar protocol, lifecycle, provider, and sandbox fixtures
packages/ai/             # Public dependency and its existing boundary fixtures
docs/                    # Shared architecture evidence and canonical design docs
```

**Structure Decision** — Retain the ownership and import map in [the specification](spec.md#folder-structure-connections--imports). Choose edits only after evidence identifies the module that owns the gap. Update affected matrix rows and canonical architecture or design records in each slice.

### Delivery Order

| Slice | Work | Exit evidence |
| --- | --- | --- |
| 1. Baseline and audit | Snapshot all paths beneath `apps/`. Run available baseline gates. Review code against local skills and contracts. Record independent, reproducible findings and queue them by risk and dependency. | Full inventory coverage, per-file outcomes, blocked items, and repeatable findings under FR-001/002/006 and SC-001. |
| 2. Boundary and runtime corrections | Resolve verified import, protocol, persistence, authorization, and lifecycle gaps at the owning transport, native, or sidecar module. Land producer, consumer, and relevant fixture updates together when a correction crosses layers. | Finding reproduction succeeds, layer and trust rules have actual evidence, and affected compatibility/failure checks pass under SC-005/006. |
| 3. Presentation and interaction corrections | Address verified React composition, Astryx, styling, and a11y findings with approved tokens and primitives. Reuse affected Desktop fixtures and run native checks for the changed workflows. | Component contracts, keyboard and rendering evidence, and native WebView2 results under SC-002/003/004. |
| 4. Evidence and closure | Recheck all affected guarantees on the delivered revision and update canonical records. Resolve blocked or failed required gates before marking the feature complete. | One evidence record for every affected criterion, with all five constitutional feature completion gates satisfied. |

Slices 2 and 3 may run in either order for independent findings. Review dependent workflows end to end within the slice that changes their contract. Reopen scope and design gates before any newly discovered contract or scope change is implemented.

## Frontend System Design and Decisions

[Shared architecture matrix](../../docs/architecture-coverage.md#feature-011-apps-skill-conformance). Apply checks from the [evidence map](contracts/conformance.md#matrix-evidence-map) to every affected concept. Reconfirm applicability after the audit.

### RADIO Design Evidence

| Dimension | Design evidence |
| --- | --- |
| Requirements | Prove full file coverage, supported chat/settings and sidecar approval behavior, typed failure and cancellation outcomes, a11y, and native results through SC-001 to SC-006. |
| Architecture | Desktop owns draft and presentation. Its transport adapters own HTTP/SSE and IPC calls. The sidecar owns execution, provider/workspace state, approvals, and persistence. The Rust shell owns supervision and secrets. SDK dependencies point from sidecar to the public SDK. |
| Data Model | [Review model](data-model.md) joins baseline files, findings, and verification. Preserve run/session IDs, legal terminal transitions, checkpoints, and existing storage ownership. |
| Interface Design | Keep commands, typed errors, run identities and terminal events under the [conformance contract](contracts/conformance.md). Existing shared controls retain loading, focus, selection, disabled, empty and error semantics, and restore focus after dismissal. |
| Optimizations | Measure the fixed workload and named budgets before changing rendering, buffering, or resource lifetime. Fixture checks cover event order and cleanup; native evidence covers presentation and latency. |

### Design System, Component Contracts & Visual Deviation Register *(when frontend-impacting)*

- **Theme & Token Authority** — Use `astryx-themes.ts`, `themes/openagent/openagentTheme.ts`, and shared icons in `components/Icons.tsx`. Plan introduces no tokens. Before edits, read the applicable agent instructions and approved feature artifacts, inspect available Astryx components and their prop docs, and re-read target files.
- **Reusable Component Contracts** — Preserve the existing `ChatPanel` composer/Send/Stop controls, `ComposerModelPicker` popover, and `SettingsView` plus Models/Plugins/Sidecar settings composition as applicable. Map open/busy/disabled state to accessible semantics, retain focus after state transitions, restore it after dismissal, and verify keyboard actions and announcements. Cite the affected component contract and add regression tests where existing coverage misses the behavior.
- **Visual Deviation Register** — None proposed. If a verified accessibility or native adaptation requires a deviation, record the surface, reference, reason, approval, and revision evidence before closure.

### Actual Desktop Runtime Verification Plan *(mandatory when Desktop UI/IPC/runtime is affected)*

- **Supported Runtime Entry Point** — Launch the Tauri v2 WebView2 app against a deterministic local upstream through its authenticated sidecar. The quickstart lists the separate Vite, upstream, and Tauri commands.
- **Browser Preview Boundary** — A preview or startup-only run is supplementary. Native behavior must be observed in the Desktop window.
- **Runtime Verification Flows & Blockers** — Verify affected ready/restart, settings/model selection, Chat and Agent streaming, Stop/Escape, and visible failure states. Check the configured 1024×720 window and documented 1280×720 and 1440×900 reference sizes where applicable; record actual WebView size and scale. Check keyboard, focus, contrast, 200% text scale, reduced motion, and zero unexpected console or page errors. Approval has a sidecar API fixture path. Keep an inaccessible native session, unavailable required performance capture, or other failed mandatory result open with the owner, impact, and rerun condition.

## Complexity Tracking

No design exceptions requested. Record any required exception in the affected feature gate and visual deviation record before relying on it.
