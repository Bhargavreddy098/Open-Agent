# OpenAgent design reference

> [!NOTE]
> **Desktop theme.** Astryx Neutral is the default and follows the system color mode. The [theme registry](../apps/desktop/src/astryx-themes.ts) loads the packaged `@astryxdesign/theme-neutral` preset and its fonts. Astryx also generated an [editable Neutral fork](../apps/desktop/src/themes/neutral/neutralTheme.ts) via `theme eject neutral`. The [feature 008 reference](../specs/008-desktop-brand-foundation/preview.html) documents workbench geometry and the retired OpenAgent light preset, paired with [Logo.svg](../assets/Logo.svg). The original CSS tokens below are historical.

### Original Design Tokens

```css
@theme {
  /* Font Families */
  --font-cursorgothic: 'CursorGothic', ui-sans-serif, system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
  --font-eb-garamond: 'EB Garamond', ui-serif, system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
  --font-berkeleymono: 'berkeleyMono', ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
  --font-system-ui: 'system-ui', ui-sans-serif, system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
  --font-lato: 'Lato', ui-sans-serif, system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
  --font-apple-system: '-apple-system', ui-sans-serif, system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;

  /* Typography Scale */
  --text-eyebrow: 12px;
  --leading-eyebrow: 1.63;

  --text-body-sm: 14px;
  --leading-body-sm: 1.5;
  --tracking-body-sm: 0.14px;

  --text-heading-sm: 22px;
  --leading-heading-sm: 1.3;
  --tracking-heading-sm: -0.11px;

  --text-heading: 26px;
  --leading-heading: 1.25;
  --tracking-heading: -0.312px;

  --text-heading-lg: 36px;
  --leading-heading-lg: 1.2;
  --tracking-heading-lg: -0.72px;

  --text-display: 72px;
  --leading-display: 1.1;
  --tracking-display: -2.16px;

  /* Original Shadow Tokens */
  --shadow-xl: rgba(0, 0, 0, 0.14) 0px 28px 70px 0px, rgba(0, 0, 0, 0.1) 0px 14px 32px 0px, oklab(0.263084 -0.00230259 0.0124794 / 0.1) 0px 0px 0px 1px;

  --shadow-subtle: rgb(235, 234, 229) 0px 0px 0px 2px;

  --shadow-xl-2: rgba(0, 0, 0, 0.25) 0px 25px 50px -12px, rgba(0, 0, 0, 0.15) 0px 12px 24px -8px, oklab(0.263084 -0.00230259 0.0124794 / 0.1) 0px 0px 0px 0.5px;

  --shadow-subtle-2: oklab(0.263084 -0.00230259 0.0124794 / 0.1) 0px 0px 0px 1px, rgba(0, 0, 0, 0.28) 0px 18px 36px -18px;
}
```

### Typography Usage

- CursorGothic: primary UI font, body text, navigation and headings. Weights 400 and 500. OpenType features ss08, ss09 and tnum where supported.
- EB Garamond: selective editorial headings and prose. Weights 400 and 500.
- Berkeley Mono: code blocks, terminal output, file paths and technical metadata. Sizes 12–13px, weights 400 and 500, line heights 1.43–1.67.
- System UI: supplementary labels and compact metadata.
- Headlines should generally use weight 400 with progressively tighter letter spacing.

### Licensed Font Substitutions

If CursorGothic is unavailable or cannot be legally distributed, prefer Inter or an appropriate licensed system sans-serif fallback.

If Berkeley Mono is unavailable or cannot be legally distributed, use an appropriate licensed monospace alternative or the supplied system fallback stack.

Document all substitutions and verify their visual metrics. Do not fetch proprietary fonts from unauthorized sources.

### Premium UI Refinement Requirements

The current application lacks sufficient visual refinement. Planning must explicitly address:

- Precise pixel alignment and crisp component edges.
- Consistent 4px-based spacing rhythm.
- Balanced internal component padding.
- Consistent button heights, padding, label alignment and icon spacing.
- Clear primary, secondary, ghost and icon button hierarchy.
- Refined borders and corner radius consistency.
- Optically balanced logo placement and clear space.
- Consistent typography hierarchy and baseline alignment.
- Well-proportioned inputs, dropdowns, dialogs and popovers.
- Restrained elevation without excessive shadows.
- Accessible hover, focus, pressed, selected and disabled states.
- Compact but uncluttered desktop layouts.
- Elimination of awkward gaps, misalignment, clipping and inconsistent component sizing.

The result should feel like a mature, premium desktop AI coding assistant, not a generic template-based dashboard.

### Integration Constraints

- Preserve the original supplied OpenAgent logo.
- Preserve all previously supplied color, spacing and radius tokens.
- Integrate the design tokens through the existing Astryx theme architecture.
- The CSS block is the canonical reference, not a mandate to introduce a competing styling system.
- Apply shadows selectively according to semantic surface roles.
- Do not blindly apply marketing website typography or large display sizes to compact desktop controls.
- Preserve existing application behavior and approved performance budgets.
- Maintain Constitution v1.2.0 compliance and the 33-concept architecture coverage assessment.

The [desktop foundation specification](../specs/008-desktop-brand-foundation/spec.md) defines the original mark, color primitives, radius and spacing scales. The supplied screenshot guides the pale navigation rail, fine separators, quiet selected rows, narrow conversation column and anchored composer. Preserve the OpenAgent workflows and accessible state labels.
