# Desktop visual review — approval pending

**Visual approval status: PENDING EXPLICIT APPROVAL.** Both representative previews below require explicit reviewer approval against [docs/brand-design-reference.md](../../docs/brand-design-reference.md), [assets/Logo.svg](../../assets/Logo.svg), and [b27ee9fa2145bdf7e34a06510bfbce07.webp](b27ee9fa2145bdf7e34a06510bfbce07.webp) before any production UI code is modified.

## Inspected planning previews

Four viewport-only Chromium captures of the planning HTML ([preview.html](preview.html)) were visually inspected. The links below show the complete viewport including review navigation.

| Surface | Compact (`1280×720`) | Standard (`1440×900`) | Approval decision |
|---|---|---|---|
| Chat | [chat-1280x720.png](chat-1280x720.png) | [chat-1440x900.png](chat-1440x900.png) | Pending |
| Settings | [settings-1280x720.png](settings-1280x720.png) | [settings-1440x900.png](settings-1440x900.png) | Pending |

The rail and top bar share a baseline, the chat text and composer share a left edge, and settings labels, fields, and actions align. Text and controls fit in both captures. Restrained primary actions, muted selected rows, and fine field borders follow the supplied visual direction. The ink and parchment typography hierarchy is visible in both sizes.

## Revised preview measurements (planning HTML only)

The intact brand asset occupies a 56 px rail box with its intrinsic clear space. Both selected rail rows measure 199 px at each viewport. The composer uses one 1 px border. The transcript has its own focusable scrolling region; a long-content probe scrolled 1,782 px with zero movement of the composer. Short chats group near the composer with spare space above.

## Planning accessibility probe (review artifact only — not native verification)

At both sizes on both screens in Chromium, doubling computed text sizes yielded zero horizontal page overflow and zero horizontally overflowing leaf text boxes. The initial scaling probe caught two fixed-width progress glyphs; their widths now follow the font. Status indicators include text. Static previews reported zero running animations. Tab reached the settings link from chat.

Computed contrast ratios from the preview:
- `Ink #26251e` on `Parchment #f7f7f4`: **14.33:1** (passes AA normal text)
- Muted text (`#56564f`) on white: **7.40:1** (passes AA normal text)
- `Forest #34785c` on white: **5.27:1** (passes AA normal text)
- `Stone #cdcdc9` on white: **1.59:1** — MUST be used strictly as a decorative divider; use a `≥ 3:1` semantic border/focus role wherever an outline identifies a control, state, or focus indicator.

> **Important:** These checks apply strictly to the static planning HTML artifact. They do **not** satisfy native Tauri WebView2 visual, keyboard, contrast, reduced-motion, or assistive-technology verification.

## Mandatory native accessibility and release verification

| Criterion | Implementation task | Mandatory release evidence |
|---|---|---|
| `SC-001` / `SC-002` | Use documented `@astryxdesign/core/*` controls with associated labels/descriptions. Verify every required control boundary and `focus-visible` indicator at `≥ 3:1`, large text at `≥ 3:1`, and normal text at `≥ 4.5:1`. Inspect native launcher/taskbar icon at smallest shipped size. | Record rendered state contrast pairs and automated contrast results on the delivered native theme plus packaged icon check. |
| `SC-002` | Exercise tab order, active/disabled states, model picker arrow/search navigation, `Escape` dismissal, `AlertDialog` focus containment, and focus restoration across Chat ↔ Settings. Verify accessible names, roles, values, and selection. | Complete model selection, composition, cancellation, and settings return by keyboard alone and screen reader / assistive technology at `1280×720` and `1440×900` (100% and 200% text). Record focus and clipping results. |
| `SC-002` / `SC-003` | Test `prefers-reduced-motion: reduce` and bounded status announcements (`StatusDot` / `Banner` / live region) without per-token speech floods. | Native reduced-motion and assistive-technology run during streaming, error, and cancellation. |
| `SC-003` / `SC-004` / `SC-005` | Verify scroll and composer reachability with long transcripts/code/paths and confirm native latency `≤ min(100 ms, baseline p95 × 1.10)`, input order, terminal event, and cleanup. | Link traces, pre-merge checks, and measured results to [docs/architecture-coverage.md](../../docs/architecture-coverage.md#008-desktop-brand-foundation) before release. |
