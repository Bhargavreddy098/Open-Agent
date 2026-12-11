# Desktop visual review

**Visual approval status: APPROVED (2026-12-09).** The owner reviewed the six [native-adapted comparison captures](#comparison-captures) and approved `VDR-01`–`VDR-06`. This is visual approval only: `T027` native functional and accessibility verification remains mandatory and cannot be satisfied by static screenshots.

**Required before production UI edits:**
1. Regenerate planning (`research.md`, `plan.md`, `data-model.md`, `contracts/presentation.md`, `quickstart.md`, `tasks.md`) via `/speckit-plan` and `/speckit-tasks` to adapt [preview.html](preview.html) natively to Tauri (excluding the browser mockup outer frame) with OpenAgent's [Logo.svg](../../assets/Logo.svg) and representative OpenAgent data.
2. Produce new native-adapted Chat and Settings comparison screenshots at `1280×720` and `1440×900` against measurable visual tolerances.
3. Record all WCAG 2.2 AA contrast adjustments (`#6d6d6b` on `#eae9e7`, `#939391` placeholder, `#858583` running label, `#eae9e7`/`#e8e7e5` interactive control borders) and native adaptations in an explicit **Visual Deviation Register**.
4. Obtain explicit reviewer approval of both new native-adapted previews here before modifying production UI.
5. Record the final read-only `/speckit-analyze` gate verdict (`T007`) and evidence references below (and in [docs/architecture-coverage.md](../../docs/architecture-coverage.md#008-desktop-brand-foundation)) after Gates 1–2 (`T004`–`T006`) complete and before `T008` starts.

## Pre-Implementation Gate Verification Log (`T007`)

| Gate Step | Scope | Verdict | Evidence Reference |
|---|---|---|---|
| `T004`–`T005` (Native Baseline) | Windows `0xc5585011` unblock & `1280×720` WebView2 `baseline p95` | Blocked on profiling privilege | [baseline.md](baseline.md) |
| `T006` (Native Previews & VDR) | Chat (`240px`/`52px`) & Settings previews + `VDR-01`–`VDR-06` | Decisions accepted (`D1`–`D7`); capture sign-off pending | [Comparison captures](#comparison-captures) and [deviation register](#visual-deviation-register) |
| `T007` (Post-Gate `/speckit-analyze`) | Final read-only consistency review after `T004`–`T006` | Pending (`T004`–`T006` open) | [docs/architecture-coverage.md](../../docs/architecture-coverage.md#008-desktop-brand-foundation) |

## Resolved design decisions (2026-12-09)

Seven review findings were raised against the native-adapted previews. All seven are decided and binding for implementation.

| ID | Finding | Decision |
|---|---|---|
| `D1` | Settings form measured 576 px, requirement said 640 px max | The **820 px Settings container wins**. 640 px is a maximum, not a fixed width; 576 px beside the 220 px roster and 24 px gap is acceptable. Responsive stacking is allowed when width or 200% text demands it. Models, Plugins and Sidecar remain **exclusively** inside Settings. |
| `D2` | 220 px rail unreachable at 1280/1440 | Approved as **responsive behavior below the 1050 px breakpoint**, not a manually selectable state. Expanded `240 px`, intermediate `220 px`, collapsed `52 px`. |
| `D3` | Preview only styled `a:focus-visible` | Astryx `focus-visible` indicators are required on **all** interactive controls — inputs, tabs, buttons, model selectors, composer. Required indicators must reach **≥ 3:1** against adjacent surfaces. |
| `D4` | Send/Stop was an anchor with a `title` | Send and Stop must be **real accessible React/Astryx buttons**, never anchors, in the same anchored 30×30 px circular slot. Streaming cancellation, `Escape`, duplicate-cancellation prevention, partial-response preservation, draft continuity and terminal-state restoration must be **functionally verified**; static approval does not cover this. |
| `D5` | Collapsed brand stacked logo above toggle | **Approved**: original logo above the collapse/expand toggle, with consistent alignment, accessible hit areas and keyboard focus. The toggle stays **exclusively** inside the sidebar header. |
| `D6` | Preview set in Arial | **Prioritize fidelity to `preview.html`** using Arial, Helvetica, or an explicitly documented licensed metrically compatible alternative. Do not silently fall back to old product typography if it changes the reference appearance. Document the final stack and verify text metrics. |
| `D7` | Status pill was preview-only | Implement the compact reference-style pill inside the 46 px header using `#f3f3f2` / `#626260`. It must derive from **actual existing runtime state** with no simulated execution status and no duplicate state ownership, using Astryx-supported presentation plus non-colour cues. |

Decision records are design approval only. `T027` native functional and accessibility verification remains mandatory and cannot be satisfied by screenshots.

## Comparison captures

These captures render a standalone native-layout mockup in gstack Chromium at 100% text. They use sample OpenAgent data and represent the proposed layout. Native WebView2 and assistive-technology verification are tracked in T027.

| Surface | Preview | 1280×720 | 1440×900 | Decision | Reviewer | Decision date |
|---|---|---|---|---|---|---|
| Chat, expanded | [Open preview](native-preview.html?view=chat) | [Screenshot](native-preview-chat-1280x720.png) | [Screenshot](native-preview-chat-1440x900.png) | Pending | — | — |
| Chat, collapsed | [Open preview](native-preview.html?view=collapsed) | [Screenshot](native-preview-collapsed-1280x720.png) | [Screenshot](native-preview-collapsed-1440x900.png) | Pending | — | — |
| Settings, Models | [Open preview](native-preview.html?view=settings) | [Screenshot](native-preview-settings-1280x720.png) | [Screenshot](native-preview-settings-1440x900.png) | Pending | — | — |

All six captures reference [preview.html](preview.html) and the [Visual Deviation Register](#visual-deviation-register). Browser measurements at both sizes show a 240 px expanded rail, 52 px collapsed rail, 12 px panel radius, 46 px content header, 87 px Chat composer, and 30 px Send/Stop slot, with no horizontal page overflow. At 1440×900 the Chat measurements also showed 6 px panel insets, an 820 px thread, a 30.5 px navigation row and identical Send and Stop slot positions and dimensions.

## Visual Deviation Register

| ID | Surface or token | Reference value | Comparison value | Category | Rationale | Decision | Capture approval |
|---|---|---|---|---|---|---|---|
| VDR-01 | Desktop frame | Outer mockup margins and clipped right edge | Flush `#f5f4f2` rail and inset `#fdfdfd` panel with 6 px top, right, and bottom margins, 12 px radius, and full border | Native window adaptation | Fits the desktop client viewport and preserves the layered panel. | Accepted | **Approved 2026-12-09** |
| VDR-02 | Identity and copy | Reference workspace brand, icon, and content | OpenAgent and the emblem cropped from [Logo.svg](../../assets/Logo.svg), with a representative agent run and provider settings | Brand preservation | Shows product identity and supported workflows in context. | Accepted | **Approved 2026-12-09** |
| VDR-03 | Control borders | Light `#eae9e7` and `#e8e7e5` borders | `#93928e` at 3.11:1 on white and 3.06:1 on `#fdfdfd`. White replaces `#fafaf9` inside the model chip. `#8d8c88` is reserved for controls on `#f5f4f2` at 3.06:1. Decorative dividers retain their reference values. | WCAG contrast | Visible control boundaries meet 3:1 against adjacent fills. **Recomputed: 3.114:1 white, 3.062:1 `#fdfdfd`, 3.038:1 `#f5f4f2`.** | Accepted | **Approved 2026-12-09** |
| VDR-04 | Muted text | Selected `#6d6d6b`, placeholder `#939391`, running text `#858583` | `#626260` at 5.04:1 on `#eae9e7`, 6.11:1 on white, and 6.01:1 on `#fdfdfd` | WCAG contrast | Maintains readable normal text across these fills. **Recomputed: 5.12:1 `#eae9e7`, 6.18:1 white.** | Accepted | **Approved 2026-12-09** |
| VDR-05 | Streaming Stop | Inline Stop in the transcript with inactive Send | The 30×30 px composer slot swaps between Send and Stop. The transcript status is text with a dot. | Native window adaptation | Keeps Stop anchored while the transcript scrolls. Per `D4`, Send/Stop are real buttons and `Escape` plus cancellation semantics are verified in the app, not by static capture. | Accepted | **Approved 2026-12-09** |
| VDR-06 | Reference-only controls | Team menu, notification bell, Actions queue, chat history, help link, attachment buttons, fabricated report steps | New Chat, Settings, and an example completed `fixture_echo` call from the existing agent test fixture | Absent scope exclusion | Keeps the comparison within supported OpenAgent surfaces. | Accepted | **Approved 2026-12-09** |

Capture approval was granted by the owner on 2026-12-09 for the six `native-preview-*.png` captures after review. This is visual approval only; it does not constitute functional or accessibility verification.

## Superseded preview captures

| Surface | Compact (`1280×720`) | Standard (`1440×900`) | Status |
|---|---|---|---|
| Chat (Superseded) | `chat-1280x720.png` *(removed/stale)* | `chat-1440x900.png` *(removed/stale)* | **Invalidated (2026-12-09)** |
| Settings (Superseded) | [settings-1280x720.png](settings-1280x720.png) *(stale)* | [settings-1440x900.png](settings-1440x900.png) *(stale)* | **Invalidated (2026-12-09)** |

*(Historical note: the stale captures above tested the superseded Parchment/Ink HTML layout; their contrast numbers and measurements no longer apply to the revised `#eeedeb` / `#f5f4f2` / `#fdfdfd` / `#171717` / `#6654a0` reference.)*

## Mandatory native accessibility and release verification (Preserved)

| Criterion | Implementation task | Mandatory release evidence |
|---|---|---|
| `SC-001` / `SC-002` | Use documented `@astryxdesign/core/*` controls with associated labels/descriptions. Verify every required control boundary and `focus-visible` indicator at `≥ 3:1`, large text at `≥ 3:1`, and normal text at `≥ 4.5:1`. Inspect native launcher/taskbar icon at smallest shipped size (`Logo.svg`). | Record rendered state contrast pairs, comparison screenshots at `1280×720` and `1440×900`, Visual Deviation Register sign-off, and packaged icon check. |
| `SC-002` | Exercise tab order, sidebar collapse (`240px`/`220px`/`52px`), active/disabled states, model picker navigation, `Escape` dismissal, `AlertDialog` focus containment, and focus restoration across Chat ↔ Settings. Verify nominal dimensions expand without clipping at `200%` text. | Complete model selection, composition, cancellation, and settings return by keyboard alone and screen reader / assistive technology at `1280×720` and `1440×900` (`100%` and `200%` text). |
| `SC-002` / `SC-003` | Test `prefers-reduced-motion: reduce` and bounded status announcements (`StatusDot` / `Banner` / live region) without per-token speech floods. | Native reduced-motion and assistive-technology run during streaming, error, and cancellation. |
| `SC-003` / `SC-004` / `SC-005` | Verify scroll and composer reachability with long transcripts/code/paths and confirm native latency `≤ min(100 ms, baseline p95 × 1.10)`, input order, terminal event, and cleanup. | Link traces, pre-merge checks, and measured results to [docs/architecture-coverage.md](../../docs/architecture-coverage.md#008-desktop-brand-foundation) before release. |
