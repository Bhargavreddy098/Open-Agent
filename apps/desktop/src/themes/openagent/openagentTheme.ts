import { defineTheme } from "@astryxdesign/core/theme"
import { neutralTheme } from "@astryxdesign/theme-neutral"

/**
 * OpenAgent workbench theme.
 *
 * Reference fidelity comes from specs/008-desktop-brand-foundation/preview.html. The AA
 * substitutions recorded in VDR-03/VDR-04 keep every control boundary at >= 3:1 and every
 * muted label at >= 4.5:1. Radius steps, surfaces and the accent are theme-owned so no page
 * overrides them locally.
 */
export const openagentTheme = defineTheme({
  name: "openagent",
  extends: neutralTheme,
  localTokens: {
    "--openagent-vermilion": "#6654a0",
    "--color-signal": "#6654a0",
    "--openagent-rail-width": "240px",
    "--openagent-rail-intermediate-width": "220px",
    "--openagent-rail-collapsed-width": "52px",
    "--openagent-topbar-height": "46px",
    "--openagent-panel-inset": "6px",
    "--openagent-panel-radius": "12px",
    "--openagent-transcript-width": "820px",
    "--openagent-settings-form-width": "640px",
    "--openagent-provider-roster-width": "220px",
    "--openagent-action-slot": "30px",
    "--openagent-composer-shadow": "0 1px 5px rgba(0, 0, 0, 0.024)",
  },
  tokens: {
    /* Reference stack: Arial first for metric fidelity to preview.html (D6). */
    "--font-family-body": 'Arial, Helvetica, "Helvetica Neue", "Segoe UI", system-ui, sans-serif',
    "--font-family-heading": 'Arial, Helvetica, "Helvetica Neue", "Segoe UI", system-ui, sans-serif',
    "--font-family-code":
      '"JetBrains Mono", "Cascadia Mono", Consolas, ui-monospace, SFMono-Regular, monospace',

    /* Surfaces */
    "--color-background-body": "#f5f4f2",
    "--color-background-surface": "#f5f4f2",
    "--color-background-card": "#fdfdfd",
    "--color-background-popover": "#fdfdfd",
    "--color-background-muted": "#f5f4f2",
    "--color-background-gray": "#eae9e7",
    "--color-neutral": "#eae9e7",
    "--color-overlay": "rgba(23, 23, 23, 0.16)",
    "--color-overlay-hover": "#eeedeb",

    /* Ink */
    "--color-text-primary": "#171717",
    "--color-text-secondary": "#626260",
    "--color-text-disabled": "#626260",

    /* Accent */
    "--color-accent": "#6654a0",
    "--color-accent-muted": "#eae9e7",
    "--color-on-accent": "#ffffff",

    /* Rules */
    "--color-border": "#efeeec",
    "--color-border-emphasized": "#93928e",
    "--color-border-control": "#93928e",

    /* Status */
    "--color-success": "#047857",
    "--color-success-muted": "#ECFDF5",
    "--color-text-success": "#047857",
    "--color-on-success-muted": "#047857",
    "--color-warning": "#B45309",
    "--color-on-warning": "#FFFFFF",
    "--color-warning-muted": "#FFFBEB",
    "--color-text-warning": "#B45309",
    "--color-on-warning-muted": "#B45309",
    "--color-error": "#D92D20",
    "--color-error-muted": "#FEF2F2",
    "--color-text-error": "#B42318",
    "--color-on-error-muted": "#B42318",
    "--color-border-red": "#FECDCA",

    /* Radius ramp from the reference */
    "--radius-none": "0px",
    "--radius-inner": "7px",
    "--radius-element": "8px",
    "--radius-container": "12px",
    "--radius-chat": "16px",

    /* Soft elevation instead of Swiss "none" */
    "--shadow-low": "0 1px 3px rgba(0, 0, 0, 0.024)",
    "--shadow-med": "0 1px 5px rgba(0, 0, 0, 0.024)",
    "--shadow-high": "0 2px 8px rgba(0, 0, 0, 0.039)",
  },
  components: {
    button: {
      "variant:primary": {
        backgroundColor: "#252525",
        color: "#ffffff",
        borderRadius: "8px",
        boxShadow: "none",
        ":hover": { backgroundColor: "#171717" },
      },
      "variant:secondary": {
        backgroundColor: "#ffffff",
        borderColor: "#93928e",
        color: "#171717",
        borderRadius: "8px",
        boxShadow: "none",
        ":hover": { backgroundColor: "#f5f4f2" },
      },
      "variant:ghost": {
        color: "#171717",
        borderRadius: "7px",
        boxShadow: "none",
        ":hover": { backgroundColor: "#eeedeb" },
      },
      "variant:destructive": {
        backgroundColor: "#D92D20",
        borderColor: "#D92D20",
        color: "#ffffff",
        borderRadius: "8px",
        boxShadow: "none",
        ":hover": { backgroundColor: "#B42318" },
      },
    },
    card: {
      base: {
        backgroundColor: "#fdfdfd",
        borderColor: "#e9e8e6",
        borderRadius: "9px",
        boxShadow: "0 1px 3px rgba(0, 0, 0, 0.024)",
      },
    },
    dialog: {
      base: {
        borderColor: "#efeeec",
        borderRadius: "12px",
        boxShadow: "0 2px 8px rgba(0, 0, 0, 0.039)",
      },
    },
    banner: {
      base: {
        borderRadius: "9px",
        boxShadow: "none",
      },
    },
    "banner-frame": {
      base: {
        borderRadius: "9px",
        boxShadow: "none",
      },
    },
    badge: {
      base: {
        borderRadius: "6px",
        boxShadow: "none",
      },
    },
    "chat-composer": {
      base: {
        borderRadius: "16px",
        borderColor: "#93928e",
        backgroundColor: "#ffffff",
        boxShadow: "0 1px 5px rgba(0, 0, 0, 0.024)",
        minHeight: "87px",
      },
    },
    "chat-send-button": {
      base: {
        width: "30px",
        height: "30px",
        minWidth: "30px",
        borderRadius: "9999px",
        backgroundColor: "#252525",
        color: "#ffffff",
        boxShadow: "none",
        ":hover": { backgroundColor: "#171717" },
        ":disabled": { backgroundColor: "#f2f3f1", color: "#93928e" },
      },
    },
    "code-block": {
      base: {
        "--color-syntax-background": "#f5f4f2",
        borderRadius: "9px",
      },
    },
    "text-input": {
      base: {
        backgroundColor: "#ffffff",
        borderColor: "#93928e",
        borderRadius: "8px",
        color: "#171717",
        boxShadow: "none",
        ":focus": {
          borderColor: "#7665aa",
          boxShadow: "none",
        },
      },
    },
    "text-area-control": {
      base: {
        backgroundColor: "#ffffff",
        borderColor: "#93928e",
        borderRadius: "8px",
        color: "#171717",
        boxShadow: "none",
        ":focus": {
          borderColor: "#7665aa",
          boxShadow: "none",
        },
      },
    },
    popover: {
      base: {
        backgroundColor: "#fdfdfd",
        borderColor: "#efeeec",
        borderRadius: "12px",
        boxShadow: "0 2px 8px rgba(0, 0, 0, 0.039)",
      },
    },
    "tab-list": {
      base: {
        borderRadius: "7px",
        boxShadow: "none",
      },
    },
    tab: {
      base: {
        borderRadius: "7px",
        boxShadow: "none",
      },
    },
  },
})

export const colorModes = ["light"] as const
