# AGENTS.md

Repository-wide guidance for AI coding agents working on OpenAgent, governed by [.specify/memory/constitution.md](file:///c:/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/.specify/memory/constitution.md) (v1.6.0: Core Principles I–VIII and Frontend Principles I–X).

## Architectural Boundaries

- **`packages/ai` (`@openagent/ai`)**: Strictly UI-agnostic, schema-first AI SDK (Effect internals cleanly isolated from Promise root). Zero React, DOM, or Tauri bindings.
- **`apps/sidecar` (`@openagent/sidecar`)**: Dedicated Bun local HTTP/SSE runtime owning `@openagent/ai` execution, provider lifecycle, OAuth/Device flows, plugins, and model discovery bound to `127.0.0.1:0`.
- **`apps/desktop/src-tauri`**: Least-privilege Rust / Tauri v2 desktop shell owning child supervision, OS-native keychain persistence (`SecretStore` + loopback vault bridge), and safe HTTPS browser launching (`open_external_url`). Zero `.unwrap()`, `.expect()`, or `panic!` in production paths.
- **`apps/desktop`**: React presentation layer with zero `@openagent/ai` imports and zero raw secret storage/exposure.

## Modular Architecture (Constitution Core VIII)

- **Responsibility over file count**: Modules are defined by responsibility, ownership, public interface, and dependency direction — not by file size or arbitrary line-count limits. Splitting a large file into many smaller files without establishing those boundaries MUST NOT be presented or accepted as an architectural improvement.
- **Explicit public surface**: Every module exposes an intentional entry point (`index.ts`/export map); consumers never deep-import internals. Feature-specific code (contracts, schemas, constants, services, reducers/state machines, streaming/effects, selectors, feature hook) stays colocated in its owning feature module.
- **Dependency direction**: Presentation → transport → domain/service → contracts. Domain and state logic never import React, DOM, transport clients, or platform bindings; adapters are supplied at the composition edge (DIP).
- **Trust-boundary validation**: Validate untrusted payloads once at ingress (HTTP/SSE, Tauri IPC, persistence) with runtime schemas and convert them to canonical typed models; do not skip or duplicate validation downstream. Derive types from schemas instead of duplicating them.
- **Pure state + isolated effects**: Reducers, state machines, selectors, and domain functions are pure and independently testable. Non-trivial lifecycles (streaming runs, provider auth, connections) declare states, events, legal transitions, and terminal states. I/O collaborators are injected so tests can use deterministic fakes.
- **No cycles, no speculative sharing**: Module/layer dependency cycles are forbidden. Shared code is promoted only for a second real consumer; speculative abstractions are prohibited (Core VII).

## Mandatory Astryx UI Workflow (`apps/desktop`)

When working anywhere in `apps/desktop`, follow [apps/desktop/AGENTS.md](file:///c:/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/apps/desktop/AGENTS.md), Constitution Frontend Principles I–X, and these mandatory UI rules:

1. **Read Before Editing**: Before creating or modifying any component in `apps/desktop/src/`, read [AGENTS.md](file:///c:/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/AGENTS.md), [apps/desktop/AGENTS.md](file:///c:/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/apps/desktop/AGENTS.md), the active feature `spec.md`, `plan.md`, and `contracts/`, re-read target files before editing, and inspect available components and prop docs via `bunx @astryxdesign/cli component --list` and `bunx @astryxdesign/cli component <Name>` (or `bunx @astryxdesign/cli search "<query>"`).
2. **Design System First & Single Token Authority**: Compose UI strictly from dedicated `@astryxdesign/core/<ComponentName>` imports, wrap the app root in Astryx `<Theme>` with `@astryxdesign/core/reset.css` and `@astryxdesign/core/astryx.css` loaded in `apps/desktop/src/main.tsx`, and keep all theme/semantic tokens in `apps/desktop/src/astryx-themes.ts` and the ejected Neutral fork at `apps/desktop/src/themes/neutral/neutralTheme.ts` (`defineTheme`). Take UI icons from `apps/desktop/src/components/Icons.tsx` (drawn in `currentColor`) or approved Astryx primitives, and give any SVG `<pattern>`/`<clipPath>`/gradient a per-instance unique ID (`useId()`).
3. **Component Reusability & Consistent States**: Never hand-roll raw HTML UI controls (`<button>`, `<input>`, `<textarea>`, `<select>`, `<dialog>`, custom modals, badges, alerts, tabs, cards, dropdowns) when an Astryx component exists, and never introduce competing UI component libraries. Document visual, behavioral, and accessibility contracts for reusable components, drive open/busy/disabled states via `aria-expanded`, `aria-busy`, and `disabled`/`aria-disabled`, restore focus on dialog/menu close, and never ship dead controls or placeholder mock workflows.
4. **Tailwind, Accessibility & Rendering Stability**: Restrict Tailwind CSS utility classes strictly to layout glue, spacing, and light `className` overrides on Astryx components; use `astryx swizzle` only when props, `defineTheme` tokens, or `className` cannot solve a requirement. Target WCAG 2.2 AA (`>= 4.5:1` text, `>= 3:1` UI boundaries and `focus-visible`, keyboard-only operation, `200%` text scaling, `prefers-reduced-motion: reduce`), composite-only animations (`transform`, `opacity`), bounded technical scroll regions, and zero avoidable layout shift.
5. **Architectural Boundaries & Actual Runtime Verification**: Keep zero `@openagent/ai` imports and zero raw secret handling in `apps/desktop`. Browser preview (`vite dev` with `isPreview === true`) and standalone HTML mockups are **not** sufficient for Desktop completion: verify UI changes in the actual Tauri v2 WebView2 runtime connected to the authenticated sidecar (see `.agents/skills/verify-openagent/SKILL.md` §7.4), and record any environmental blocker explicitly as open.

## Spec Kit architecture gates

All Spec Kit commands and verification skills MUST apply Core Principles VII–VIII and Frontend Principles I–X using the
[architecture catalog](docs/frontend-architecture.md) and [shared matrix](docs/architecture-coverage.md),
resolving project template overrides from `.specify/templates/overrides/` (Priority 1 in `resolve-template.ps1`).
These project requirements apply to standalone commands as well as the full workflow.

- Specify and plan MUST complete the architecture, RADIO, design-system/component contract, Visual Deviation Register (where applicable), and runtime verification sections in their resolved templates.
- Tasks MUST map every applicable criterion to implementation, automated testing, actual runtime verification (where applicable), and documentation.
  Generic command examples describing tests as optional do not apply to constitutional guarantees.
- Analyze MUST compare the feature's catalog IDs, classifications, criteria, decisions, contracts,
  tasks and tests. Report missing impact assessments, missing IDs, unmapped criteria, conflicting
  contracts or state owners, unsupported reuse, unjustified deferrals, missing runtime verification plans, and missing tests as CRITICAL.
  Keep analysis read-only. Resolve findings and repeat analysis before implementation.
- Implement MUST follow the reviewed decisions, update the matrix and canonical architecture/design docs in each
  slice, and reopen affected gates on scope or contract changes.
- Verify MUST check functional acceptance, constitutional pre-merge results, accessibility/visual conformance, actual Desktop runtime verification, and matrix evidence
  against the delivered revision (Frontend Principle IX: Evidence-Based Completion). Record failing, skipped or unavailable required checks as open.
  A standalone verification recipe can verify its stated scope. Feature completion requires all
  five gates, including when using standalone implement or verification commands.
