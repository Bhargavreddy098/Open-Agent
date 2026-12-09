# AGENTS.md

Repository-wide guidance for AI coding agents working on OpenAgent, governed by [.specify/memory/constitution.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/.specify/memory/constitution.md).

## Architectural Boundaries

- **`packages/ai` (`@openagent/ai`)**: Strictly UI-agnostic, schema-first AI SDK (Effect internals cleanly isolated from Promise root). Zero React, DOM, or Tauri bindings.
- **`apps/sidecar` (`@openagent/sidecar`)**: Dedicated Bun local HTTP/SSE runtime owning `@openagent/ai` execution, provider lifecycle, OAuth/Device flows, plugins, and model discovery bound to `127.0.0.1:0`.
- **`apps/desktop/src-tauri`**: Least-privilege Rust / Tauri v2 desktop shell owning child supervision, OS-native keychain persistence (`SecretStore` + loopback vault bridge), and safe HTTPS browser launching (`open_external_url`). Zero `.unwrap()`, `.expect()`, or `panic!` in production paths.
- **`apps/desktop`**: React presentation layer with zero `@openagent/ai` imports and zero raw secret storage/exposure.

## Mandatory Astryx UI Workflow (`apps/desktop`)

When working anywhere in `apps/desktop`, follow [apps/desktop/AGENTS.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/apps/desktop/AGENTS.md) and these mandatory UI rules:

1. Before creating or editing any component in `apps/desktop/src/`, inspect available components and prop docs via `bunx @astryxdesign/cli component --list` and `bunx @astryxdesign/cli component <Name>` (or `bunx @astryxdesign/cli search "<query>"`).
2. Compose UI strictly from dedicated `@astryxdesign/core/<ComponentName>` imports and wrap the app root in Astryx `<Theme>` with `@astryxdesign/core/reset.css` and `@astryxdesign/core/astryx.css` loaded in `apps/desktop/src/main.tsx` and themes defined via `defineTheme` in `apps/desktop/src/astryx-themes.ts`.
3. Never hand-roll raw HTML UI controls (`<button>`, `<input>`, `<textarea>`, `<select>`, `<dialog>`, custom modals, badges, alerts, tabs, cards, dropdowns) when an Astryx component exists, and never introduce competing UI component libraries.
4. Restrict Tailwind CSS utility classes strictly to layout glue, spacing, and light `className` overrides on Astryx components; use `astryx swizzle` only when props, `defineTheme` tokens, or `className` cannot solve a requirement.
5. Keep zero `@openagent/ai` imports and zero raw secret handling in `apps/desktop`.

## Spec Kit architecture gates

All Spec Kit commands and verification skills MUST apply Principle VII using the
[architecture catalog](docs/frontend-architecture.md) and [shared matrix](docs/architecture-coverage.md).
These project requirements apply to standalone commands as well as the full workflow.

- Specify and plan MUST complete the architecture sections in their resolved templates.
- Tasks MUST map every applicable criterion to implementation, automated testing and documentation.
  Generic command examples describing tests as optional do not apply to constitutional guarantees.
- Analyze MUST compare the feature's catalog IDs, classifications, criteria, decisions, contracts,
  tasks and tests. Report missing impact assessments, missing IDs, unmapped criteria, conflicting
  contracts or state owners, unsupported reuse, unjustified deferrals and missing tests as CRITICAL.
  Keep analysis read-only. Resolve findings and repeat analysis before implementation.
- Implement MUST follow the reviewed decisions, update the matrix and architecture docs in each
  slice, and reopen affected gates on scope or contract changes.
- Verify MUST check functional acceptance, constitutional pre-merge results and matrix evidence
  against the delivered revision. Record failing, skipped or unavailable required checks as open.
  A standalone verification recipe can verify its stated scope. Feature completion requires all
  five gates, including when using standalone implement or verification commands.
