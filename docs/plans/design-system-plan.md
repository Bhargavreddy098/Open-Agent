# Design system and motion plan

Goal: raise every GPUI surface (shell, chat, workspace, inspector, settings) to a consistent,
compact desktop-tool feel by making typography, spacing, radius, elevation and motion token
driven, then moving shared primitives into `crates/openagent-theme` and migrating one frontend
folder at a time.

Status: Phases 0 to 3 complete. Audit in [`docs/desktop/design-system-audit.md`](design-system-audit.md).

Direction: OpenCode for visual language and coding-assistant UX, Rune for motion and interaction
behaviour, this repository's GPUI architecture for implementation.

## What the code looks like now

Measured on this checkout.

| Surface | Path | Rust files | Lines |
| --- | --- | --- | --- |
| Design system seed | `crates/openagent-theme/src` | 9 | 2 822 |
| Chat | `features/chat/src` | 24 | 6 756 |
| Settings | `features/settings/src` | 25 | 5 912 |
| Inspector | `features/inspector/src` | 20 | 3 944 |
| Workspace (title bar, sidebar) | `features/workspace/src` | 9 | 2 450 |
| App shell | `apps/desktop/src` | 32 | 7 437 |

`crates/openagent-theme` already owns colours, icons, controls, motion presets, reveal, skeleton,
timer and verbs. Raw hex literals outside it: 0.

The gaps, in order of size:

- 390 hardcoded `text_size(px(...))` call sites across 14 distinct sizes, five off-grid (`11.5`,
  `10.5`, `12.5`, `9.5`, `13.5`). Upstream uses four sizes behind eight named roles.
- No spacing, radius, elevation, border, icon-size or control-size tokens, so padding and radius
  are chosen per call site the same way font sizes are.
- Motion is duration and easing only. No spring integrator, no retargeting, no interruption, no
  layout transition.
- Absent primitives: toast, badge, checkbox, tabs, popover, split pane, segmented control,
  accordion.

## Constraints

From `AGENTS.md`, not negotiable:

1. Zero cross-feature dependencies. `features/*` may depend only on `gpui-kit`,
   `openagent-protocol`, `openagent-theme`, `serde_json`. Every shared primitive lives in
   `crates/openagent-theme`.
2. Raw hex and RGBA only in `crates/openagent-theme`.
3. `gpui-kit = "1.0.0"` stays the only UI dependency.
4. `missing_docs`, `clippy::pedantic`, `unwrap_used`, `expect_used`, `panic` are warnings workspace
   wide, so every new public item carries a doc comment.
5. Guardrails: files warn over 800 lines, prefix families move into a folder, `doc-check` resolves
   relative links and symbol entries.

Because of (1) the plan extends `crates/openagent-theme` in place. No new crate, no workspace
change, no `arch-check` change.

## Foundation layers

Five layers, each consumed by the next. A component consumes tokens, never raw numbers.

```
tokens      colour, spacing, radius, elevation, border, icon size, control size, type scale
typography  semantic roles binding family + size + weight + line height + tracking
motion      spring, presets, easing, animator, transitions, layout
components  shared primitives with local interaction state
features    business state, wiring, copy
```

## Target module layout

```text
crates/openagent-theme/src/
  lib.rs
  typography.rs
  tokens/
    mod.rs
    spacing.rs
    radius.rs
    elevation.rs
    border.rs
    sizing.rs
  motion/
    mod.rs
    spring.rs
    easing.rs
    presets.rs
    transition.rs
    animator.rs
    layout.rs
  components/
    mod.rs
    button.rs  icon_button.rs  input.rs  textarea.rs  select.rs  menu.rs
    popover.rs  tooltip.rs  dialog.rs  tabs.rs  split_pane.rs  accordion.rs
    list_row.rs  checkbox.rs  switch.rs  radio.rs  search_list.rs
    toast.rs  spinner.rs  progress.rs  badge.rs  empty_state.rs  keycap.rs
    showcase.rs
  (existing) controls.rs icons.rs reveal.rs skeleton.rs timer.rs verbs.rs
```

`controls.rs` is deleted when the last `vercel_*` caller is migrated in the same change. No dual
API survives a phase.

Coding-assistant components (composer, messages, tool cards, reasoning, permissions, selectors)
stay in their feature folders. They consume tokens and primitives, they are not extracted into the
theme crate.

## Phase 0 - Source audit (complete)

Both sources cloned and pinned. See
[`docs/desktop/design-system-audit.md`](design-system-audit.md) for the extraction matrix,
classification, dependency analysis and measured upstream values.

Re-verify the pins before Phase 1 starts.

## Phase 1 - Foundation tokens and typography (complete)

Results are in the section "Phase 1 results" below.

### 1a. Numerical scale and tokens

`tokens/` holds the numbers only: spacing step, radius steps, elevation set, border widths, icon
sizes, control heights, and the type scale (four sizes, three line heights, three tracking values,
two weights). Values taken from the audit, not invented.

Migration proof for spacing and radius is the same instrument as typography: count call sites,
migrate, then let the permanent guardrail fail on any regression.

### 1b. Semantic roles

`typography.rs` binds family, size, weight, line height and tracking into named roles. Roles are
the surface call sites use. The scale stays reachable for the showcase and for rare one-off cases.

Two roles share a size upstream (`text-12-regular` and `text-12-medium`), and each role has its
own line height. The acceptance test accounts for that.

Acceptance tests:

- The **numerical scale** is strictly increasing in size and every step has a line height at least
  its own size. Only the scale is asserted monotonic.
- The **role table** is asserted by exact content: each role resolves to its documented family,
  size, weight, line height and tracking. Two roles sharing a size is legal.
- Distinct role sizes number at most the scale length, so a new role cannot smuggle in a new size.
- `grep -rn "text_size(px(" features apps --include="*.rs"` returns zero hits, and a permanent
  guardrail fails the build if it comes back.

## Phase 1 results

All 390 raw font size call sites are gone. `scripts/guardrails/typography-check.mjs` reports 0 raw sizes
in 0 files, and its grandfather list is empty and stays empty.

| Delivered | Where |
| --- | --- |
| Spacing, radius, border, sizing, elevation tokens | `crates/openagent-theme/src/tokens/` |
| Numerical scale and 15 semantic roles | `crates/openagent-theme/src/typography.rs` |
| Bundled Inter and IBM Plex Mono with licence files | `crates/openagent-theme/assets/fonts/` |
| Font registration and name-table tests | `crates/openagent-theme/src/fonts.rs` |
| Development showcase | `crates/openagent-theme/src/showcase.rs`, opened with `OPENAGENT_SHOWCASE=1` |
| Permanent typography guardrail | `scripts/guardrails/typography-check.mjs` |
| Migration codemod | `scripts/migrate/typography-roles.mjs` |

Two corrections were found during implementation. The Inter asset's name table reports `Inter`, not
`Inter Variable`, so that is the registered family. GPUI has no letter spacing property, so
tracking from the upstream role table is not applied.

The applied scale is 10, 11, 12, 13, 14, 16 and 20 px. Off-grid sizes snapped down on a tie.
One call site took a visible change: the welcome hero at 26 and 28 px now sits on the 20 px
heading step.

## Phase 2 results

Implemented in `crates/openagent-theme/src/motion/`. `motion_system.rs` is deleted and its public
surface now re-exports from the new module, so no caller path changed.

| Module | Content |
| --- | --- |
| `spring.rs` | Closed-form spring, all three damping regimes, `SpringPair`, `SpringTrack` |
| `easing.rs` | Cubic-bezier presets, unchanged behaviour |
| `tween.rs` | `Curve`: spring or timed tween |
| `presets.rs` | The nine audited presets, enter and exit, `Preset` enum, duration tiers |
| `identity.rs` | `OwnerId`, `MotionProperty`, `MotionId` |
| `clock.rs` | Monotonic clock, 0.1 s clamp |
| `animator.rs` | Retained identity-keyed animator, cancel, sweep, accounting |
| `transition.rs` | Fade, slide, scale and layout shapes with reduced-motion resolution |
| `presence.rs` | Interruptible enter and exit state machine |
| `reduced.rs` | The single motion preference and its policy |
| `widgets.rs` | The existing GPUI wrappers, migrated to the shared presets |

`scripts/guardrails/motion-check.mjs` bans raw GPUI animation primitives and spring configs in
feature and app crates. The grandfather list is empty.

Measured on this machine with `cargo bench -p openagent-theme --bench motion` (release profile):

| Tracks | Per tick | Per track per tick | Memory per track |
| --- | --- | --- | --- |
| 1 | 10 ns | 10 ns | 88 B |
| 100 | 377 ns | 3 ns | 72 B |
| 1000 | 4 365 ns | 4 ns | 78 B |

The backing map capacity is unchanged across 2 000 ticks after settling, so steady-state ticks do
not reallocate. A counting allocator would need `unsafe`, which the workspace forbids, so the
zero-allocation claim rests on capacity stability rather than a byte counter.

Frames to settle at 60 Hz, measured: instant 15, pop 29, snap 32, morph 33, settle 37, glide 39,
reflow 48, drift 94. A settle is longer than the perceptual duration because the track waits for
both position and velocity to cross the epsilon.

The development showcase gains a second view with preset previews, retargeting, expand and
collapse, and a preference cycle, all driven by the real animator and GPUI's frame loop.

## Phase 2 - Motion engine

`motion/` replaces `motion_system.rs` in place; the old module is deleted once its last caller
moves.

### 2a. Spring, every damping regime

Port `Spring { duration, bounce }` and the closed-form `sample(x0, v0, target, t) -> (value,
velocity)` from `rune-motion/src/spring.rs`. The mapping has three regimes and all three ship:

```text
omega = 2*pi / duration
bounce >= 0 and bounce < 1     zeta = 1 - bounce          underdamped, critically damped at bounce 0
bounce < 0                     zeta = 1 / (1 + bounce)    overdamped
```

The bounce sign may not be collapsed into one formula. An overdamped spring must approach the
target without overshoot, and its closed form uses the hyperbolic branch. Tests assert all three:
overshoot for positive bounce, no overshoot and monotone approach for negative bounce, exact
arrival at bounce 0.

Numerical rules: `try_new` rejects non-finite input and out-of-range `duration` and `bounce`. A
non-finite duration resolves instantly instead of hanging. Sample results are asserted finite.

### 2b. One clock strategy

Closed-form sampling and delta clamping must agree on a single time source, so:

- The animator owns the clock. Callers pass an absolute `now` in seconds from one monotonic source,
  never a per-call delta.
- Delta is derived once per tick as `now - last_now` and clamped to `0.1` s. A clamped frame
  advances the stored time by the clamped amount, so the next frame resumes from that state instead
  of jumping to real time.
- Because sampling is closed form in the elapsed clamped time, a stalled or backgrounded window
  settles instead of exploding.

### 2c. Preset exceptions

The nine upstream pairs, with the exceptions kept rather than smoothed away:

| Preset | Enter | Exit |
| --- | --- | --- |
| `INSTANT` | (0.1, 0.0) | (0.1, 0.0), equal durations |
| `SNAP` | (0.25, 0.0) | (0.2, 0.0) |
| `SETTLE` | (0.3, 0.0) | (0.24, 0.0) |
| `GLIDE` | (0.32, 0.0) | (0.26, 0.0) |
| `REFLOW` | (0.4, 0.0) | (0.32, 0.0) |
| `MORPH` | (0.3, 0.16) | (0.27, 0.08) |
| `POP` | (0.25, 0.15) | (0.2, 0.05) |
| `DRIFT` | (0.85, 0.0) | (0.6, 0.0) |
| `CAMERA` | (1.2, 0.0) | none, `CAMERA` has no exit preset |

An exit defaults to the enter preset only when the table says "none". No rule asserts "the exit is
always faster".

### 2d. Animator identity, cancellation and cleanup

An identity is `(owner, element, property)`. `owner` is a stable scope such as a session id, a
pane id or a window id; `element` is the GPUI `ElementId`; `property` is the animated quantity.
Scoping by owner stops two panes with the same element id from sharing a track, and the property
component stops width and opacity on one element from standing in for each other.

Lifecycle rules:

- **Retarget.** `retarget(identity, target)` keeps current position and velocity. A new target
  never jumps.
- **Cancel.** `cancel(identity)` drops a track immediately, for a closed session or a dismissed
  overlay.
- **Temporarily hidden.** An element that is still owned but not rendered this frame keeps its
  track. Hiding a panel is not destroying it.
- **Virtualized.** `release(identity)` is called by the owner when a list row scrolls out of a
  virtualized window, so the track does not outlive the row.
- **Exiting.** A track that owns a presence exit stays alive until its exit settles, then drops.
  Dropping early is the bug that leaves a panel mid-fade.
- **Idle sweep.** After the above, a track untouched for one full frame is dropped.
- **Accounting.** `len()` and `estimated_bytes()` let tests assert cleanup and memory.

### 2e. Reduced motion

One resolved flag, read by every path. Two outcomes, chosen by what the animation moved:

| Animation kind | Reduced motion result |
| --- | --- |
| Layout change, size, position, expand/collapse | Immediate, no interpolation, no fade |
| Purely visual appearance such as an overlay or a toast | Immediate with an optional short opacity-only fade at the reduced-motion duration |
| Looping or ambient animation | Stops entirely |

A layout change never gains a fade, because a fade on a resizing panel is worse than an instant
resize. Opacity-only fades are opt-in per call site, not the default.

### 2f. Layout transitions in GPUI

GPUI has no layout animation hook, so layout animation is element-level interpolation:

- An animated element reads `(from, to, t)` from the animator and returns an interpolated pixel
  value during layout.
- A paint-level path that relayouts each frame is allowed only for the split pane, and only if it
  holds the frame budget in Phase 9.
- Layout tracks key on the same `(owner, element, property)` identity, so an interrupted resize
  continues instead of restarting.

### 2g. Performance

Budgets are measured in GPUI on this machine. The upstream browser numbers (about 0 bytes per frame
at 1,000 animated values in Chromium) are a direction, not our target, and are never quoted as a
GPUI result.

Acceptance: convergence, retarget continuity, cancellation, hidden and virtualized cleanup, exit
presence, large-delta clamp, non-finite input, all three damping regimes, and "no frames scheduled
after settle".

## Phase 3 results

`crates/openagent-theme/src/components/` now holds the shared primitives. `controls.rs` is deleted
and its `vercel_*` exports are gone.

| Module | Components |
| --- | --- |
| `button.rs` | `button`, `icon_button`, `ButtonVariant` (primary, secondary, ghost, outline, destructive) |
| `badge.rs` | `Badge`, `Keycap`, `StatusIndicator` with tones |
| `feedback.rs` | `EmptyState`, `Progress`, `Spinner` |
| `field.rs` | `Field`, `TextField` |
| `list.rs` | `ListRow`, `Segmented`, `SegmentedItem`, `menu_surface`, `menu_item`, `dropdown_trigger` |
| `surface.rs` | `Divider`, `panel`, `hairline_shadow`, `focus_ring` |
| `mod.rs` | `ControlSize` (24 / 28 / 32 px) |

Migrated callers: 20 `vercel_*` sites across `features/workspace/src/title_bar/controls.rs`,
`features/settings/src/settings_view/{gateway,models,providers}.rs`,
`features/chat/src/model_picker/{mod,popover}.rs` and `apps/desktop/src/dialogs/palette.rs`.

Deferred to a later phase, each with an existing local implementation or no consumer yet:
Checkbox, Switch, Radio, Select, Tabs, Accordion, SplitPane, ContextMenu, Popover, Tooltip,
Dialog, Toast, SearchList, and the `Sheet` and `HoverCard` components.

The showcase gains a components view behind `OPENAGENT_SHOWCASE=components`.

## Phase 3 - Component primitives

A missing named struct does not mean the behaviour is missing. The audit found hand-rolled
equivalents in place of Toast, Badge, Checkbox and others, so each primitive starts with a search
for the existing shape before a new file is written.

One file per primitive. Each takes spacing, radius, elevation, border and type from tokens and
motion from the spring presets.

State split, stated explicitly so it is not argued later:

| Lives in the component | Lives in the feature |
| --- | --- |
| Hover, focus, pressed, open, selected | Session, message, tool call, approval, model, agent |
| Scroll offset, caret, pending validation | Whether an approval is valid, which skill is active |
| Local keyboard navigation inside the surface | Cross-surface commands and their wiring |

Components are not stateless. They own their interaction state. They never own business state.

Accessibility and keyboard, per primitive: a visible focus ring with a token, focus order inside
overlays, `Escape` to dismiss, arrow-key traversal for menus, tabs and lists, a focus restore
target on close, and a keyboard path to every clickable action. `AGENTS.md` window button rules
stay as written.

Deletion: `vercel_button`, `vercel_menu`, `vercel_menu_item`, `vercel_hairline`,
`vercel_focus_ring` and `vercel_dropdown_trigger` are removed in the same change as their last
caller. The guardrail section below makes this checkable.

### Showcase

`components/showcase.rs` renders every primitive and every semantic typography role in one
scrollable window, in both themes, with reduced motion toggled. It is the isolated visual and
interaction harness: primitives are reviewed there before they touch a feature. It is reachable
through a hidden debug route in `apps/desktop`, never through the product UI.

## Phase 4 to 8 - Migration

Order and scope. Each phase is one folder, one commit per subview, and ends green.

| Phase | Folder | Notes |
| --- | --- | --- |
| 4 | `features/chat` | Composer and tool cards first, then reasoning block with spring expand/collapse, then approval card and model picker |
| 5 | `features/workspace` | Title bar, sidebar sections, session rows, footer |
| 6 | `features/inspector` | Files, changes and diff, terminal chrome, overview, worktrees, checkpoints |
| 7 | `features/settings` | Settings sections and the extensions view; heaviest consumer of Phase 3 primitives |
| 8 | `apps/desktop` | Command palette, status bar, dialogs, provider configuration |

Visual design rule. Functionality is preserved exactly. The look may improve where OpenCode
already solved the same problem better: denser rows, a single type role per surface, a consistent
control height, spring expand/collapse, and the reduced-motion fade. Every such change is recorded
in the audit matrix row it came from, and screenshotted before and after.

Deletion is part of each phase. A migrated file may not keep the old look behind a flag.

## Phase 9 - Guardrails, budgets, verification

### Permanent guardrails

Two new checks registered in `scripts/guardrails/run.mjs`, alongside the five that run today.

| Check | Fails on |
| --- | --- |
| `typography-check.mjs` | `text_size(px(`, `text_size(rem(` and `font_size` with a literal inside `features/` and `apps/`; a role name absent from the role table |
| `motion-check.mjs` | `animation_duration` or a literal millisecond duration in a feature crate, and any `animate()` with a hardcoded duration outside `crates/openagent-theme` |

Both follow the existing grandfather pattern: a list of remaining exceptions that may only shrink,
and an error for an entry with no remaining hits. The list goes to zero inside the phase that
migrates the file.

These replace the grep in the acceptance criteria with something a reviewer can rerun.

### Performance budgets

Measured, not asserted.

| Budget | Target | How it is measured |
| --- | --- | --- |
| Idle after settle | zero animation frames scheduled | instrumented animator test in `openagent-theme` |
| Per-frame allocation | zero bytes during a spring tick | counting allocator over a tick loop |
| Store memory | under 200 bytes per active track | `estimated_bytes()` over a filled animator |
| Long transcript streaming | p95 frame time under 16 ms, no frame over 50 ms | frame timing in the showcase and a long-transcript session |
| Settings and inspector list scroll | p95 frame time under 16 ms | same harness |
| Settle frames | a transition reaches rest within its analytic settle time | animator test |

The upstream reference point from the audit: 1,000 animated values at about 0 bytes per frame.

### Verification

- `cargo test -j 1 --workspace`, `cargo clippy -j 1 --workspace --all-targets`,
  `node scripts/guardrails/run.mjs` including the two new checks.
- Light and dark screenshots of every changed view, before and after each folder.
- Reduced-motion pass over the showcase and the migrated folders.
- Keyboard-only pass over every new primitive and every migrated overlay.

## Risks

| Risk | Mitigation |
| --- | --- |
| Typography sweep changes density the user did not ask for | One folder per commit, before and after screenshots, off-grid sizes are the only visible change |
| A large-delta stall makes a spring jump | Delta clamp and resume-from-clamped state, with a test |
| Animation state leaks when a view unmounts | Idle drop plus explicit cancel, exposed through `len()` and asserted |
| Motion engine keeps GPUI frames scheduled | Settle detection is a test |
| `openagent-theme` grows into a second app | Primitives own interaction state only; business state stays in features |
| Showcase drifts from the components it shows | The showcase is the visual review gate for every primitive |
| Font assets bloat the binary | Decision deferred to Phase 1 with the 1.1 MB cost in hand |
| Upstream code is a different renderer | Audit classifies every row; nothing is transcribed without a rewrite |
