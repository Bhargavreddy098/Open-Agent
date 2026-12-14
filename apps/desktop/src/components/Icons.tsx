import type { ComponentType, ReactNode, SVGProps } from "react"
import {
  Bot,
  ChevronRight,
  Keyboard,
  Paintbrush,
  Search,
  Server,
  type LucideIcon,
} from "lucide-react"

export type SvgIconComponent = ComponentType<SVGProps<SVGSVGElement>>

const wrapLucideIcon = (Glyph: LucideIcon, displayName: string): SvgIconComponent => {
  const IconWrapper = (props: SVGProps<SVGSVGElement>) => (
    <Glyph {...props} strokeWidth={1.5} aria-hidden="true" />
  )
  IconWrapper.displayName = displayName
  return IconWrapper
}

export const ModelsIcon = wrapLucideIcon(Bot, "ModelsIcon")
export const ServerIcon = wrapLucideIcon(Server, "ServerIcon")
export const PaintBrushIcon = wrapLucideIcon(Paintbrush, "PaintBrushIcon")
export const KeyboardIcon = wrapLucideIcon(Keyboard, "KeyboardIcon")
export const SearchIcon = wrapLucideIcon(Search, "SearchIcon")
export const ChevronRightIcon = wrapLucideIcon(ChevronRight, "ChevronRightIcon")

export const PlusIcon = (): ReactNode => (
  <svg
    viewBox="0 0 16 16"
    width="16"
    height="16"
    fill="none"
    stroke="currentColor"
    strokeWidth="1.5"
    strokeLinecap="round"
    strokeLinejoin="round"
    aria-hidden="true"
  >
    <path d="M8 3.5v9M3.5 8h9" />
  </svg>
)

export const StopIcon = (): ReactNode => (
  <svg viewBox="0 0 16 16" width="14" height="14" fill="currentColor" aria-hidden="true">
    <rect x="3.5" y="3.5" width="9" height="9" rx="1" />
  </svg>
)

export const ChevronUpIcon = (): ReactNode => (
  <svg
    viewBox="0 0 16 16"
    width="16"
    height="16"
    fill="none"
    stroke="currentColor"
    strokeWidth="1.5"
    strokeLinecap="round"
    strokeLinejoin="round"
    aria-hidden="true"
  >
    <path d="M12 10L8 6L4 10" />
  </svg>
)

export const EyeIcon = (): ReactNode => (
  <svg
    viewBox="0 0 16 16"
    width="16"
    height="16"
    fill="none"
    stroke="currentColor"
    strokeWidth="1.5"
    strokeLinecap="round"
    strokeLinejoin="round"
    aria-hidden="true"
  >
    <path d="M1.5 8s2.5-4.5 6.5-4.5S14.5 8 14.5 8s-2.5 4.5-6.5 4.5S1.5 8 1.5 8Z" />
    <circle cx="8" cy="8" r="2" />
  </svg>
)

export const EyeSlashIcon = (): ReactNode => (
  <svg
    viewBox="0 0 16 16"
    width="16"
    height="16"
    fill="none"
    stroke="currentColor"
    strokeWidth="1.5"
    strokeLinecap="round"
    strokeLinejoin="round"
    aria-hidden="true"
  >
    <path d="M2 2l12 12" />
    <path d="M6.5 4.2A6.5 6.5 0 0 1 8 4c4 0 6.5 4 6.5 4a11.3 11.3 0 0 1-2.1 2.5" />
    <path d="M4.2 5.7A11.4 11.4 0 0 0 1.5 8s2.5 4.5 6.5 4.5c1.1 0 2.1-.3 2.9-.7" />
  </svg>
)

export const TerminalGlyph = (): ReactNode => (
  <svg
    viewBox="0 0 16 16"
    width="16"
    height="16"
    fill="none"
    stroke="currentColor"
    strokeWidth="1.6"
    strokeLinecap="round"
    strokeLinejoin="round"
    aria-hidden="true"
  >
    <polyline points="3.5 4.5 7 8 3.5 11.5" />
    <line x1="8.5" y1="11.5" x2="12.5" y2="11.5" />
  </svg>
)

export const SettingsIcon = (): ReactNode => (
  <svg
    viewBox="0 0 16 16"
    width="16"
    height="16"
    fill="none"
    stroke="currentColor"
    strokeWidth="1.4"
    strokeLinecap="round"
    strokeLinejoin="round"
    aria-hidden="true"
  >
    <circle cx="8" cy="8" r="2.1" />
    <path d="M12.9 9.6a1.2 1.2 0 0 0 .24 1.32l.04.04a1.45 1.45 0 1 1-2.05 2.05l-.04-.04a1.2 1.2 0 0 0-1.32-.24 1.2 1.2 0 0 0-.73 1.1v.11a1.45 1.45 0 1 1-2.9 0v-.06a1.2 1.2 0 0 0-.78-1.1 1.2 1.2 0 0 0-1.32.24l-.04.04a1.45 1.45 0 1 1-2.05-2.05l.04-.04a1.2 1.2 0 0 0 .24-1.32 1.2 1.2 0 0 0-1.1-.73h-.11a1.45 1.45 0 1 1 0-2.9h.06a1.2 1.2 0 0 0 1.1-.78 1.2 1.2 0 0 0-.24-1.32l-.04-.04a1.45 1.45 0 1 1 2.05-2.05l.04.04a1.2 1.2 0 0 0 1.32.24h.06a1.2 1.2 0 0 0 .73-1.1v-.11a1.45 1.45 0 1 1 2.9 0v.06a1.2 1.2 0 0 0 .73 1.1 1.2 1.2 0 0 0 1.32-.24l.04-.04a1.45 1.45 0 1 1 2.05 2.05l-.04.04a1.2 1.2 0 0 0-.24 1.32v.06a1.2 1.2 0 0 0 1.1.73h.11a1.45 1.45 0 1 1 0 2.9h-.06a1.2 1.2 0 0 0-1.1.73Z" />
  </svg>
)
