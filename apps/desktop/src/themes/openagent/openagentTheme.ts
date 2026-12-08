import { defineTheme } from "@astryxdesign/core/theme"
import { neutralTheme } from "@astryxdesign/theme-neutral"

export const openagentTheme = defineTheme({
  name: "openagent",
  extends: neutralTheme,
  localTokens: {
    "--openagent-vermilion": "#D92D20",
    "--color-signal": "#D92D20",
    "--openagent-rail-width": "232px",
    "--openagent-topbar-height": "48px",
    "--openagent-settings-rail-width": "220px",
    "--openagent-provider-roster-width": "220px",
    "--openagent-transcript-width": "768px",
    "--openagent-settings-form-width": "640px",
    "--openagent-composer-shadow": "none",
  },
  tokens: {
    "--font-family-body": '"Helvetica Neue", Helvetica, Arial, "Segoe UI", system-ui, sans-serif',
    "--font-family-heading": '"Helvetica Neue", Helvetica, Arial, "Segoe UI", system-ui, sans-serif',
    "--font-family-code":
      '"JetBrains Mono", "Cascadia Mono", Consolas, ui-monospace, SFMono-Regular, monospace',
    "--color-background-body": "#FFFFFF",
    "--color-background-surface": "#FFFFFF",
    "--color-background-card": "#FFFFFF",
    "--color-background-popover": "#FFFFFF",
    "--color-background-muted": "#F6F6F6",
    "--color-background-gray": "#F6F6F6",
    "--color-neutral": "#EFEFF1",
    "--color-overlay": "rgba(9,9,11,0.16)",
    "--color-overlay-hover": "#EFEFF1",
    "--color-text-primary": "#09090B",
    "--color-text-secondary": "#52525B",
    "--color-text-disabled": "#71717A",
    "--color-accent": "#09090B",
    "--color-accent-muted": "#F6F6F6",
    "--color-on-accent": "#FFFFFF",
    "--color-border": "#E4E4E7",
    "--color-border-emphasized": "#D4D4D8",
    "--color-border-control": "#E4E4E7",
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
    "--radius-none": "0px",
    "--radius-inner": "2px",
    "--radius-element": "2px",
    "--radius-container": "2px",
    "--radius-chat": "2px",
    "--shadow-low": "none",
    "--shadow-med": "none",
    "--shadow-high": "none",
  },
  components: {
    button: {
      "variant:primary": {
        backgroundColor: "#09090B",
        color: "#FFFFFF",
        boxShadow: "none",
        ":hover": { backgroundColor: "#27272A" },
      },
      "variant:secondary": {
        backgroundColor: "#FFFFFF",
        borderColor: "#E4E4E7",
        color: "#09090B",
        boxShadow: "none",
        ":hover": { backgroundColor: "#F6F6F6" },
      },
      "variant:destructive": {
        backgroundColor: "#D92D20",
        borderColor: "#D92D20",
        color: "#FFFFFF",
        boxShadow: "none",
        ":hover": { backgroundColor: "#B42318" },
      },
    },
    card: {
      base: {
        backgroundColor: "#FFFFFF",
        borderColor: "#E4E4E7",
        borderRadius: "2px",
        boxShadow: "none",
      },
    },
    dialog: {
      base: {
        borderColor: "#E4E4E7",
        borderRadius: "2px",
        boxShadow: "none",
      },
    },
    banner: {
      base: {
        borderRadius: "2px",
        boxShadow: "none",
      },
    },
    "banner-frame": {
      base: {
        borderRadius: "2px",
        boxShadow: "none",
      },
    },
    badge: {
      base: {
        borderRadius: "2px",
        boxShadow: "none",
      },
    },
    "chat-composer": {
      base: {
        borderRadius: "2px",
        borderColor: "#E4E4E7",
        boxShadow: "none",
      },
    },
    "code-block": {
      base: {
        "--color-syntax-background": "var(--color-background-muted)",
        borderRadius: "2px",
      },
    },
    "text-input": {
      base: {
        backgroundColor: "#FFFFFF",
        borderColor: "#E4E4E7",
        borderRadius: "2px",
        color: "#09090B",
        boxShadow: "none",
        ":focus": {
          borderColor: "#09090B",
          boxShadow: "none",
        },
      },
    },
    "text-area-control": {
      base: {
        backgroundColor: "#FFFFFF",
        borderColor: "#E4E4E7",
        borderRadius: "2px",
        color: "#09090B",
        boxShadow: "none",
      },
    },
    popover: {
      base: {
        backgroundColor: "#FFFFFF",
        borderColor: "#E4E4E7",
        borderRadius: "2px",
        boxShadow: "none",
      },
    },
  },
})

export const colorModes = ["light"] as const
