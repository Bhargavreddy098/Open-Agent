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
