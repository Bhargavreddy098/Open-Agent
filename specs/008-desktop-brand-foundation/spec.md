# Feature Specification: OpenAgent desktop brand foundation

**Feature ID** 008-desktop-brand-foundation · **Created** 2026-12-09 · **Status** Draft

## Clarifications

### Session 2026-12-09

- Q: What defines an acceptable visual match for this release? → A: The supplied typography and shadow tokens are canonical. Choose visually compatible, licensed substitutes for unavailable proprietary fonts during planning. Obtain approval of representative chat and settings previews before implementation.
- Q: How much slower may the desktop become at showing a user's input during streaming? → A: Release p95 input-to-visible-render latency must be at most 110% of baseline and at most 100 ms, with zero dropped keystrokes, UI freezes or interruptions to active streaming.

## User Scenarios & Testing

### Story 1 — Recognize OpenAgent and begin work (P1)

A developer recognizes the app in the desktop launcher and finds their session, composer and model controls on launch. This is the first usable slice. Independently test by opening a fixture workspace from the branded shell icon.

1. Given a supported desktop, when the developer launches OpenAgent, the shell icon and in-app mark preserve the same silhouette and proportions.
2. Given a light-theme session, when the developer moves between chat and settings, surfaces, primary actions and selection use consistent meanings and the draft survives.

### Story 2 — Follow and stop a running agent (P1)

A developer can distinguish generated text, technical output, progress and failure while work is active. Independently test with a deterministic streamed conversation and cancellation.

1. Given a running response, when a developer resizes the window or visits settings and returns, the transcript advances in order and stop remains reachable.
2. Given an interrupted response or denied tool operation, when its status appears, the developer can distinguish it from success without relying on color.

### Story 3 — Work by keyboard at larger text sizes (P2)

A keyboard user can select a model, enter a prompt and return from settings. Independently test this journey with enlarged text, reduced motion and the preferred font unavailable.

1. Given a keyboard-opened menu, when dismissed, focus returns to the trigger and remains visible.
2. Given enlarged text, when the window narrows, every essential control remains reachable and its accessible name describes its action.

### Edge cases

Exercise long file paths, unbroken code, empty conversations, interrupted streams, disabled actions, missing fonts, reduced motion, and selection against layered surfaces. Long technical content may scroll within its own region. The composer and stop control must remain reachable.

## Requirements

### Functional requirements

- **FR-001** Use the supplied [logo](../../assets/Logo.svg) for application, shell and appropriate icon sizes. Preserve geometry, alignment and aspect ratio. Document placement, minimum size and clear space per use. Check legibility on each supported background and at the smallest shipped icon size.
- **FR-002** Establish one authoritative semantic foundation for canvas, surfaces, text, borders, actions, focus, selection and interaction. Use warm parchment, paper layers, ink primary actions, restrained Ember accents, compact spacing, thin borders and subtle elevation. Give success, warning, error and information independent roles with textual or symbolic cues. Record accessible substitutions at the semantic level.
- **FR-003** Preserve these primitives exactly: Parchment #f7f7f4, Bone #f2f1ed, Linen #e6e5e0, Stone #cdcdc9, Mist #a1a19f, Driftwood #84847e, Ash #7a7974, Ink #26251e, Ember #f54e00, Amber #c08532, Forest #34785c, Verdant #1f8a65 and Crimson #cf2d56.
- **FR-004** Use spacing steps 4, 8, 12, 16, 20, 24, 32, 48, 56 and 64 px. Use radii 1.5, 4, 8 and 12 px with 4 px as the usual component radius. Prefer flat surfaces. Exclude decorative gradients, glows and inconsistent shadows.
- **FR-005** Use regular-weight CursorGothic-inspired UI type, EB Garamond selectively for editorial content, Berkeley Mono-inspired technical type and system supplementary type. Treat the supplied typography scale, line heights, letter spacing, font weights, fallback stacks and shadow tokens as canonical. If a proprietary face is unavailable, select a visually compatible, licensed alternative during planning and document the substitution. Record availability and redistribution rights before bundling any font. Missing authorization requires a licensed fallback.
- **FR-006** Inventory and theme all existing shell, workspace/session navigation, chat, composer, model/agent controls, settings, buttons, fields, menus, dialogs, popovers and loading/empty/error surfaces. Include existing execution, permission, code, path, metadata, terminal and diff presentations where present. Record absent surfaces without creating a workflow for them.
- **FR-007** Cover default, hover, focus-visible, active, selected, disabled, loading and error states wherever meaningful. Preserve existing supported themes and workflows, including navigation, tool execution, approval decisions, cancellation and session continuity.

- **FR-008** Before implementation, obtain approval for representative chat and settings previews. Review both against the canonical tokens and original logo for precise alignment, consistent spacing, refined edges, balanced button proportions, accessible contrast and cohesive typography. Correct existing inconsistencies and trace styling choices to the supplied reference or a documented font substitution.

### Non-functional requirements

- **NFR-001** Meet applicable WCAG 2.2 AA requirements including accessible names, keyboard operation, focus visibility, text scaling and contrast. Respect reduced motion.
- **NFR-002** Preserve native React, Astryx component ownership and restricted Tailwind use. Existing tokens, theme and shared components MUST be reconciled under one authority. No duplicate primitives, competing UI libraries or speculative state systems.
- **NFR-003** Preserve process boundaries, authenticated transport, secret handling and sidecar authority over runs. Theme changes MUST have no execution side effects. Record the existing native latency baseline as a mandatory blocking pre-implementation task before any production UI code is modified. Compare baseline and release candidate on the same device, at the same window size, with the same build configuration and deterministic 1,000-update streaming workload. Use the same fixture, device and viewport for resource comparisons.

### Key entities

A brand asset identifies the application. A primitive records a supplied design value. A semantic role assigns a value to a purpose and state within a supported theme. A surface inventory relates these roles to actual user journeys and verification evidence.

## Success Criteria

- **SC-001** Every inventoried surface and shipped branding context passes review against the approved logo and semantic roles. All 13 color primitives and specified spacing/radius values match the brief; zero unapproved fonts or parallel token authorities. Both preview approvals and their reference versions are recorded before implementation.
- **SC-002** Complete navigation, model selection, composition, cancellation and settings return using keyboard alone at 1280×720 and 1440×900, including at 200% text size. Zero unreachable essential controls, lost focus on dismissal or color-only status meanings. Normal text meets 4.5:1, large text and applicable non-text indicators 3:1. Reduced-motion mode removes nonessential animation.
- **SC-003** Across success, cancellation and interrupted-stream fixtures, final transcript, event order, draft, tool outcome and terminal reason agree with the pre-change behavior. Ten navigation/resize cycles create zero additional runs, requests caused by styling, or residual subscriptions.
- **SC-004** Before release, verify that p95 input-to-visible-render latency during streaming is at most 110% of the recorded pre-implementation baseline and at most 100 ms (`min(100 ms, baseline p95 × 1.10)`). During the measured workload, every typed keystroke must appear in order, the UI must remain responsive throughout, and the active stream must reach its expected terminal event without interruption. Record both latency measurements, input and stream results, and any observed UI freezes. A theme-only change sends zero execution commands and exposes zero fixture secrets in diagnostics or visible status.
- **SC-005** All 33 matrix entries have justified classifications, all applicable entries link to passing automated checks on the delivered revision, and all constitutional pre-merge checks pass. Supplement automated checks with visual and assistive-technology review.

## Assumptions and scope

The brief supplies the light visual direction and numeric colors, spacing and radii. The asset directory contains SVG, PNG and JPG versions of the mark. The supplied screenshot and [canonical typography and elevation reference](../../docs/brand-design-reference.md) govern preview review. Preserve all exact design values. Preview approval establishes the visual acceptance baseline. Use the existing compact and standard desktop presets for baseline comparisons.

Scope ends at presentation of existing capabilities. Exclude new providers, editor or terminal engines, backend redesign, new agent capabilities and an invented dark palette.

## Frontend architecture impact

Chat, settings, navigation and shell branding consume the foundation. Theme and transient interaction state belong to presentation; sessions and run events keep their existing owners. The desktop consumes existing typed HTTP/SSE and narrow native shell contracts. Visible pending, interrupted and denied states change appearance while retaining their meaning. No new wire payload, secret path or runtime dependency is required. Planning must complete RADIO and record alternatives for consolidating the existing workbench tokens, theme and surface styles. The [feature matrix](../../docs/architecture-coverage.md#008-desktop-brand-foundation) defines the planned checks; verification evidence is pending.
