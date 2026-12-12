/**
 * @file settingsIcons.tsx
 * @input lucide-react glyphs (the project's single icon source, also used by the neutral theme)
 * @output Named settings-surface icons drawn at strokeWidth 1.5
 * @position Icon map for SettingsDialog; keeps one stroke weight across nav rows and Astryx's own semantic icons
 *
 * Astryx's semantic icons (what `<Icon icon="close" />` renders) are drawn at
 * strokeWidth 1.5. lucide defaults to 2, so using lucide glyphs untouched would
 * put two stroke weights in one surface. Every glyph here is wrapped once, at
 * the weight Astryx uses, instead of setting `strokeWidth` at ~200 call sites.
 */

import type { ComponentType, SVGProps } from "react"
import {
  AtSign,
  Bell,
  Bot,
  Briefcase,
  CalendarClock,
  ChevronRight,
  CircleHelp,
  CircleUser,
  Clock,
  Code,
  CreditCard,
  Download,
  Eye,
  FileSearch,
  FileText,
  FingerprintPattern,
  FlaskConical,
  Folder,
  Globe,
  Hand,
  KeyRound,
  Keyboard,
  Languages,
  Link,
  Lock,
  Mail,
  MapPin,
  Menu,
  MessagesSquare,
  Monitor,
  Moon,
  Paintbrush,
  Package,
  Palette,
  PanelLeft,
  Puzzle,
  ReceiptText,
  Save,
  Search,
  Server,
  Settings,
  Shield,
  Signal,
  Smartphone,
  Sparkles,
  SquarePen,
  Sun,
  Tag,
  Trash2,
  Undo2,
  User,
  Users,
  Volume2,
  type LucideIcon,
} from "lucide-react"

export type SettingsIcon = ComponentType<SVGProps<SVGSVGElement>>

const atAstryxWeight = (Glyph: LucideIcon, displayName: string): SettingsIcon => {
  const Wrapped = (props: SVGProps<SVGSVGElement>): React.JSX.Element => (
    <Glyph {...props} strokeWidth={1.5} aria-hidden="true" />
  )
  Wrapped.displayName = displayName
  return Wrapped
}

export const SaveIcon = atAstryxWeight(Save, "SaveIcon")
export const DownloadIcon = atAstryxWeight(Download, "DownloadIcon")
export const UndoIcon = atAstryxWeight(Undo2, "UndoIcon")
export const MentionIcon = atAstryxWeight(AtSign, "MentionIcon")
export const PanelLeftIcon = atAstryxWeight(PanelLeft, "PanelLeftIcon")
export const MenuIcon = atAstryxWeight(Menu, "MenuIcon")
export const ExperimentIcon = atAstryxWeight(FlaskConical, "ExperimentIcon")
export const NotificationIcon = atAstryxWeight(Bell, "NotificationIcon")
export const WorkIcon = atAstryxWeight(Briefcase, "WorkIcon")
export const ScheduleIcon = atAstryxWeight(CalendarClock, "ScheduleIcon")
export const ConversationIcon = atAstryxWeight(MessagesSquare, "ConversationIcon")
export const ChevronRightIcon = atAstryxWeight(ChevronRight, "ChevronRightIcon")
export const ClockIcon = atAstryxWeight(Clock, "ClockIcon")
export const CodeIcon = atAstryxWeight(Code, "CodeIcon")
export const SettingsIcon = atAstryxWeight(Settings, "SettingsIcon")
export const KeyboardIcon = atAstryxWeight(Keyboard, "KeyboardIcon")
export const DesktopIcon = atAstryxWeight(Monitor, "DesktopIcon")
export const CreditCardIcon = atAstryxWeight(CreditCard, "CreditCardIcon")
export const PackageIcon = atAstryxWeight(Package, "PackageIcon")
export const MobileIcon = atAstryxWeight(Smartphone, "MobileIcon")
export const DocumentSearchIcon = atAstryxWeight(FileSearch, "DocumentSearchIcon")
export const DocumentIcon = atAstryxWeight(FileText, "DocumentIcon")
export const MailIcon = atAstryxWeight(Mail, "MailIcon")
export const EyeIcon = atAstryxWeight(Eye, "EyeIcon")
export const FingerprintIcon = atAstryxWeight(FingerprintPattern, "FingerprintIcon")
export const FolderIcon = atAstryxWeight(Folder, "FolderIcon")
export const GlobeIcon = atAstryxWeight(Globe, "GlobeIcon")
export const RaiseHandIcon = atAstryxWeight(Hand, "RaiseHandIcon")
export const KeyIcon = atAstryxWeight(KeyRound, "KeyIcon")
export const LanguageIcon = atAstryxWeight(Languages, "LanguageIcon")
export const LinkIcon = atAstryxWeight(Link, "LinkIcon")
export const LockIcon = atAstryxWeight(Lock, "LockIcon")
export const SearchIcon = atAstryxWeight(Search, "SearchIcon")
export const LocationIcon = atAstryxWeight(MapPin, "LocationIcon")
export const MoonIcon = atAstryxWeight(Moon, "MoonIcon")
export const PaintBrushIcon = atAstryxWeight(Paintbrush, "PaintBrushIcon")
export const ComposeIcon = atAstryxWeight(SquarePen, "ComposeIcon")
export const IntegrationIcon = atAstryxWeight(Puzzle, "IntegrationIcon")
export const HelpIcon = atAstryxWeight(CircleHelp, "HelpIcon")
export const DiscountIcon = atAstryxWeight(ReceiptText, "DiscountIcon")
export const ShieldIcon = atAstryxWeight(Shield, "ShieldIcon")
export const SignalIcon = atAstryxWeight(Signal, "SignalIcon")
export const SparklesIcon = atAstryxWeight(Sparkles, "SparklesIcon")
export const AudioIcon = atAstryxWeight(Volume2, "AudioIcon")
export const SunIcon = atAstryxWeight(Sun, "SunIcon")
export const SwatchIcon = atAstryxWeight(Palette, "SwatchIcon")
export const TagIcon = atAstryxWeight(Tag, "TagIcon")
export const DeleteIcon = atAstryxWeight(Trash2, "DeleteIcon")
export const UserCircleIcon = atAstryxWeight(CircleUser, "UserCircleIcon")
export const UserIcon = atAstryxWeight(User, "UserIcon")
export const UsersIcon = atAstryxWeight(Users, "UsersIcon")

/** Runtime group: the app's real provider, plugin, and sidecar settings. */
export const ModelsIcon = atAstryxWeight(Bot, "ModelsIcon")
export const PluginsIcon = atAstryxWeight(Puzzle, "PluginsIcon")
export const ServerIcon = atAstryxWeight(Server, "ServerIcon")
