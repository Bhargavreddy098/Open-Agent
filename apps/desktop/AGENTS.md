# AGENTS.md

Project-specific guidance for AI coding agents working under `apps/desktop`.

> **Path Separation (GPUI Kit Migration Phases 1–8):**
> - **Legacy Path (`apps/desktop/src/` + `apps/desktop/src-tauri/`, default until Phase 9):** Governed by the Astryx UI workflow, React coding standard, and Tauri v2 shell rules below. All legacy protections remain active until Phase 9 retirement.
> - **Native Path (`apps/desktop/native/`, Phase 2+):** Governed immediately by the GPUI Kit and Rust rules below. Never place web files, Astryx/React code, Tauri crates, or standalone `gpui-component` dependencies in `apps/desktop/native/`.

<!-- ASTRYX:START -->
Astryx v0.7.20 · 178 components
CLI: run every command as `bunx @astryxdesign/cli@0.7.20 <cmd>` (shown below as `astryx ...`).

SETUP (once, in app entry e.g. main.tsx) — without these, components render unstyled:
  import "@astryxdesign/core/reset.css";
  import "@astryxdesign/core/astryx.css";

WORKFLOW — start every page from a template, never from scratch:
1. `astryx build "<idea>"` — names the template to scaffold from and the parts it lacks.
2. `astryx template <name> <path>` — scaffold it; keep its frame, gap and padding; replace the content.
3. `astryx component <Name>` to read props before using one; `astryx template <Block>` prints a block example to read for a part it lacks. Astryx names differ from other libraries: buttons, badges, tokens and tabs take their text in `label` (Text, Heading and Link take children), booleans start with `is` or `has` (`isOpen`, `isDisabled`), and every input takes `value` and `onChange`.
Changing an existing page? Keep it: skip step 2 and add components inside its sections; read a block example when it helps.
Before you deliver a build, run `astryx doctor --built <dir>`; don't deliver it if it fails.
When asked to share a page as one file, run `astryx experimental export <page.tsx>`: the file opens anywhere and its controls work; `--reverse` gets the source back.

RULES:
- No <div> — components handle all layout and spacing.
- Read `astryx docs layout` before changing a template's frame.
- Dense data = rows (Table, List/Item), not Card-wrapped lists. Badge = counts only.
- Style with component props first, then Tailwind utilities backed by tokens. No raw hex/px.
- Palettes and custom colors go through the theme, never :root overrides; so does a denser or roomier app, never gap and padding changes page by page. A change to one kind of part (the sidebar, its selected item, the gaps in a form) is a theme change too, not props on one page. Run `astryx theme add <slug>` to import; in code, extend an imported theme to customize it; `theme eject <slug>` only forks source. See `astryx docs theme`.
- SELF-CHECK: re-read the file; replace any style={{…}}, raw <div>/<span>, imported .css/@apply, or hardcoded/arbitrary value (bg-[#fff], p-[13px]) with the component or a token-backed utility.

`astryx help` lists every command. Key ones beyond the workflow:
  search "<query>"   find any component / hook / doc / template
  discover <words>   integrations you could add
  docs <topic>       getting-started, principles, tokens, theme … (`astryx docs` lists all)
  docs cli           commands and API reference
  docs authoring     build an integration package, and every field it holds
  upgrade --from <old version> --apply   run after a dependency bump
To remove this block, run `astryx init --remove-agents`, which removes it from the agent files at the project root and in the folder you run it in; from any other file it leaves, delete everything from ASTRYX:START to ASTRYX:END.
<!-- ASTRYX:END -->

## Mandatory Astryx UI Workflow (`apps/desktop`)

1. **Discover Before Editing**: Before creating or modifying any UI component under `apps/desktop/src/`, inspect available components, props, and variants via:
   - `bunx @astryxdesign/cli component --list`
   - `bunx @astryxdesign/cli component <Name>` (or `bunx @astryxdesign/cli search "<query>"`)
2. **Strict `@astryxdesign/core/*` Composition**:
   - Import every component strictly from its dedicated subpath entry (`@astryxdesign/core/<ComponentName>`).
   - Wrap the application root with Astryx `<Theme>` and import `@astryxdesign/core/reset.css` and `@astryxdesign/core/astryx.css` in `apps/desktop/src/main.tsx`.
   - Define custom theme tokens exclusively via `defineTheme` in `apps/desktop/src/astryx-themes.ts` (using `@astryxdesign/theme-*` presets where appropriate).
   - **Forbidden**: Hand-rolling raw HTML controls (`<button>`, `<input>`, `<textarea>`, `<select>`, `<dialog>`, custom modals, badges, alerts, tabs, cards, dropdowns) whenever an Astryx component exists, or installing competing UI libraries (shadcn/ui, MUI, Chakra, Ant Design, raw Radix primitives, Headless UI).
   - **Tailwind CSS Scope**: Use Tailwind CSS classes strictly for layout glue, grid/flex positioning, and light `className` overrides on Astryx components—never to re-implement UI primitives.
   - **Swizzle Exception**: `astryx swizzle` is permitted only when a required customization cannot be solved via Astryx props, `defineTheme` tokens, or `className`.

## Process & Security Boundaries

- **Zero `@openagent/ai` Imports**: Never import `@openagent/ai` (or `@openagent/ai/*`) anywhere inside `apps/desktop` (enforced by `scripts/lint.ts`).
- **Zero Raw Secret Retention**: Never persist, cache in state/storage, log, or display raw API keys, OAuth access/refresh tokens, or `clientSecret` values in React components; transient API key inputs must clear immediately on submission.
- **Native Shell Authority**: Communicate with `@openagent/ai` exclusively through the authenticated Bun sidecar (`apps/sidecar`) over HTTP/SSE, and delegate native lifecycle or external URL launching strictly through typed Tauri IPC commands in `src/transport/tauri-ipc.ts`.

## Frontend Governance & Verification Standards (Constitution v1.6.0)

All edits under `apps/desktop` MUST satisfy Constitution Core Principles I–VIII and Frontend Principles I–X:

1. **Read Before Editing**: Read the root `AGENTS.md`, this file, active feature `spec.md`/`plan.md`/`contracts/`, and `bunx @astryxdesign/cli component <Name>` docs before modifying frontend code, and re-read target files immediately prior to editing.
2. **Design System & Icon Hygiene**: Keep `src/astryx-themes.ts` and the ejected Neutral fork at `src/themes/neutral/neutralTheme.ts` as the single theme authority. Source UI icons from `src/components/Icons.tsx` (`currentColor`) or Astryx primitives—never copy inline SVGs across feature views—and assign per-instance unique IDs (`useId()`) to any SVG `<pattern>`, `<clipPath>`, or gradient. Preserve `assets/Logo.svg` branding and licensed font stacks.
3. **Reusable Component Contracts & UI State Consistency**: Reuse shared primitives and document visual, behavioral, and accessibility contracts for composite components. Style open overlays via `aria-expanded="true"` (not hover alone), loading via `aria-busy="true"`, and disabled via `disabled` / `aria-disabled="true"` (short-circuiting click handlers). Trap focus in modal dialogs, close menus/dialogs on `Escape`, restore focus to triggers, keep single-key shortcuts out of text inputs and modified keys, and never ship dead controls or fabricated mock workflows.
4. **Accessibility by Default (WCAG 2.2 AA)**: Target WCAG 2.2 AA (`>= 4.5:1` text, `>= 3:1` UI boundaries and non-overlapping `focus-visible` outlines, non-color status cues, `aria-hidden="true"` on decorative SVGs, bounded live-region updates, keyboard-only completion, `200%` text scale without clipping, and `prefers-reduced-motion: reduce`). Accessibility overrides decorative fidelity; record any variance in the feature Visual Deviation Register.
5. **Performance & Rendering Stability**: Prevent avoidable layout shifts (e.g., identical-slot Send/Stop swaps), unnecessary remounts, duplicate requests, leaked subscriptions/timers, and unexpected scroll jumps. Keep technical blocks bounded and scrollable, animate only `transform` and `opacity`, and pause off-screen loops.
6. **Actual Desktop Runtime & Evidence-Based Verification**: Browser preview (`vite dev` with `isPreview === true`) and static HTML mockups are NOT sufficient for Desktop completion. Verify delivered legacy UI changes in the actual Tauri v2 WebView2 runtime (`bun run --cwd apps/desktop tauri dev` or release binary with sidecar; `.agents/skills/verify-openagent/SKILL.md` was deleted pre-Phase-0 and replaced by `package.json` verification scripts and `docs/gpui-migration/evidence/run-runtime-baseline.ps1`) alongside `bun run typecheck`, `bun run lint`, `bun run --cwd apps/desktop test`, `bun run --cwd apps/desktop build`, `bunx @astryxdesign/cli doctor --built apps/desktop/dist`, and `cargo` gates. Record exact revision, command, scope, and any environmental blockers as open items.
7. **Feature Modules & Responsibility Boundaries (Core VIII)**: Colocate feature code under `src/features/<feature>/` with an explicit public `index.ts`; keep contracts/schemas, helpers, feature hooks, and UI components cleanly organized without unnecessary micro-file splitting, and never deep-import another module's internals.
8. **Human-Style React Standard (Mandatory & Strict)**: Follow the `Mandatory Human-Style Coding Standard` in the root `AGENTS.md`:
   - **Components & JSX**: Write `export const ComponentName = ({ ... }: ComponentNameProps) => { ... }`. Never use `React.FC`, `: React.JSX.Element`, `: JSX.Element`, or `: ReactElement` — let TypeScript infer JSX return types.
   - **`useState`**: Use plain `[value, setValue] = useState(initial)` without `<...>` angle-bracket generics whenever TypeScript infers the type (`useState(false)`, `useState("")`, `useState(0)`). Only add `<Type>` when the initial value is `undefined` or an empty collection.
   - **`useEffect`**: Use strictly for external synchronization (DOM/window listeners, timers/polling, stream cleanup, focus restoration) with deterministic cleanup. Never use `useEffect` to derive state or reset UI flags.
   - **`useMemo` / `useCallback`**: Use only for measurably expensive computations or stabilizing references passed to `useEffect` / `React.memo`. Never wrap simple values or ordinary `handle...` handlers, and never write `useCallback<...>(...)` or `useMemo<...>(...)`.
   - **`if / else`, `switch`, `.map()`, CSS & Toast**: Use early-return `if` guards, readable `if / else` blocks, and `switch` for 3+ discrete states. Never nest ternary expressions (`a ? b ? c : d : e`). Render lists with clean `.map((item) => <Row key={item.id} ... />)`. Style with Astryx props, semantic tokens (`tokens.css`), and Tailwind layout glue. Use `async / await` with explicit `try / catch / finally` around all network/IPC/storage calls, surfacing errors and confirmations via Astryx `Toast` (`@astryxdesign/core/Toast`), `Banner`, or explicit inline error state.

## Mandatory GPUI Kit & Rust Rules (`apps/desktop/native` — Phase 2+)

When working in `apps/desktop/native/` (or planning/auditing native GPUI Kit features):

1. **Read Normative Guides in Full Before Any Edit**:
   - Design Guides: `../../.agents/skills/gpui-kit-design-guides/SKILL.md` and `../../.agents/skills/gpui-kit-design-guides/references/design-guides.md` (mandatory before any visible UI, layout, spacing, color, interaction, overlay, or copy decision).
   - Coding Guides & Conventions: `../../.agents/skills/gpui-kit/SKILL.md`, `../../.agents/skills/gpui-kit/references/coding-guides.md`, `../../.agents/skills/gpui-kit/references/conventions.md`, `../../.agents/skills/gpui-kit/references/recipes.md`, `../../.agents/skills/gpui-kit/references/usage.md`, and relevant topic files under `../../.agents/skills/gpui-kit/references/gpui/` (`action.md`, `async.md`, `context.md`, `element.md`, `entity.md`, `event.md`, `focus-handle.md`, `global.md`, `layout-style.md`, `element-id.md`, `test.md`).
   - Rust Skills: `../../.agents/skills/rust-module-layout/SKILL.md`, `../../.agents/skills/rust-style-clippy/SKILL.md`, `../../.agents/skills/rust-testing/SKILL.md`, `../../.agents/skills/rust-code-review/SKILL.md`, plus `rust-cargo-build`, `rust-dependencies`, `rust-stable`, `rust-concurrency`, `rust-http-client`, `rust-api-design`, `rust-performance`, `rust-documentation`, and `rust-workspace`.
2. **Single UI Dependency & Forbidden Crates/Files**:
   - Depend on `gpui-kit` alone for UI (`use gpui_kit::*;`, `gpui_kit::component`, `gpui_kit::base`, `gpui_kit::assets`, `gpui_kit::platform`). Never declare standalone `gpui-component`, `gpui`, `gpui-base`, `tauri`, `wry`, `tao`, `webview2-com`, `iced`, `egui`, `slint`, `dioxus`, or `reqwest`/`hyper`/`bollard` in `apps/desktop/native/Cargo.toml`.
   - Zero web frontend files (`.ts`, `.tsx`, `.js`, `.jsx`, `.html`, `.css`, `package.json`) may exist under `apps/desktop/native/`.
3. **Architecture, Security & Verification**:
   - Keep capability-based modules (`contracts/`, `transport/`, `platform/`, `features/*/`, `app.rs`, `main.rs`) with acyclic downward dependencies (`contracts` leaf; `transport`/`platform` -> `contracts`; `features` -> `contracts`/`transport`/`platform`; `app` -> `features`), zero `.unwrap()`/`.expect()`/`panic!` in production paths, preserved `dev.openagent.desktop` keychain + `https:`-only URL opener, and zero secrets in UI state/logs/prefs.
   - Verify with `bun run lint`, `bun run check:skills`, `bun run check:arch`, `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo test --locked`, design/coding checklists, and real Windows window + UIA verification.
