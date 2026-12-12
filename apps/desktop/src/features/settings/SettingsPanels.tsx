/**
 * @file SettingsPanels.tsx
 * @input Astryx components, settings registry data, icons
 * @output SettingsCard/SettingsRow idiom and every preference panel body
 * @position Presentation for the settings surface; state lives in SettingsDialog
 *
 * The grouped cards and aligned rows are the template's settings idiom. Every
 * row switches to the stacked layout on the panel's own width, so a narrow
 * dialog and a narrow window break together rather than one row at a time.
 *
 * Buttons whose action needs a hosted service (password, plan, sessions,
 * connected apps) report that the capability is not part of this local build
 * instead of pretending the action ran. Everything else is real component state.
 */

import { useImperativeAlertDialog } from "@astryxdesign/core/AlertDialog"
import { AspectRatio } from "@astryxdesign/core/AspectRatio"
import { Button } from "@astryxdesign/core/Button"
import { Card } from "@astryxdesign/core/Card"
import { Divider } from "@astryxdesign/core/Divider"
import { Grid } from "@astryxdesign/core/Grid"
import { HStack, StackItem, VStack } from "@astryxdesign/core/Stack"
import { Icon } from "@astryxdesign/core/Icon"
import { IconButton } from "@astryxdesign/core/IconButton"
import { Kbd } from "@astryxdesign/core/Kbd"
import {
  SegmentedControl,
  SegmentedControlItem,
} from "@astryxdesign/core/SegmentedControl"
import { SelectableCard } from "@astryxdesign/core/SelectableCard"
import { Selector } from "@astryxdesign/core/Selector"
import { Switch } from "@astryxdesign/core/Switch"
import { Text } from "@astryxdesign/core/Text"
import { TextInput } from "@astryxdesign/core/TextInput"
import { Theme } from "@astryxdesign/core/theme"
import { useToast } from "@astryxdesign/core/Toast"
import { Token } from "@astryxdesign/core/Token"
import { Tooltip } from "@astryxdesign/core/Tooltip"
import { rtlStyles } from "@astryxdesign/core/utils"
import { useCallback, useState, type CSSProperties, type ReactNode } from "react"
import { themes } from "../../astryx-themes.ts"
import {
  AudioIcon,
  ClockIcon,
  CodeIcon,
  ComposeIcon,
  ConversationIcon,
  CreditCardIcon,
  DeleteIcon,
  DesktopIcon,
  DiscountIcon,
  DocumentIcon,
  DocumentSearchIcon,
  DownloadIcon,
  ExperimentIcon,
  EyeIcon,
  FingerprintIcon,
  FolderIcon,
  GlobeIcon,
  HelpIcon,
  IntegrationIcon,
  KeyIcon,
  LanguageIcon,
  LinkIcon,
  LocationIcon,
  MailIcon,
  MentionIcon,
  MenuIcon,
  MobileIcon,
  PackageIcon,
  PaintBrushIcon,
  RaiseHandIcon,
  SaveIcon,
  ScheduleIcon,
  SearchIcon,
  SettingsIcon,
  ShieldIcon,
  SignalIcon,
  SparklesIcon,
  SunIcon,
  SwatchIcon,
  TagIcon,
  UndoIcon,
  UserIcon,
  UsersIcon,
  WorkIcon,
} from "./settingsIcons.tsx"
import {
  chordKeys,
  chordLabel,
  INTERFACE_FONTS,
  interfaceFont,
  SHORTCUTS,
  THEME_CHOICES,
  type Chord,
  type PanelProps,
  type PreferencePanelId,
  type SettingsIconComponent,
  type SettingsState,
  type ShortcutDef,
} from "./settingsData.ts"

/** The one inset for this surface: spacing step 4, i.e. 16px. */
const ROW_PADDING = 4

/** The one width every selector and text input in a row takes. */
const CONTROL_WIDTH = "var(--spacing-settings-control)"

/** Wide enough to hold a chord like ⌘⇧F without the row jumping. */
const RECORDER_WIDTH = "var(--spacing-settings-recorder)"

/**
 * The container query every row answers.
 *
 * One number for the whole panel: rows that break together read as one layout
 * changing, while rows that each wrap on their own contents appear to come
 * apart a line at a time.
 */
const ROW_LINE_CLASS =
  "flex items-center gap-3 @max-[30rem]/settings-panel:flex-col @max-[30rem]/settings-panel:items-stretch @max-[30rem]/settings-panel:gap-2"

const TEXT_COLUMN_CLASS = "max-w-settings-row @max-[30rem]/settings-panel:max-w-none"

/**
 * A filled, divided group of settings rows.
 *
 * `variant="muted"` is the well the group reads as against the dialog canvas and
 * also removes the hairline border, so the group is separated once. `padding={0}`
 * because the rows carry the inset themselves; a padded card around padded rows
 * double-pads every edge.
 */
function SettingsCard({
  title,
  children,
}: {
  readonly title?: string
  readonly children: ReactNode
}): React.JSX.Element {
  const rows = Array.isArray(children) ? children : [children]

  return (
    <VStack gap={1.5}>
      {title != null && (
        <Text type="supporting" weight="semibold" color="secondary">
          {title}
        </Text>
      )}
      <Card padding={0} width="100%" variant="muted">
        <VStack as="ul" role="list" gap={0}>
          {rows.map((row, index) => (
            <VStack key={index} as="li" gap={0}>
              {index > 0 && <Divider variant="subtle" />}
              {row}
            </VStack>
          ))}
        </VStack>
      </Card>
    </VStack>
  )
}

/**
 * One setting: name and explanation on the left, the control on the right — or,
 * below the panel's stacking width, the control underneath and full width.
 *
 * Pass the control `isLabelHidden`: this row is its visible label, and a control
 * that keeps its own prints every row's name twice.
 */
function SettingsRow({
  title,
  titleAccessory,
  description,
  icon,
  control,
  detail,
}: {
  readonly title: string
  readonly titleAccessory?: ReactNode
  readonly description?: ReactNode
  /** Required so a card cannot end up with titles on two vertical lines. */
  readonly icon: SettingsIconComponent
  readonly control?: ReactNode
  /** Content that cannot fit beside the setting: a preview or a picker. */
  readonly detail?: ReactNode
}): React.JSX.Element {
  return (
    <VStack padding={ROW_PADDING} gap={2}>
      <HStack data-settings-line className={ROW_LINE_CLASS}>
        <StackItem size="fill">
          <HStack gap={2} align="start">
            <VStack paddingBlockStart={0.5}>
              <Icon icon={icon} size="sm" color="secondary" />
            </VStack>
            <VStack gap={0.5} className={TEXT_COLUMN_CLASS}>
              {titleAccessory == null ? (
                <Text type="label">{title}</Text>
              ) : (
                <HStack gap={1.5} align="center">
                  <Text type="label">{title}</Text>
                  {titleAccessory}
                </HStack>
              )}
              {description != null && (
                <Text type="supporting" color="secondary">
                  {description}
                </Text>
              )}
            </VStack>
          </HStack>
        </StackItem>
        {control != null && (
          <VStack data-settings-control className="shrink-0">
            {control}
          </VStack>
        )}
      </HStack>
      {detail}
    </VStack>
  )
}

/**
 * An action that needs a hosted account this build does not have. The toast is
 * the whole response: nothing is written, and the copy says so.
 */
function useUnavailableAction(): (feature: string) => void {
  const showToast = useToast()
  return useCallback(
    (feature: string) => {
      showToast({
        body: `${feature} is not available in this local build.`,
        uniqueID: feature,
      })
    },
    [showToast],
  )
}

/* ------------------------------------------------------------------ *
 * Panel bodies
 * ------------------------------------------------------------------ */

function ProfilePanel({ settings, update }: PanelProps): React.JSX.Element {
  return (
    <VStack gap={5}>
      <SettingsCard title="Identity">
        <SettingsRow
          title="Display name"
          icon={UserIcon}
          description="Shown on your posts, comments, and mentions."
          control={
            <TextInput
              label="Display name"
              isLabelHidden
              size="sm"
              width={CONTROL_WIDTH}
              value={settings.displayName}
              onChange={(value) => update("displayName", value)}
            />
          }
        />
        <SettingsRow
          title="Job title"
          icon={WorkIcon}
          description="Appears under your name on your profile card."
          control={
            <TextInput
              label="Job title"
              isLabelHidden
              size="sm"
              width={CONTROL_WIDTH}
              value={settings.jobTitle}
              onChange={(value) => update("jobTitle", value)}
            />
          }
        />
        <SettingsRow
          title="Pronouns"
          icon={TagIcon}
          control={
            <Selector
              label="Pronouns"
              isLabelHidden
              size="sm"
              width={CONTROL_WIDTH}
              value={settings.pronouns}
              onChange={(value) => update("pronouns", value)}
              options={[
                { value: "none", label: "Not specified" },
                { value: "they", label: "they/them" },
                { value: "she", label: "she/her" },
                { value: "he", label: "he/him" },
              ]}
            />
          }
        />
      </SettingsCard>

      <SettingsCard title="Availability">
        <SettingsRow
          title="Show my local time"
          icon={ClockIcon}
          description="Helps people across time zones pick a sane hour."
          control={
            <Switch
              label="Show my local time"
              isLabelHidden
              value={settings.showLocalTime}
              onChange={(value) => update("showLocalTime", value)}
            />
          }
        />
        <SettingsRow
          title="Presence"
          icon={SignalIcon}
          control={
            <Selector
              label="Presence"
              isLabelHidden
              size="sm"
              width={CONTROL_WIDTH}
              value={settings.presence}
              onChange={(value) => update("presence", value)}
              options={[
                { value: "available", label: "Available" },
                { value: "busy", label: "Busy" },
                { value: "away", label: "Away" },
              ]}
            />
          }
        />
      </SettingsCard>
    </VStack>
  )
}

function SecurityPanel({ settings, update }: PanelProps): React.JSX.Element {
  const unavailable = useUnavailableAction()

  return (
    <VStack gap={5}>
      <SettingsCard title="Sign-in">
        <SettingsRow
          title="Password"
          description="Last changed 4 months ago."
          icon={KeyIcon}
          control={
            <Button
              label="Change"
              variant="secondary"
              size="sm"
              onClick={() => unavailable("Changing the password")}
            />
          }
        />
        <SettingsRow
          title="Two-factor authentication"
          titleAccessory={<Token label="Recommended" size="sm" color="green" />}
          description="Ask for a code from your authenticator app at sign-in."
          icon={ShieldIcon}
          control={
            <Switch
              label="Two-factor authentication"
              isLabelHidden
              value={settings.twoFactor}
              onChange={(value) => update("twoFactor", value)}
            />
          }
        />
        <SettingsRow
          title="Passkeys"
          icon={FingerprintIcon}
          description="No passkeys yet."
          control={
            <Button
              label="Add passkey"
              variant="secondary"
              size="sm"
              onClick={() => unavailable("Adding a passkey")}
            />
          }
        />
      </SettingsCard>

      <SettingsCard title="Active sessions">
        <SettingsRow
          title="MacBook Pro · Chrome"
          titleAccessory={<Token label="This device" size="sm" />}
          description="San Francisco, California · Active now"
          icon={DesktopIcon}
        />
        <SettingsRow
          title="iPhone 15 · Safari"
          description="San Francisco, California · 2 hours ago"
          icon={MobileIcon}
          control={
            <Button
              label="Sign out"
              variant="ghost"
              size="sm"
              onClick={() => unavailable("Signing out another device")}
            />
          }
        />
        <SettingsRow
          title="Windows · Edge"
          description="Austin, Texas · March 30 at 19:31"
          icon={DesktopIcon}
          control={
            <Button
              label="Sign out"
              variant="ghost"
              size="sm"
              onClick={() => unavailable("Signing out another device")}
            />
          }
        />
      </SettingsCard>
    </VStack>
  )
}

function BillingPanel({ settings, update }: PanelProps): React.JSX.Element {
  const unavailable = useUnavailableAction()

  return (
    <VStack gap={5}>
      <SettingsCard title="Plan">
        <SettingsRow
          title="Current plan"
          icon={PackageIcon}
          titleAccessory={<Token label="Team" size="sm" color="blue" />}
          description="$12 per seat, per month. Renews on April 1."
          control={
            <Button
              label="Upgrade"
              variant="primary"
              size="sm"
              onClick={() => unavailable("Plan upgrades")}
            />
          }
        />
        <SettingsRow
          title="Seats"
          icon={UsersIcon}
          description="18 of 25 seats in use."
          control={
            <Button
              label="Manage seats"
              variant="secondary"
              size="sm"
              onClick={() => unavailable("Seat management")}
            />
          }
        />
      </SettingsCard>

      <SettingsCard title="Invoices">
        <SettingsRow
          title="Billing email"
          icon={MailIcon}
          description="Where receipts and payment failures are sent."
          control={
            <TextInput
              label="Billing email"
              isLabelHidden
              type="email"
              size="sm"
              width={CONTROL_WIDTH}
              value={settings.billingEmail}
              onChange={(value) => update("billingEmail", value)}
            />
          }
        />
        <SettingsRow
          title="Email invoices"
          icon={DiscountIcon}
          description="Send a PDF copy every time we charge the card."
          control={
            <Switch
              label="Email invoices"
              isLabelHidden
              value={settings.emailInvoices}
              onChange={(value) => update("emailInvoices", value)}
            />
          }
        />
        <SettingsRow
          title="Payment method"
          description="Visa ending 4242 · Expires 09/28"
          icon={CreditCardIcon}
          control={
            <Button
              label="Update"
              variant="secondary"
              size="sm"
              onClick={() => unavailable("Payment method updates")}
            />
          }
        />
      </SettingsCard>
    </VStack>
  )
}

/* ------------------------------------------------------------------ *
 * The theme picker: a radio group of pictures
 * ------------------------------------------------------------------ */

/**
 * A miniature of the app used as a theme swatch: a title bar and a card of rows.
 *
 * A nested `Theme` re-declares semantic tokens for the mode it is drawing, so a
 * Light swatch stays light in a dark app without any copied colours.
 */
function ThemePreviewCanvas({ mode }: { readonly mode: "light" | "dark" }): React.JSX.Element {
  const canvas = (
    <VStack padding={2} gap={1.5} height="100%" className="bg-tint">
      <VStack gap={1} align="center">
        <VStack className="h-1 w-2/3 rounded-full bg-line-emphasized" />
        <VStack className="h-1 w-1/2 rounded-full bg-line-emphasized" />
      </VStack>
      <StackItem size="fill">
        <VStack padding={2} gap={1} justify="center" height="100%" className="bg-pane">
          {[0, 1, 2].map((row) => (
            <VStack key={row} className="h-1 w-1/2 rounded-full bg-line-emphasized" />
          ))}
        </VStack>
      </StackItem>
    </VStack>
  )

  return (
    <Theme theme={themes.neutral} mode={mode}>
      {canvas}
    </Theme>
  )
}

function ThemePreviewMock({
  scheme,
}: {
  readonly scheme: SettingsState["theme"]
}): React.JSX.Element {
  return (
    <AspectRatio ratio={3 / 2} className="pointer-events-none">
      <VStack aria-hidden="true" height="100%" className="overflow-hidden rounded-surface">
        {scheme === "system" ? (
          <HStack gap={0} height="100%">
            <StackItem size="fill">
              <ThemePreviewCanvas mode="light" />
            </StackItem>
            <StackItem size="fill">
              <ThemePreviewCanvas mode="dark" />
            </StackItem>
          </HStack>
        ) : (
          <ThemePreviewCanvas mode={scheme} />
        )}
      </VStack>
    </AspectRatio>
  )
}

/**
 * The choices as pictures of what they do.
 *
 * `SelectableCard` owns the selection ring, pressed semantics, hover, and focus
 * ring. Clicking the card — not its hidden checkbox — is the interaction, so a
 * test drives the card surface.
 */
function ThemeChoiceCards({
  value,
  onChange,
}: {
  readonly value: SettingsState["theme"]
  readonly onChange: (value: SettingsState["theme"]) => void
}): React.JSX.Element {
  return (
    <Grid
      role="radiogroup"
      aria-label="Color theme"
      columns={{ minWidth: 96, max: 3 }}
      gap={2}
      maxWidth={480}
    >
      {THEME_CHOICES.map((choice) => {
        const isSelected = choice.value === value
        return (
          <SelectableCard
            key={choice.value}
            label={choice.label}
            isSelected={isSelected}
            padding={2}
            onChange={() => {
              if (!isSelected) onChange(choice.value)
            }}
          >
            <VStack gap={1.5}>
              <ThemePreviewMock scheme={choice.scheme} />
              <HStack gap={1} align="center" justify="center">
                <Icon icon={choice.icon} size="sm" color="secondary" />
                <Text
                  type="supporting"
                  {...(isSelected ? { weight: "semibold" as const } : {})}
                >
                  {choice.label}
                </Text>
              </HStack>
            </VStack>
          </SelectableCard>
        )
      })}
    </Grid>
  )
}

/**
 * The sample sets the body font token rather than `font-family` on the words:
 * Astryx's type rules resolve the token, so re-declaring it re-points every
 * `Text` inside the preview. It rides on `style` because a custom property is
 * not expressible as a component prop.
 */
function faceStyle(stack: string): CSSProperties {
  const style: Record<string, string> = { "--font-family-body": stack }
  return style
}

function FontPreview({ value }: { readonly value: string }): React.JSX.Element {
  const font = interfaceFont(value)
  return (
    <Card padding={3} width="100%">
      <VStack gap={1} style={faceStyle(font.stack)}>
        <Text type="label">Weekly digest</Text>
        <Text type="supporting" color="secondary">
          Eight threads moved while you were away, and three are waiting on you.
        </Text>
      </VStack>
    </Card>
  )
}

function AppearancePanel({ settings, update }: PanelProps): React.JSX.Element {
  return (
    <VStack gap={5}>
      {/* Unlabelled on purpose: a "Theme" heading under an "Appearance" title
          says the same word twice. */}
      <SettingsCard>
        <SettingsRow
          title="Color theme"
          icon={PaintBrushIcon}
          description="Applies to this window only."
          detail={
            <ThemeChoiceCards
              value={settings.theme}
              onChange={(value) => update("theme", value)}
            />
          }
        />
        <SettingsRow
          title="Accent color"
          icon={SwatchIcon}
          description="Used for links, selection, and primary buttons."
          control={
            <Selector
              label="Accent color"
              isLabelHidden
              size="sm"
              width={CONTROL_WIDTH}
              value={settings.accent}
              onChange={(value) => update("accent", value)}
              options={[
                { value: "blue", label: "Blue" },
                { value: "teal", label: "Teal" },
                { value: "purple", label: "Purple" },
                { value: "orange", label: "Orange" },
              ]}
            />
          }
        />
      </SettingsCard>

      <SettingsCard title="Typography">
        <SettingsRow
          title="Interface font"
          icon={DocumentIcon}
          description="Menus, labels, and message text."
          control={
            <Selector
              label="Interface font"
              isLabelHidden
              size="sm"
              width={CONTROL_WIDTH}
              value={settings.font}
              onChange={(value) => update("font", value)}
              options={INTERFACE_FONTS.map((font) => ({
                value: font.value,
                label: font.label,
              }))}
            />
          }
          detail={<FontPreview value={settings.font} />}
        />
      </SettingsCard>

      <SettingsCard title="Layout">
        <SettingsRow
          title="Interface density"
          icon={MenuIcon}
          description="How much breathing room rows and lists get."
          control={
            <SegmentedControl
              label="Interface density"
              size="sm"
              value={settings.density}
              onChange={(value) => update("density", value)}
            >
              <SegmentedControlItem value="comfortable" label="Comfortable" />
              <SegmentedControlItem value="compact" label="Compact" />
            </SegmentedControl>
          }
        />
        <SettingsRow
          title="Reduce motion"
          icon={RaiseHandIcon}
          description="Skip transitions and animated transforms."
          control={
            <Switch
              label="Reduce motion"
              isLabelHidden
              value={settings.reduceMotion}
              onChange={(value) => update("reduceMotion", value)}
            />
          }
        />
      </SettingsCard>
    </VStack>
  )
}

function NotificationsPanel({ settings, update }: PanelProps): React.JSX.Element {
  return (
    <VStack gap={5}>
      <SettingsCard title="Email">
        <SettingsRow
          title="Mentions"
          description="Someone types your name."
          icon={MentionIcon}
          control={
            <Switch
              label="Email me about mentions"
              isLabelHidden
              value={settings.emailMentions}
              onChange={(value) => update("emailMentions", value)}
            />
          }
        />
        <SettingsRow
          title="Comments"
          description="Replies on threads you are part of."
          icon={ConversationIcon}
          control={
            <Switch
              label="Email me about comments"
              isLabelHidden
              value={settings.emailComments}
              onChange={(value) => update("emailComments", value)}
            />
          }
        />
        <SettingsRow
          title="Weekly digest"
          description="One summary every Monday morning."
          icon={MailIcon}
          control={
            <Switch
              label="Send the weekly digest"
              isLabelHidden
              value={settings.weeklyDigest}
              onChange={(value) => update("weeklyDigest", value)}
            />
          }
        />
      </SettingsCard>

      <SettingsCard title="Desktop">
        <SettingsRow
          title="Desktop notifications"
          icon={DesktopIcon}
          description="Requires permission from the operating system."
          control={
            <Switch
              label="Desktop notifications"
              isLabelHidden
              value={settings.desktopAlerts}
              onChange={(value) => update("desktopAlerts", value)}
            />
          }
        />
        <SettingsRow
          title="Play a sound"
          icon={AudioIcon}
          control={
            <Switch
              label="Play a sound"
              isLabelHidden
              value={settings.notificationSounds}
              onChange={(value) => update("notificationSounds", value)}
            />
          }
        />
        <SettingsRow
          title="Quiet hours"
          description="Hold notifications and deliver them in the morning."
          icon={ClockIcon}
          control={
            <Selector
              label="Quiet hours"
              isLabelHidden
              size="sm"
              width={CONTROL_WIDTH}
              value={settings.quietHours}
              onChange={(value) => update("quietHours", value)}
              options={[
                { value: "none", label: "Off" },
                { value: "evening", label: "18:00 – 09:00" },
                { value: "night", label: "22:00 – 07:00" },
              ]}
            />
          }
        />
      </SettingsCard>
    </VStack>
  )
}

/* ------------------------------------------------------------------ *
 * Keyboard shortcuts
 * ------------------------------------------------------------------ */

/**
 * The rebinding capture: an input that swallows every keystroke and reports the
 * chord instead of typing it.
 *
 * It stays an input on purpose: shortcut dispatchers skip events whose target is
 * editable, so a recorder built from a plain box would fire the very shortcut it
 * is trying to record. The value is pinned to "" and every keydown is
 * prevented, which is what keeps it empty.
 */
function ShortcutRecorder({
  onCapture,
  onCancel,
}: {
  readonly onCapture: (chord: Chord) => void
  readonly onCancel: () => void
}): React.JSX.Element {
  const handleKeyDown = useCallback(
    (event: React.KeyboardEvent) => {
      event.preventDefault()
      event.stopPropagation()

      if (event.key === "Escape") {
        onCancel()
        return
      }
      // A modifier alone is not a chord: wait for the key it modifies.
      if (["Control", "Meta", "Alt", "Shift"].includes(event.key)) return

      onCapture({
        mod: event.metaKey || event.ctrlKey,
        shift: event.shiftKey,
        alt: event.altKey,
        key: event.key,
      })
    },
    [onCancel, onCapture],
  )

  return (
    <TextInput
      label="Type a shortcut"
      isLabelHidden
      placeholder="Type it"
      size="sm"
      width={RECORDER_WIDTH}
      value=""
      hasAutoFocus
      onKeyDown={handleKeyDown}
      onBlur={onCancel}
    />
  )
}

function ShortcutRow({
  def,
  chord,
  isEnabled,
  isCustom,
  onRebind,
  onToggle,
  onReset,
}: {
  readonly def: ShortcutDef
  readonly chord: Chord
  readonly isEnabled: boolean
  readonly isCustom: boolean
  readonly onRebind: (chord: Chord) => void
  readonly onToggle: () => void
  readonly onReset: () => void
}): React.JSX.Element {
  const [isRecording, setIsRecording] = useState(false)

  return (
    <SettingsRow
      title={def.label}
      icon={def.icon}
      control={
        <HStack gap={2} align="center">
          {isCustom && (
            <IconButton
              label={`Reset ${def.label} to its default`}
              icon={<Icon icon={UndoIcon} size="sm" xstyle={rtlStyles.mirror} />}
              variant="ghost"
              size="sm"
              onClick={onReset}
            />
          )}
          {isRecording ? (
            <ShortcutRecorder
              onCapture={(next) => {
                onRebind(next)
                setIsRecording(false)
              }}
              onCancel={() => {
                setIsRecording(false)
              }}
            />
          ) : (
            <Button
              // `Kbd` is the content and `label` stays the words: Astryx makes
              // `label` the accessible name as soon as there is content, so the
              // keycaps are what you see and the chord is what is announced.
              label={isEnabled ? chordLabel(chord) : "No shortcut"}
              variant="ghost"
              size="sm"
              isDisabled={!isEnabled}
              tooltip={isEnabled ? "Click to change" : "Switch it on to rebind it"}
              onClick={() => {
                setIsRecording(true)
              }}
            >
              {isEnabled ? <Kbd keys={chordKeys(chord)} /> : undefined}
            </Button>
          )}
          <Tooltip content={isEnabled ? "Disable" : "Enable"}>
            <Switch
              size="sm"
              label={`${def.label} shortcut`}
              isLabelHidden
              value={isEnabled}
              onChange={onToggle}
            />
          </Tooltip>
        </HStack>
      }
    />
  )
}

/**
 * Every shortcut on one card: the binding as keycaps you can click to rebind,
 * and a switch to turn it off entirely.
 *
 * Overrides are a sparse map rather than a copy of the list, so "custom" is a
 * fact about the map (the key is present) rather than a comparison that has to
 * be kept honest.
 */
function ShortcutsPanel(): React.JSX.Element {
  const [overrides, setOverrides] = useState<Record<string, Chord | false>>({})
  const hasOverrides = Object.keys(overrides).length > 0

  const setOverride = (id: string, value: Chord | false): void => {
    setOverrides((current) => ({ ...current, [id]: value }))
  }
  const clearOverride = (id: string): void => {
    setOverrides((current) => {
      const next = { ...current }
      Reflect.deleteProperty(next, id)
      return next
    })
  }

  return (
    <SettingsCard title="Shortcuts">
      {SHORTCUTS.map((def) => {
        const resolved = overrides[def.id] ?? def.binding
        const isEnabled = resolved !== false
        return (
          <ShortcutRow
            key={def.id}
            def={def}
            chord={isEnabled ? resolved : def.binding}
            isEnabled={isEnabled}
            isCustom={overrides[def.id] != null && overrides[def.id] !== false}
            onRebind={(chord) => {
              setOverride(def.id, chord)
            }}
            onToggle={() => {
              if (isEnabled) {
                setOverride(def.id, false)
              } else {
                clearOverride(def.id)
              }
            }}
            onReset={() => {
              clearOverride(def.id)
            }}
          />
        )
      })}
      {hasOverrides && (
        // A row of its own at the foot of the group, so it takes the card's
        // divider above it like any other row.
        <VStack padding={ROW_PADDING}>
          <HStack>
            <Button
              label="Reset all to defaults"
              variant="ghost"
              size="sm"
              icon={<Icon icon={UndoIcon} size="sm" xstyle={rtlStyles.mirror} />}
              onClick={() => {
                setOverrides({})
              }}
            />
          </HStack>
        </VStack>
      )}
    </SettingsCard>
  )
}

function LanguagePanel({ settings, update }: PanelProps): React.JSX.Element {
  return (
    <SettingsCard title="Language & region">
      <SettingsRow
        title="Language"
        icon={LanguageIcon}
        description="Used across menus, buttons, and dialogs."
        control={
          <Selector
            label="Language"
            isLabelHidden
            size="sm"
            width={CONTROL_WIDTH}
            value={settings.language}
            onChange={(value) => update("language", value)}
            options={[
              { value: "en-US", label: "English (US)" },
              { value: "en-GB", label: "English (UK)" },
              { value: "fr", label: "Français" },
              { value: "de", label: "Deutsch" },
              { value: "ja", label: "日本語" },
            ]}
          />
        }
      />
      <SettingsRow
        title="Region format"
        icon={LocationIcon}
        description="Dates, numbers, and currency."
        control={
          <Selector
            label="Region format"
            isLabelHidden
            size="sm"
            width={CONTROL_WIDTH}
            value={settings.region}
            onChange={(value) => update("region", value)}
            options={[
              { value: "US", label: "United States" },
              { value: "GB", label: "United Kingdom" },
              { value: "DE", label: "Germany" },
              { value: "JP", label: "Japan" },
            ]}
          />
        }
      />
      <SettingsRow
        title="Time zone"
        icon={GlobeIcon}
        description="Used for scheduling and every timestamp you see."
        control={
          <Selector
            label="Time zone"
            isLabelHidden
            size="sm"
            width={CONTROL_WIDTH}
            value={settings.timezone}
            onChange={(value) => update("timezone", value)}
            options={[
              // Zone first, offset second: led by the offset, every option
              // starts with the same five characters and the list can only be
              // read to its end.
              { value: "PT", label: "Pacific (GMT-08:00)" },
              { value: "MT", label: "Mountain (GMT-07:00)" },
              { value: "CT", label: "Central (GMT-06:00)" },
              { value: "ET", label: "Eastern (GMT-05:00)" },
              { value: "UTC", label: "UTC (GMT+00:00)" },
            ]}
          />
        }
      />
      <SettingsRow
        title="Start the week on"
        icon={ScheduleIcon}
        control={
          <SegmentedControl
            label="Start the week on"
            size="sm"
            value={settings.weekStart}
            onChange={(value) => update("weekStart", value)}
          >
            <SegmentedControlItem value="sun" label="Sunday" />
            <SegmentedControlItem value="mon" label="Monday" />
          </SegmentedControl>
        }
      />
    </SettingsCard>
  )
}

function PrivacyPanel({ settings, update }: PanelProps): React.JSX.Element {
  const unavailable = useUnavailableAction()
  const confirm = useImperativeAlertDialog()

  return (
    <VStack gap={5}>
      <SettingsCard title="Visibility">
        <SettingsRow
          title="Discoverable by email"
          icon={SearchIcon}
          description="Let people find your profile by searching your address."
          control={
            <Switch
              label="Discoverable by email"
              isLabelHidden
              value={settings.discoverable}
              onChange={(value) => update("discoverable", value)}
            />
          }
        />
        <SettingsRow
          title="Read receipts"
          icon={EyeIcon}
          description="Show people when you have read their message."
          control={
            <Switch
              label="Read receipts"
              isLabelHidden
              value={settings.readReceipts}
              onChange={(value) => update("readReceipts", value)}
            />
          }
        />
        <SettingsRow
          title="Activity status"
          icon={SignalIcon}
          description="Show a green dot while you are online."
          control={
            <Switch
              label="Activity status"
              isLabelHidden
              value={settings.activityStatus}
              onChange={(value) => update("activityStatus", value)}
            />
          }
        />
      </SettingsCard>

      <SettingsCard title="Your data">
        <SettingsRow
          title="Personalized suggestions"
          description="Use your activity to rank what you see first."
          icon={SparklesIcon}
          control={
            <Switch
              label="Personalized suggestions"
              isLabelHidden
              value={settings.personalization}
              onChange={(value) => update("personalization", value)}
            />
          }
        />
        <SettingsRow
          title="Export my data"
          description="Everything this account holds, as a download."
          icon={DownloadIcon}
          control={
            <Button
              label="Request export"
              variant="secondary"
              size="sm"
              onClick={() => unavailable("Data export")}
            />
          }
        />
        <SettingsRow
          title="Delete my account"
          description="OpenAgent runs on this machine and has no hosted account."
          icon={DeleteIcon}
          control={
            <Button
              label="Delete"
              variant="destructive"
              size="sm"
              onClick={() =>
                confirm.show({
                  title: "No account to delete",
                  description:
                    "OpenAgent stores your data locally. There is no hosted account, so this action has nothing to remove.",
                  actionLabel: "Close",
                  onAction: () => {
                    confirm.hide()
                  },
                })
              }
            />
          }
        />
      </SettingsCard>
      {confirm.element}
    </VStack>
  )
}

function IntegrationsPanel(): React.JSX.Element {
  const unavailable = useUnavailableAction()

  return (
    <SettingsCard title="Connected apps">
      <SettingsRow
        title="Calendar"
        description="Connected as alex@example.com"
        icon={ScheduleIcon}
        control={
          <Button
            label="Disconnect"
            variant="ghost"
            size="sm"
            onClick={() => unavailable("Calendar integration")}
          />
        }
      />
      <SettingsRow
        title="File storage"
        description="Attach files straight from your drive."
        icon={FolderIcon}
        control={
          <Button
            label="Connect"
            variant="secondary"
            size="sm"
            onClick={() => unavailable("File storage integration")}
          />
        }
      />
      <SettingsRow
        title="Chat"
        description="Post updates to a channel when work ships."
        icon={ConversationIcon}
        control={
          <Button
            label="Connect"
            variant="secondary"
            size="sm"
            onClick={() => unavailable("Chat integration")}
          />
        }
      />
    </SettingsCard>
  )
}

function DeveloperPanel({ settings, update }: PanelProps): React.JSX.Element {
  return (
    <VStack gap={5}>
      <SettingsCard title="API">
        <SettingsRow
          title="API access"
          description="Issue tokens that act on your behalf."
          icon={CodeIcon}
          control={
            <Switch
              label="API access"
              isLabelHidden
              value={settings.apiAccess}
              onChange={(value) => update("apiAccess", value)}
            />
          }
        />
        <SettingsRow
          title="Webhook URL"
          icon={LinkIcon}
          description="We POST an event here whenever something changes."
          control={
            <TextInput
              label="Webhook URL"
              isLabelHidden
              size="sm"
              width={CONTROL_WIDTH}
              placeholder="https://example.com/hooks"
              isDisabled={!settings.apiAccess}
              value={settings.webhookUrl}
              onChange={(value) => update("webhookUrl", value)}
            />
          }
        />
      </SettingsCard>

      <SettingsCard title="Pre-release">
        <SettingsRow
          title="Early access features"
          icon={ExperimentIcon}
          titleAccessory={<Token label="Beta" size="sm" color="purple" />}
          description="Unfinished work, turned on for this account only."
          control={
            <Switch
              label="Early access features"
              isLabelHidden
              value={settings.earlyAccess}
              onChange={(value) => update("earlyAccess", value)}
            />
          }
        />
        <SettingsRow
          title="Verbose logging"
          icon={DocumentSearchIcon}
          description="Write a detailed trace to the developer console."
          control={
            <Switch
              label="Verbose logging"
              isLabelHidden
              value={settings.verboseLogging}
              onChange={(value) => update("verboseLogging", value)}
            />
          }
        />
      </SettingsCard>
    </VStack>
  )
}

/**
 * The body for a preference panel. Runtime panels are rendered by the dialog,
 * which owns the provider/plugin/sidecar wiring; every entry here is reachable
 * from the same registry, so a panel cannot be dropped by being forgotten.
 */
export function SettingsPanelBody({
  panel,
  settings,
  update,
}: {
  readonly panel: PreferencePanelId
} & PanelProps): React.JSX.Element | null {
  switch (panel) {
    case "profile":
      return <ProfilePanel settings={settings} update={update} />
    case "security":
      return <SecurityPanel settings={settings} update={update} />
    case "billing":
      return <BillingPanel settings={settings} update={update} />
    case "appearance":
      return <AppearancePanel settings={settings} update={update} />
    case "notifications":
      return <NotificationsPanel settings={settings} update={update} />
    case "shortcuts":
      return <ShortcutsPanel />
    case "language":
      return <LanguagePanel settings={settings} update={update} />
    case "privacy":
      return <PrivacyPanel settings={settings} update={update} />
    case "integrations":
      return <IntegrationsPanel />
    case "developer":
      return <DeveloperPanel settings={settings} update={update} />
    default:
      return null
  }
}
