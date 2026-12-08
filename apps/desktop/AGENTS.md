# AGENTS.md

Project-specific guidance for AI coding agents.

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
