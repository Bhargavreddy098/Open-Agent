# Phase 11 — GPUI Kit component migration

Status: implemented and verified on Windows (headless GPUI Kit tests, real
Windows window driven through the GPUI Kit driver, and static checks).

## Scope delivered

- Every user-facing surface in `apps/desktop/native` now renders with official
  GPUI Kit components (`gpui-kit = "=1.0.0"`). The complete component-by-component
  inventory (before implementation, official replacement, adaptation, status,
  preserved behaviour, exceptions) is
  [component-matrix.md](component-matrix.md).
- No parallel custom widget library or imitation control remains. `div`,
  `h_flex` and `v_flex` are used only for structural composition.
- No legacy mode toggle (`mode-chat` / `mode-agent`), no Chat/Agent mode split,
  and no backend contract changed: sidecar, Bifrost lifecycle, HostRuntime,
  SidecarSupervisor, Hound MCP, SSE streaming, cancellation, persistence and
  unified conversation execution are untouched in behaviour.
- No component files were deleted because no standalone legacy component files
  existed; superseded custom render helpers (`render_runtime_row`,
  `render_detail_row`, protocol-button helper, custom bubble/chip/error blocks)
  were removed in place.

## Files changed in this slice

Modified:
- `apps/desktop/native/src/features/chat/chat_view.rs` — composer attachment
  chip (`Attachment` + `AttachmentActions`), welcome (`Empty` composition),
  live status (`Marker`), transport error (`Alert`).
- `apps/desktop/native/src/features/chat/turn.rs` — user/assistant message
  (`Message`, `MessageContent`, `Bubble`, `MessageFooter`), transcript
  attachment (`Attachment` family), waiting row (`Marker`), error notice
  (`Alert`), details (`DescriptionList`).
- `apps/desktop/native/src/features/chat/activity.rs` — activity group
  (`Collapsible`), reasoning duration (`Tag`), tool pill (`Tag`), tool error
  (`Alert`), inspection panel (`GroupBox`, `DescriptionList`), status
  (`Marker`/`Spinner`).
- `apps/desktop/native/src/features/chat/sources.rs` — rewritten on `GroupBox`,
  `HoverCard`, `Avatar`, `Button`, `Clipboard`.
- `apps/desktop/native/src/features/workspace/mod.rs` — settings general page
  on `GroupBox`, `Form`, `Field`, `RadioGroup`/`Radio`, `Select` (`SelectState`
  + `SearchableVec`), `DescriptionList`, `Alert`, `Marker`, `Kbd`, `StatusBar`.
- `apps/desktop/native/src/features/providers/mod.rs` — catalog states on
  `Empty`, `Skeleton`, `Alert`, `Tag`, `Collapsible`.
- `apps/desktop/native/src/features/providers/connections_view.rs` — states on
  `Empty`, `Skeleton`, `Alert`, `Marker`; forms on `Form`, `Field`, `RadioGroup`,
  `Alert`; status on `Tag`.
- `apps/desktop/native/tests/a11y.rs` — focus assertion follows the official
  `RadioGroup` tab-stop behaviour (`appearance-light|dark|system`) instead of
  the removed custom button.
- `scripts/architecture/rules.ts` — added `ARCH-NATIVE-COMPONENT-POLICY`.
- `docs/frontend-architecture.md`, `AGENTS.md`, `apps/desktop/AGENTS.md` —
  component policy documented and linked to the matrix.

Added:
- `docs/gpui-migration/component-matrix.md`
- `docs/gpui-migration/phase-11-component-migration.md`
- `docs/gpui-migration/evidence/run-component-migration-verify.py`
- `docs/gpui-migration/evidence/component-migration-*.png` and
  `component-migration-runtime.json`
- `docs/gpui-migration/evidence/before-component-migration-*.png` and
  `before-component-migration-runtime.json` (pre-migration real-window baseline)

## Architecture enforcement

`ARCH-NATIVE-COMPONENT-POLICY` (in `scripts/architecture/rules.ts`) adds two
checks on `apps/desktop/native/src`:

1. No raw pointer/style interaction primitives in product UI code:
   `.on_mouse_down(`, `.on_mouse_up(`, `.on_scroll_wheel(`, `.cursor_pointer()`.
   All pointer behaviour now goes through official interactive components
   (`Button`, `Radio`, `Checkbox`, `Select`, `Popover`, `Collapsible`, etc.).
2. Each migrated feature surface must keep importing its official GPUI Kit
   component modules (turn, activity, sources, chat_view, workspace, providers,
   connections_view).

Together with existing `DEP-DENY-10/11/12` (no `gpui`, `gpui-component`,
`gpui-base`, Tauri/WebView, web files), the policy gate passes with 0 fatal
findings.

## Verification commands and results

All commands from repo root:

| Command | Result |
| --- | --- |
| `cargo fmt --manifest-path apps/desktop/native/Cargo.toml --all -- --check` | pass |
| `cargo clippy --manifest-path apps/desktop/native/Cargo.toml --locked --all-targets -- -D warnings` | pass |
| `cargo test --manifest-path apps/desktop/native/Cargo.toml --locked --lib` | 60 passed |
| `cargo test --manifest-path apps/desktop/native/Cargo.toml --locked --test ui` | 13 passed |
| `... --test a11y` | 8 passed |
| `... --test chat_ui` | 8 passed |
| `... --test chat_research` | 5 passed |
| `... --test chat_document` | 4 passed |
| `... --test chat_session` | 6 passed |
| `... --test providers_ui` | 9 passed |
| `... --test connections_ui` | 14 passed |
| `... --test connections` | 12 passed |
| `... --test gateway` | 11 passed |
| `... --test lifecycle` | 7 passed |
| `... --test platform` | 13 passed |
| `... --test preferences` | 9 passed |
| `... --test transport` | 16 passed |
| `... --test gateway_container` | 0 passed, 1 ignored (requires live container) |
| `bun run check:arch` | `counts: fatal=0 advisory=2 ... exitCode=0` |
| `bun run check:skills` | `violations=0 exitCode=0` |
| `bun run typecheck` | pass |
| `bun run lint` | fails on pre-existing `apps/sidecar/src/web/hound/adapter.ts:463,498` nested-ternary findings (file untouched by this slice); no native findings |

Notes on running tests: a single `cargo test --locked` invocation over every
target in parallel intermittently fails in this environment with
`E0786`/`E0463` invalid-rlib metadata errors; running each test target
sequentially (as above) is clean. This is a local build-artifact issue, not a
test failure.

## Real Windows window verification

Built with the driver feature:

```
cargo build --manifest-path apps/desktop/native/Cargo.toml --locked --features driver
python docs/gpui-migration/evidence/run-chat-redesign.py
python docs/gpui-migration/evidence/run-component-migration-verify.py
python docs/gpui-migration/evidence/audit-layout.py
```

- `run-chat-redesign.py`: 0 failures. Real window at `1000x720`, composer inside
  the window in dark and light, typed 11 characters, Enter without a model
  shows the inline `Alert` (`"Connect a provider and pick a model first."`),
  legacy `mode-chat`/`mode-agent` absent, composer/input inside the `760x560`
  minimum window, no orphan sidecar process after quit.
- `run-component-migration-verify.py`: 0 failures. Opened Settings in the real
  window, verified visible official controls (`settings-section`,
  `appearance-system`, `text-scale-setting`, `motion-setting`, `runtime-status`,
  `runtime-host`, `runtime-gateway-inference`), clicked `appearance-dark` and
  `appearance-light` and observed `checked` become `true` for each, visited
  Providers, Connections, Web & Research and Shortcuts pages in dark, switched
  to light, confirmed Escape closed Settings, and captured after screenshots for
  each page in the matching appearance.
- `audit-layout.py`: 0 failures across 11 surfaces and 10 screenshots. It reads
  the real window's accessibility tree for interactive roles (`button`,
  `radiobutton`, `combobox`, `textinput`, `multilinetextinput`, `checkbox`,
  `switch`, `slider`, `link`), scopes each screen to its own surface
  (`chat-section`, `workspace-sidebar`, or the `dialog-instance-*` modal layer
  so background controls behind the dialog are not mixed in), and checks every
  visible control has non-empty bounds, stays inside the window at `1000x720`
  and `760x560`, has an accessible label, and does not overlap another control
  on the same surface. Interactive controls measured: chat 5, sidebar 6,
  Settings General 13, Providers 9, Connections 9, Web & Research 7, Shortcuts
  6, light General 13, light chat 5, min-window chat 5, min-window Settings 13.
  All 10 PNGs have 2,075 to 3,543 distinct colors and their measured mean
  luminance matches the appearance in the file name.

### Screenshots

All after screenshots below were regenerated by the verify script with the
appearance matching the file name (`-dark` captured in dark, `-light` in light).

Before (real window, pre-migration baseline):
`docs/gpui-migration/evidence/before-component-migration-{dark,light,shell}.png`,
plus earlier phase evidence `phase-7-settings-{dark,light}-{100,200}.png`.

After:
- `docs/gpui-migration/evidence/chat-redesign-{dark,light,shell}.png` (chat
  shell dark, light, minimum window)
- `docs/gpui-migration/evidence/component-migration-settings-general-dark.png`
- `docs/gpui-migration/evidence/component-migration-settings-providers-dark.png`
- `docs/gpui-migration/evidence/component-migration-settings-connections-dark.png`
- `docs/gpui-migration/evidence/component-migration-settings-web-dark.png`
- `docs/gpui-migration/evidence/component-migration-settings-shortcuts-dark.png`
- `docs/gpui-migration/evidence/component-migration-settings-light.png`
- `docs/gpui-migration/evidence/component-migration-chat-light.png`

Screenshots were captured in the real window; layout, overlap, accessible
labels, window containment and image content are verified by `audit-layout.py`.
Pixel-level aesthetic judgment (does the result look right to a person) was not
available in this session because the vision image-read tool requires an
account with a linked GitHub profile of 7+ days or a credit purchase. The
automated checks cover blank frames, wrong appearance, empty or overlapping
controls, unlabeled controls, and off-window bounds.

## Performance measurements

- Real-window driver frame replies: 30 frames at `1000x720`, median 33.3 ms,
  p95 33.7 ms, max 33.8 ms. The tight spread and 33.3 ms value show the GPUI Kit
  driver's 30 fps frame pacing is the limiter here, not render work, so this
  number is a responsiveness observation (no stalled frame) and not a
  render-cost measurement. No render-cost benchmark was rerun in this slice.
- `composer` bounds at `1000x720`: `x=84, y=395.2, width=656, height=121.6`
  (inside window); at `760x560`: `x=84, y=395.2, width=656, height=121.6`,
  input `x=84.8, y=396, width=654.4, height=72`.
- `settings-section` bounds at `1000x720`: `x=253.6, y=157.6, width=677.6,
  height=856.8` (scrolls internally, does not escape window width).
- Headless UI test durations: `ui` 1.20 s, `a11y` 0.69 s, `chat_ui` 6.11 s,
  `chat_research` 0.68 s, `connections_ui` 0.96 s, `providers_ui` 0.27 s.
- No dedicated frame-time benchmark was rerun in this slice; the pre-existing
  Phase 7 performance evidence remains the numeric baseline, and no data path,
  virtualization setting or request flow changed.

## Accessibility verification

- Headless `a11y` suite: 8 passed, including keyboard-only theme switching,
  Escape closing Settings with focus returning to the appearance control,
  form controls reachable and operable by keyboard, focus outlines, live
  regions, and non-color status cues.
- Real-window driver: official `Radio` selection is exposed (`checked` state
  false -> true on activation), status elements carry accessible labels, and
  official `Marker`/`Alert`/`Tag` expose roles and labels used by the tests.
- `Text scale` at 200% and minimum window keep composer/input inside the frame.
- Known edge: the pre-migration custom theme/motion/text-size button groups
  were tab stops; official `RadioGroup` exposes a single tab stop with arrow
  navigation, so the focus assertion in `tests/a11y.rs` now checks the focused
  radio rather than a specific button id.

## Remaining blockers / open items

1. Human aesthetic review of the captured after screenshots remains a human
   judgment (vision image-read was unavailable for this account); all automated
   geometry, label, appearance and screenshot-content checks pass.
2. Pre-existing `bun run lint` failure in `apps/sidecar/src/web/hound/adapter.ts`
   (nested ternaries at lines 463 and 498) is outside this desktop-only slice.
3. `gateway_container` remains ignored (requires live container runtime).
4. `gpui_kit::component::setting::Settings` is not used for the settings shell;
   it has crate-private page rendering and cannot preserve the stable
   `settings-*` ids and the tight minimum window width. The surface composes
   official `Form`, `Field`, `GroupBox`, `RadioGroup`, `Select`, `Kbd`,
   `DescriptionList`, `Alert` and `Button` instead (documented in the matrix).
5. The native Windows window frame is kept instead of GPUI Kit `TitleBar` to
   preserve OS window behaviour (documented in the matrix).
