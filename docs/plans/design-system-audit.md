# Design system and motion audit

Phase 0 deliverable. Source-level audit of the two upstream references, pinned to exact commits,
mapped onto this codebase. No production application files were modified.

## Pinned sources

| Reference | Repository | Commit | Date | Licence |
| --- | --- | --- | --- | --- |
| OpenCode | `https://github.com/anomalyco/opencode.git` | `5e7e3c7bf571d0b4070c1e90b1548ac7abf0c6e7` | 2026-12-25 | MIT |
| Rune | `https://github.com/anomalyco/rune.git` | `fe9b5cfd5409a32d66958d3ecad4645197ae2c75` | 2026-12-23 | MIT |

Cloned to `.audit-ref/` (git-ignored). Re-verify before Phase 1 starts; both are working arrays.

Important structural finding. `opencode/packages/desktop` is a Rust workspace with `crates/` and
`features/`, the same shape as this repo, and `AGENTS.md` here is derived from its rulebook. But
its renderer is Rune (`crates/opencode-ui` depends on `rune`, `rune-kit`, `rune-theme-opencode`),
not GPUI. So the desktop Rust code is structurally informative, and never drop-in portable.

The reference browsers (`packages/ui/src`, Solid + Tailwind) hold the design language. Rune holds
the motion runtime.

## Classification

| Class | Meaning |
| --- | --- |
| 1 | Directly portable, code drops in with a rename |
| 2 | Needs GPUI adaptation, logic ports, rendering rewritten |
| 3 | Native reimplementation, upstream is a different renderer or has no Rust analogue |
| 4 | Already implemented locally, migrate to tokens instead of extracting |
| 5 | Not worth extracting |

## A. Typography and tokens (OpenCode)

### A1. Numerical type scale

Source: `packages/ui/src/styles/theme.css` (lines 1-24), `packages/ui/src/styles/tokens/theme.css`
(lines 141-143), `packages/ui/src/styles/tailwind/index.css` (lines 27-72).

Measured values from source.

| Token | Upstream name | Value |
| --- | --- | --- |
| Font family UI | `--font-family-sans` | `"Inter", ui-sans-serif, system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif` |
| Font family mono | `--font-family-mono` | `"OpenMono", ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, "Liberation Mono", "Courier New", monospace` |
| Sizes | `--font-size-small` / `base` / `large` / `x-large` | 13 / 14 / 16 / 20 px |
| Weights | `--font-weight-regular` / `medium` / `bold` | 440 / 530 / 670 (variable-font axis values) |
| Line heights | `--line-height-normal` / `large` / `x-large` / `2x-large` | 130% / 150% / 180% / 200% |
| Line heights (px) | `--line-height-tight` / `compact` / `base` | 12 / 16 / 20 px |
| Tracking | `--letter-spacing-normal` / `tight` / `tightest` | 0 / -0.16 / -0.32 |
| Spacing step | `--spacing` | 0.25rem (4 px) |
| Radius | `--radius-xs` / `sm` / `md` / `lg` / `xl` | 2 / 4 / 6 / 8 / 10 px |
| Session column | `--container-session` | 744 px default, 488 px focused, 1000 px wide |

Class **2**, target `crates/openagent-theme/src/tokens/`. We keep our own colour layer; only the
numeric scale, radius, spacing and elevation carry over.

### A2. Semantic typography roles

Source: `packages/ui/src/styles/utilities.css` (lines 21-93). Eight roles, each binding family,
size, weight, line height and tracking in one place. This is the separation between the numerical
scale and the role layer that the plan needs.

| Role | Family | Size | Weight | Line height | Tracking |
| --- | --- | --- | --- | --- | --- |
| `text-12-regular` | sans | 13 | 440 | 150% | normal |
| `text-12-medium` | sans | 13 | 530 | 150% | normal |
| `text-12-mono` | mono | 13 | 440 | 150% | normal |
| `text-14-regular` | sans | 14 | 440 | 150% | normal |
| `text-14-medium` | sans | 14 | 530 | 150% | normal |
| `text-14-mono` | mono | 14 | 440 | 150% | normal |
| `text-16-medium` | sans | 16 | 530 | 180% | tight |
| `text-20-medium` | sans | 20 | 530 | 180% | tightest |

Note two roles share a size with different weights, and every role binds its own line height. Any
local acceptance test that asserts strictly increasing sizes across roles would fail on upstream's
own table. The test moves to the numerical scale only.

Class **2**, target `crates/openagent-theme/src/typography.rs`.

### A3. Font assets

Source: `rune/themes/opencode/assets/fonts/`, `rune/THIRD_PARTY_NOTICES.md`.

| File | Bytes | Licence file present |
| --- | --- | --- |
| `InterVariable.ttf` | 874 708 | `Inter-LICENSE.txt` |
| `IBMPlexMono-Regular.ttf` | 155 940 | `IBMPlexMono-LICENSE.txt` |
| `IBMPlexMono-Medium.ttf` | 156 996 | `IBMPlexMono-LICENSE.txt` |

Both families are SIL Open Font License 1.1, and the licence text ships beside them. Note the
upstream mono stack names `OpenMono` in CSS while the bundled asset is IBM Plex Mono. Class **2**,
target `crates/openagent-theme/assets/fonts/`. Decision deferred to Phase 1: adopt the assets or
keep the system stack. Adopting adds about 1.1 MB to the binary, which is measurable.

### A4. Markdown and code typography

Source: `packages/ui/src/styles/theme.css` (lines 333-346 and the dark block at 604+). Upstream
defines a markdown palette (`--markdown-heading`, `--markdown-text`, `--markdown-link`,
`--markdown-code`, `--markdown-block-quote`, `--markdown-emph`, `--markdown-strong`,
`--markdown-code-block` and four more) but no separate markdown type scale. Markdown uses the same
roles as body copy.

Class **4** for the palette idea, our colour layer owns the values. Target
`crates/openagent-theme/src/lib.rs` colour tokens plus role usage inside
`features/chat/src/streaming_markdown.rs`, which currently picks its own sizes.

### A5. Local typography drift

Measured on this checkout before any change.

| Metric | Value |
| --- | --- |
| `text_size(px(...))` call sites in `features/` and `apps/` | 390 |
| Distinct font sizes in use | 14 |
| Off-grid sizes in use | `11.5`, `10.5`, `12.5`, `9.5`, `13.5` |
| Most common sizes | 12 (128 sites), 11 (74), 13 (50), 11.5 (47), 10.5 (38), 10 (26) |

Upstream uses four sizes and eight roles. This codebase uses fourteen sizes and no roles.

## B. Motion (Rune)

`crates/rune-motion` is 43 242 lines across 34 modules. This is a complete animation runtime for a
custom renderer, keyed by `NodeId` and `PropId`, driven by a `Scene` that owns layout, presence and
transitions. Porting the crate is not the plan. Porting four files is.

### B1. Spring integrator

Source: `rune/crates/rune-motion/src/spring.rs`, `pub struct Spring { pub duration: f32, pub bounce: f32 }`.

Measured formulas from source.

```text
ω = 2π / duration        stiffness k = ω²      (mass 1)
ζ = 1 − bounce           (bounce ≥ 0, underdamped or critical)
ζ = 1 / (1 + bounce)     (bounce < 0, overdamped)
```

| Symbol | Meaning |
| --- | --- |
| `Spring::try_new(duration, bounce)` | Rejects duration outside `[1e-6, 1e4)` and bounce outside `(-1, 1)` |
| `Spring::try_from_stiffness_damping(stiffness, damping, mass)` | Converts from physics parameters through `omega/(2(zeta*omega))` in `f64` |
| `Spring::sample(x0, v0, target, t) -> (f32, f32)` | Closed form for every damping regime, returns value and velocity |
| `Spring::settling_duration(epsilon)` | Analytic settle time, no simulation |
| `SpringTrack::at_rest(value)` / `retarget(now, target, spring, eps)` / `sample(now) -> (f32, f32, bool)` | Track that keeps position and velocity across a retarget and reports settled |

Class **2**. The math ports with a rename. Target `crates/openagent-theme/src/motion/spring.rs`.

Why the closed form matters for us. A closed-form sampler is exact at any `t`, so variable frame
timing cannot make a spring drift or explode. That answers the numerical stability requirement
without an adaptive substep loop.

### B2. Motion presets

Source: `rune/crates/rune-motion/src/tokens.rs`.

| Preset | `Spring::new(duration, bounce)` | Enter pair |
| --- | --- | --- |
| `INSTANT` | (0.1, 0.0) | `INSTANT_EXIT` (0.1, 0.0) |
| `SNAP` | (0.25, 0.0) | `SNAP_EXIT` (0.2, 0.0) |
| `SETTLE` (alias `DEFAULT`) | (0.3, 0.0) | `SETTLE_EXIT` (0.24, 0.0) |
| `GLIDE` | (0.32, 0.0) | `GLIDE_EXIT` (0.26, 0.0) |
| `REFLOW` (alias `CALM`) | (0.4, 0.0) | `REFLOW_EXIT` (0.32, 0.0) |
| `MORPH` | (0.3, 0.16) | `MORPH_EXIT` (0.27, 0.08) |
| `POP` (alias `PLAYFUL`) | (0.25, 0.15) | `POP_EXIT` (0.2, 0.05) |
| `DRIFT` (alias `SLOW`) | (0.85, 0.0) | `DRIFT_EXIT` (0.6, 0.0) |
| `CAMERA` | (1.2, 0.0) | none |

Also `CSS_ENTER = Tween { duration: 0.15, easing: ENTER }`, `CSS_EXIT = Tween { duration: 0.11,
easing: EXIT }`, and `REDUCED_FADE` as the reduced-motion replacement curve.

Class **2**. Target `crates/openagent-theme/src/motion/presets.rs`. Every enter has a shorter exit,
which is the detail worth keeping.

### B3. Retargeting, cancellation and cleanup

Source: `rune/crates/rune-motion/src/store.rs` (735 lines), `src/animated.rs`, `src/scene.rs`.

| Upstream symbol | Behaviour | Class |
| --- | --- | --- |
| `AnimationStore::animate(node, prop, target, anim)` | Sets a target on a `(NodeId, PropId)` lane | 2 |
| `AnimationStore::tick_at(t)` / `tick()` | Struct-of-arrays tracks, zero allocation per frame | 2 |
| `Animated::retarget(target, now)` | Keeps current value and velocity | 2 |
| `Animated::release(velocity, target, curve, now)` | Handoff to a fling or decay curve | 3 |
| `Animated::is_settled(now)` / `settle_time()` | Analytic, no polling loop | 2 |
| `AnimationStore::is_active(track)` | Cancellation and cleanup source of truth | 2 |
| `AnimationStore::estimated_bytes()` / `track_len()` | Memory accounting for the store | 2 |
| `Scene::unmount` presence | Exits stay mounted until settled, then drop | 3 |
| `Choreography` / `Stagger` / `PhaseAnimator` | Sequenced, staggered and phased animation | 3 |
| `Clock` with `set_scale`, `pause`, `resume` | Time source independent of frame rate | 2 |
| `MotionTrace` | Motion lint over recorded traces | 5 for now |
| `VelocityTracker`, `rubber_band`, `project` | Gesture physics | 5, no gesture surface yet |

GPUI difference. Rune addresses tracks by `NodeId` from its own scene graph. GPUI elements are
rebuilt every frame, so a stable identity has to come from us. The animator keys on an explicit
identity value supplied by the caller and the caller keeps it stable, the way
`gpui::ElementId` already works. An animator entry with no owner for one frame is dropped, which
is the cleanup path.

### B4. Numerical robustness evidence

Source: `rune/crates/rune-motion/src/numerical_tests.rs` (13 tests, 750+ lines).

Test names are the contract: non-finite and degenerate tweens settle cleanly, non-finite durations
are instant, clocks and wide-angle trig stay finite, delay rebase ignores non-finite offsets,
pixel scale and epsilon guard extremes. Class **2**, and these become our test list in
`motion/spring.rs` and `motion/animator.rs`.

### B5. Layout transitions

Source: `rune/crates/rune-motion/src/scene.rs` `LayoutAnim`, `Transition`, `Presented`.

Rune animates layout by interpolating edges in its own scene graph. GPUI has no layout animation
hook: a changed `Styled` value is laid out fresh on the next frame. Two usable strategies:

1. **Element-level interpolation.** Wrap the animated quantity in a small element that reads
   `(from, to, t)` from the animator and returns the interpolated pixel value during layout. Works
   for widths, heights, offsets and opacities, and is what Phase 2 ships first.
2. **Paint-level interpolation.** For split panes and the sidebar, animate the resize handle's
   reported size and let relayout happen each frame. Cheaper to write, costs a relayout per frame.

Strategy 1 is the default; strategy 2 is allowed only for the split pane and only behind a
measured frame budget. `Transition` classes worth porting as naming: `opacity`, `slide`,
`move_edge`, `push`, `scale`, `asymmetric`, plus the asymmetric enter/exit durations in B2.
Class **2**.

### B6. Reduced motion

Source: `rune/crates/rune-motion/src/store.rs` (`set_reduced_motion`, `reduced_motion`),
`packages/ui/src/motion/reduced.ts`, `packages/ui/src/styles/tailwind/index.css`
(`motion-reduce`, `motion-safe` variants over a `:root[data-motion="reduce"]` attribute).

Both references implement reduced motion as one resolved flag that every animation consults, and
both substitute a fade for a spring rather than deleting the transition. Our `motion_preference()`
in `motion_system.rs` already resolves it. The change is to make every new spring path consult it
and substitute `REDUCED_FADE`. Class **2**.

### B7. Browsers' motion layer (OpenCode)

Source: `packages/ui/src/motion/`.

| File | Lines | Content |
| --- | --- | --- |
| `spring.ts` | 125 | `Spring.fromDuration` with `omega = 2π/duration`, `zeta = 1 − bounce`, `step(dt)` clamps `dt` to 0.1 |
| `core.test.ts` | 328 | Spring, loop and slider tests |
| `reduced.ts` | 66 | `prefersReducedMotion`, `observeReducedMotion` |
| `loop.ts` | 139 | One shared rAF loop, `add(job) -> cancel` |
| `velocity.ts` | 46 | `VelocityTracker` |
| `slider.ts` | 45 | Slider spring tuning |
| `solid.ts` | 309 | Framework bindings, not applicable |
| `waapi.ts` | 89 | Web Animations API, not applicable |

Vendored from `@problems/motion` commit `873f5d5` per its README. The `dt` clamp of 0.1 s in
`step` is the large-delta answer upstream chose for a frame loop.

Measured performance claim from that README, used as our budget source: 1,000 animated values
allocate about 0 bytes per frame during `rAF` steps, 8.5 KB per frame averaged across 250 ms of
target updates at 1,000 elements, and 58 KB per frame when formatting 1,000 CSS transform strings.

Classes: `spring.ts` and `reduced.ts` **2**, `loop.ts` **2**, `solid.ts` and `waapi.ts` **5**.

## C. Components

Local state column: `no` means the component is currently absent from this codebase.

| Component | Upstream source | Local equivalent | Class | Target |
| --- | --- | --- | --- | --- |
| Button | `packages/ui/src/actions/button/button.tsx` | `openagent-theme/src/controls.rs` (`vercel_button`) | 4 | Migrate to tokens, rename, delete `vercel_*` |
| Text field | `packages/ui/src/components/text-field.tsx` | composer input, settings fields | 4 | `components/input.rs` |
| Textarea | `packages/ui/src/forms/textarea` | composer | 4 | `components/textarea.rs` |
| Select | `packages/ui/src/forms/select` | hand-rolled in settings | 3 | `components/select.rs` |
| Menu | `packages/ui/src/navigation/menu` | `controls.rs` (`vercel_menu`) | 4 | `components/menu.rs` |
| Context menu | `packages/ui/src/components/context-menu.tsx` | none | 3 | `components/context_menu.rs` |
| Popover | `packages/ui/src/components/popover.tsx` | none | 3 | `components/popover.rs` |
| Tooltip | `packages/ui/src/overlays/tooltip` | scattered, 3 files | 4 | `components/tooltip.rs` |
| Dialog | `packages/ui/src/overlays/dialog` | `apps/desktop/src/dialogs/` | 4 | `components/dialog.rs` |
| Hover card | `packages/ui/src/components/hover-card.tsx` | none | 3 | Defer |
| Sheet | `opencode-ui` `sheet.rs` | none | 3 | Defer |
| Tabs | `packages/ui/src/navigation/tabs` | none | 3 | `components/tabs.rs` |
| Segmented control | `packages/ui/src/navigation/segmented-control` | none | 3 | `components/segmented.rs` |
| Accordion | `packages/ui/src/data-display/accordion` | none | 3 | `components/accordion.rs` |
| Sticky accordion header | `packages/ui/src/components/sticky-accordion-header.tsx` | none | 3 | Defer |
| Badge | `packages/ui/src/data-display/badge` | none | 3 | `components/badge.rs` |
| Checkbox | `packages/ui/src/forms/checkbox` | none | 3 | `components/checkbox.rs` |
| Switch | `packages/ui/src/forms/switch` | scattered, 5 files | 4 | `components/switch.rs` |
| Radio | `packages/ui/src/forms/radio` | settings | 4 | `components/radio.rs` |
| Search list / typeahead | `packages/ui/src/forms/search-list`, `forms/typeahead` | command palette | 4 | `components/search_list.rs` |
| Resize handle | `packages/ui/src/components/resize-handle.tsx` | inspector split | 4 | `components/split_pane.rs` |
| Scroll view | `packages/ui/src/components/scroll-view.tsx` | GPUI native scroll | 5 | Use GPUI scroll |
| Spinner | `packages/ui/src/components/spinner.tsx` | `openagent-theme/src/motion.rs` | 4 | `components/spinner.rs` |
| Progress | `packages/ui/src/components/progress.tsx` | one file | 4 | `components/progress.rs` |
| Toast | `packages/ui/src/feedback/toast` | none | 3 | `components/toast.rs` |
| Empty state | none at that path, see feedback | none | 3 | `components/empty_state.rs` |
| Text reveal | `packages/ui/src/components/text-reveal.tsx` | `openagent-theme/src/reveal.rs` | 4 | Migrate to tokens |
| Typewriter | `packages/ui/src/components/typewriter.tsx` | `reveal.rs` | 4 | Fold into reveal |
| Thinking heading | `packages/ui/src/components/thinking-heading.lab.tsx` | `openagent-theme/src/verbs.rs` | 4 | Migrate to tokens |
| Truncated text | `packages/ui/src/components/truncated-text.tsx` | ad hoc | 2 | `components/text.rs` |
| Collapsible | `packages/ui/src/components/collapsible.tsx` | reasoning block | 4 | Spring expand/collapse |
| List / list row | `packages/ui/src/components/list.tsx` | settings rows, session rows | 4 | `components/list_row.rs` |
| Card | `packages/ui/src/components/card.tsx` | `card_surface` token | 4 | `components/card.rs` |
| Divider | `packages/ui/src/layout/divider` | `vercel_hairline` | 4 | Migrate |
| Keybind / keycap | `packages/ui/src/data-display/keybind`, `opencode-ui` `keycap.rs` | shortcut hints | 4 | `components/keycap.rs` |
| File icon | `packages/ui/src/components/file-icon.tsx` | `openagent-theme/src/icons.rs` | 4 | Migrate |
| Provider icon | `packages/ui/src/components/provider-icon.tsx` | settings providers | 4 | Keep local |
| App icon | `packages/ui/src/components/app-icon.tsx` | `openagent_mark` | 4 | Keep local |

Coding-assistant components. All present locally, derived from `opencode/packages/desktop/features/`.
These are class **4**: the plan migrates them onto tokens and primitives, it does not extract them.

| Component | Upstream feature crate | Local file |
| --- | --- | --- |
| Composer | `features/composer-input` | `features/chat/src/composer/render.rs` |
| Message parts | `crates/session-view` | `features/chat/src/chat_view/message_parts.rs` |
| Streaming markdown | `rune-markdown` consumer | `features/chat/src/streaming_markdown.rs` |
| Reasoning block | `crates/session-view` | `features/chat/src/reasoning_block.rs` |
| Tool cards | `crates/session-view` | `features/chat/src/tool_cards/` |
| Approval card | `crates/opencode-ui` dialog | `features/chat/src/approval_card/` |
| Model selector | `crates/opencode-pickers` | `features/chat/src/model_picker/` |
| Session rows | `features/history` | `features/workspace/src/sidebar/session_rows.rs` |
| File mentions | `features/mentions` | composer |
| Command palette | `crates/opencode-ui` `palette.rs` | `apps/desktop/src/dialogs/palette.rs` |
| Diff viewer | `crates/opencode-code-view` | `features/inspector/src/inspector_view/changes.rs` |
| Terminal surface | `crates/terminal`, `features/terminal-surface` | `features/inspector/src/inspector_view/terminal.rs` |
| Settings controls | `features/settings` | `features/settings/src/settings_view/` |
| File tree | `features/files` | `features/inspector/src/inspector_view/files.rs` |

## D. Dependency analysis

| Fact | Consequence |
| --- | --- |
| `opencode-ui` depends on `rune`, `rune-kit`, `rune-theme-opencode` | Its Rust components cannot be copied; only their structure informs ours |
| Rune motion is keyed by `NodeId` in a custom scene | We supply identity from GPUI `ElementId` instead |
| `features/*` may depend only on `gpui-kit`, `openagent-protocol`, `openagent-theme`, `serde_json` | All primitives go in `openagent-theme` |
| GPUI has no layout animation hook | Layout transitions use element-level interpolation |
| Upstream fonts are OFL 1.1 with licence files | Adopting them is legal, costs about 1.1 MB |

## D2. Phase 1 verification results

Measured during implementation, against the real assets and the real GPUI build.

| Check | Result |
| --- | --- |
| `InterVariable.ttf` name table family | `Inter`, not `Inter Variable`. Registered as `Inter` |
| `IBMPlexMono-Regular.ttf` family | `IBM Plex Mono` |
| `IBMPlexMono-Medium.ttf` family | typographic family `IBM Plex Mono`, subfamily `Medium` |
| Bundled asset bytes | 1 187 644 for the three faces plus two licence texts |
| GPUI letter spacing | absent. `Styled` has `font_family`, `text_size`, `line_height`, `font_weight` and no tracking property, so upstream tracking values are not applied |
| GPUI font weight | `FontWeight(pub f32)`, so 440, 530 and 670 are expressible. Actual instance selection depends on the variable axis in the shaper |
| Raw font size call sites before | 390 in 57 files |
| Raw font size call sites after | 0 in 0 files |

## D3. Phase 2 verification results

| Check | Result |
| --- | --- |
| Motion modules | `spring`, `easing`, `tween`, `presets`, `identity`, `clock`, `animator`, `transition`, `presence`, `reduced`, `widgets` |
| Legacy `motion_system.rs` | Deleted, public surface re-exports from `motion/` |
| Motion tests in the theme crate | 70 total, all passing |
| Guardrail | `motion-check.mjs`, 0 raw animation calls in 110 feature and app files |
| Simulation in the spring | Closed form for under, critical and over damped; no substep loop |
| Frame-rate independence | Sampling compared at equal elapsed time for 30, 60, 120 and 144 Hz |

## E. Gaps this audit closes

1. Typography is two layers: four sizes plus eight roles, and a role may share a size.
2. Motion needs an identity keyed animator, not per-element objects baked into GPUI state.
3. Rune answers numerical stability with a closed form, and large deltas with a 0.1 s clamp.
4. Reduced motion substitutes a fade, it does not remove the transition.
5. Most coding-assistant components already exist here. The real work is token migration plus
   about a dozen missing primitives.
