import type { ComponentType, SVGProps } from "react"
import { Bot, ChevronRight, Keyboard, Paintbrush, Search, Server, type LucideIcon } from "lucide-react"

export type SettingsIcon = ComponentType<SVGProps<SVGSVGElement>>
const atAstryxWeight = (Glyph: LucideIcon, displayName: string): SettingsIcon => {
  const Wrapped = (props: SVGProps<SVGSVGElement>): React.JSX.Element => (
    <Glyph {...props} strokeWidth={1.5} aria-hidden="true" />
  )
  Wrapped.displayName = displayName
  return Wrapped
}
export const ModelsIcon = atAstryxWeight(Bot, "ModelsIcon")
export const ServerIcon = atAstryxWeight(Server, "ServerIcon")
export const PaintBrushIcon = atAstryxWeight(Paintbrush, "PaintBrushIcon")
export const KeyboardIcon = atAstryxWeight(Keyboard, "KeyboardIcon")
export const SearchIcon = atAstryxWeight(Search, "SearchIcon")
export const ChevronRightIcon = atAstryxWeight(ChevronRight, "ChevronRightIcon")
