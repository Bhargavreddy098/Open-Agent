//! Codex-inspired neutral design tokens, iconography, and motion primitives.
//!
//! Raw hex literals live exclusively in this crate so all feature crates consume
//! semantic colors via `cx.theme()` as required by the GPUI Kit Coding Guides.

/// Shared component primitives.
pub mod components;
/// Bundled font assets and their registration.
pub mod fonts;
mod icons;
/// Native motion engine and its GPUI wrappers.
pub mod motion;
mod reveal;
/// Development-only typography and component showcase.
#[cfg(debug_assertions)]
pub mod showcase;
/// Development-only interactive motion showcase.
#[cfg(debug_assertions)]
#[path = "showcase_motion.rs"]
pub mod showcase_motion;
mod skeleton;
mod timer;
/// Numeric design tokens: spacing, radius, elevation, border and sizing.
pub mod tokens;
/// Numerical type scale and semantic typography roles.
pub mod typography;
mod verbs;

pub use components::{
    Badge, BadgeTone, ButtonVariant, ControlSize, Divider, EmptyState, Field, Keycap, ListRow,
    Progress, Segmented, SegmentedItem, Spinner, StatusIndicator, StatusTone, TextField, button,
    dropdown_trigger, focus_ring, hairline_shadow, icon_button, menu_item, menu_surface, panel,
};
pub use tokens::*;
pub use typography::{TypeFamily, TypeRole, TypeStep, TypographyExt};

pub use icons::{
    FileIconTone, agent_state_color, agent_state_icon, file_icon_for, tool_category_icon,
    tool_status_color, tool_status_icon,
};
pub use motion::{
    Animator, CAMERA, CINEMATIC_DURATION, COMPONENT_DURATION, Clock, Curve, DRIFT, EasingPreset,
    ExitState, GLIDE, INSTANT, MAX_DELTA, MICRO_DURATION, MORPH, MotionDiv, MotionDuration,
    MotionId, MotionKind, MotionPresence, MotionProperty, OwnerId, PAGE_DURATION, PANEL_DURATION,
    POP, PULSE_DURATION, PresencePhase, Preset, REFLOW, REVEAL_DURATION, ReducedAction, SETTLE,
    SNAP, STAGGER_MAX_INDEX, STAGGER_STEP, Sample, Shape, Spring, SpringPair, SpringTrack,
    Transition, active_action, agent_state_pill, ambient_animation, duration_ms, ease_emphasized,
    ease_enter, ease_exit, ease_standard, fade_reveal, fade_reveal_delayed, fade_reveal_staggered,
    format_duration_ms, format_tokens, interpolate, live_beacon, motion_div, motion_duration,
    motion_duration_ms, motion_fade_up, motion_is_full, motion_is_off, motion_is_reduced,
    motion_loops_enabled, motion_preference, motion_slide_x, motion_spring_in, motion_stagger,
    motion_stagger_enabled, policy, pulse_dot, reduced_opacity, reveal_animation,
    set_motion_preference,
};
pub use reveal::{REVEAL_CHUNK_FADE, TextReveal, TextRevealState};
pub use skeleton::{Skeleton, SkeletonShape, skeleton_line_width};
pub use timer::{ElapsedClock, ElapsedTimer, format_elapsed};
pub use verbs::{VERB_CYCLE_INTERVAL, VerbCycler, VerbPack, deterministic_verb_order, select_verb};

use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode};
use gpui_kit::{
    App, AssetSource, Div, Hsla, ParentElement as _, Result, SharedString, Styled as _, div, px,
    rgb, rgba,
};
use openagent_protocol::ThemeAppearance;
use std::borrow::Cow;

/// Asset path of the double-circle `openagent` brand mark SVG.
pub const OPENAGENT_MARK_PATH: &str = "openagent/mark.svg";

/// Exact `OpenAgentMark` SVG ported from `apps/web/src/components/TitleBar.tsx`.
pub const OPENAGENT_MARK_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none"><circle cx="12" cy="12" r="8.5" stroke="currentColor" stroke-width="1.75"/><circle cx="12" cy="12" r="3" stroke="currentColor" stroke-width="1.5"/></svg>"#;

/// Combined asset source serving the custom `openagent` mark plus the complete
/// bundled Lucide icon catalog from `gpui_kit::assets::AllAssets`.
#[derive(Clone, Copy, Debug, Default)]
pub struct OpenAgentAssets;

impl AssetSource for OpenAgentAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == OPENAGENT_MARK_PATH {
            return Ok(Some(Cow::Borrowed(OPENAGENT_MARK_SVG)));
        }
        gpui_kit::assets::AllAssets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut items = gpui_kit::assets::AllAssets.list(path)?;
        if OPENAGENT_MARK_PATH.starts_with(path) {
            items.push(SharedString::from(OPENAGENT_MARK_PATH));
        }
        Ok(items)
    }
}

/// Renders the `openagent` double-circle brand mark using crisp nested borders.
pub fn openagent_mark(size: gpui_kit::Pixels, color: Hsla) -> gpui_kit::Div {
    let inner = size * 0.36;
    gpui_kit::div()
        .size(size)
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded_full()
        .border(px(1.5))
        .border_color(color)
        .child(
            gpui_kit::div()
                .size(inner)
                .rounded_full()
                .border(px(1.25))
                .border_color(color),
        )
}

/// Renders three compact multi-color app icon badges for the composer `Connect apps` tray.
pub fn connect_app_badges() -> Div {
    let gmail_red: Hsla = rgb(0xea_43_35).into();
    let gmail_blue: Hsla = rgb(0x42_85_f4).into();
    let gmail_green: Hsla = rgb(0x34_a8_53).into();
    let gmail_yellow: Hsla = rgb(0xfb_bc_05).into();
    let slack_blue: Hsla = rgb(0x36_c5_f0).into();
    let slack_green: Hsla = rgb(0x2e_b6_7d).into();
    let slack_red: Hsla = rgb(0xe0_1e_5a).into();
    let slack_yellow: Hsla = rgb(0xec_b2_2e).into();
    let app_purple: Hsla = rgb(0x7b_68_ee).into();
    let app_pink: Hsla = rgb(0xfd_71_af).into();
    let app_teal: Hsla = rgb(0x49_cc_f9).into();

    div()
        .flex()
        .items_center()
        .gap_1()
        .flex_shrink_0()
        // Gmail-inspired miniature mark
        .child(
            div()
                .relative()
                .w(px(14.))
                .h(px(11.))
                .rounded(px(2.))
                .overflow_hidden()
                .flex()
                .items_end()
                .justify_between()
                .bg(rgb(0xff_ff_ff))
                .child(div().w(px(3.5)).h_full().bg(gmail_blue))
                .child(div().w(px(3.5)).h(px(5.)).bg(gmail_red))
                .child(div().w(px(3.5)).h(px(4.)).bg(gmail_yellow))
                .child(div().w(px(3.5)).h_full().bg(gmail_green)),
        )
        // Slack-inspired 2x2 dot mark
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(1.5))
                .size(px(13.))
                .items_center()
                .justify_center()
                .child(
                    div()
                        .flex()
                        .gap(px(1.5))
                        .child(div().size(px(5.)).rounded_full().bg(slack_blue))
                        .child(div().size(px(5.)).rounded_full().bg(slack_green)),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(1.5))
                        .child(div().size(px(5.)).rounded_full().bg(slack_red))
                        .child(div().size(px(5.)).rounded_full().bg(slack_yellow)),
                ),
        )
        // ClickUp-inspired multi-color stacked mark
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .size(px(13.))
                .gap(px(1.5))
                .child(
                    div()
                        .flex()
                        .gap(px(1.))
                        .child(div().w(px(5.)).h(px(3.5)).rounded_full().bg(app_pink))
                        .child(div().w(px(5.)).h(px(3.5)).rounded_full().bg(app_teal)),
                )
                .child(div().w(px(10.)).h(px(3.5)).rounded_full().bg(app_purple)),
        )
}

/// Layered Codex-inspired neutral palette with restrained semantic status roles.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct OpenAgentTokens {
    /// Primary text and high-contrast focal CTA.
    pub obsidian: Hsla,
    /// Secondary captions, metadata, and helper text.
    pub graphite: Hsla,
    /// Tertiary labels, disabled states, icon strokes.
    pub smoke: Hsla,
    /// Base workspace canvas surface.
    pub paper: Hsla,
    /// Elevated card and popover surface.
    pub elevated: Hsla,
    /// Slightly recessed chrome surface (sidebar, title bar, status bar).
    pub sidebar: Hsla,
    /// Subtle plane shift for elevated cards, code wells, and selections.
    pub ash: Hsla,
    /// Subtle hairline border.
    pub hairline: Hsla,
    /// Strong hairline border for active/focused elements.
    pub hairline_strong: Hsla,
    /// Quiet interactive hover tint.
    pub whisper: Hsla,
    /// Primary button hover fill.
    pub primary_hover: Hsla,
    /// Semantic success (verified, completed, added, connected).
    pub success: Hsla,
    /// Semantic warning (awaiting approval, dirty, retrying).
    pub warning: Hsla,
    /// Semantic danger (error, failed, denied, deleted).
    pub danger: Hsla,
    /// Semantic info (streaming, thinking, running tool).
    pub info: Hsla,
}

impl OpenAgentTokens {
    /// Crisp light neutral palette inspired by Codex and modern desktop coding tools.
    pub fn light() -> Self {
        Self {
            obsidian: rgb(0x17_17_17).into(),
            graphite: rgb(0x4d_4d_4d).into(),
            smoke: rgb(0x8f_8f_8f).into(),
            paper: rgb(0xfa_fa_fa).into(),
            elevated: rgb(0xff_ff_ff).into(),
            sidebar: rgb(0xfa_fa_fa).into(),
            ash: rgb(0xf2_f2_f2).into(),
            hairline: rgb(0xeb_eb_eb).into(),
            hairline_strong: rgb(0xd4_d4_d4).into(),
            whisper: rgb(0xf2_f2_f2).into(),
            primary_hover: rgb(0x38_38_38).into(),
            success: rgb(0x39_8e_4a).into(),
            warning: rgb(0xff_99_0a).into(),
            danger: rgb(0xe5_48_4d).into(),
            info: rgb(0x00_72_f5).into(),
        }
    }

    /// Deep obsidian dark palette inspired by Codex, Cursor, and Claude Code.
    pub fn dark() -> Self {
        Self {
            obsidian: rgb(0xed_ed_ed).into(),
            graphite: rgb(0xa1_a1_a1).into(),
            smoke: rgb(0x6f_6f_6f).into(),
            paper: rgb(0x0a_0a_0a).into(),
            elevated: rgb(0x11_11_11).into(),
            sidebar: rgb(0x0a_0a_0a).into(),
            ash: rgb(0x1a_1a_1a).into(),
            hairline: rgb(0x26_26_26).into(),
            hairline_strong: rgb(0x3a_3a_3a).into(),
            whisper: rgb(0x1f_1f_1f).into(),
            primary_hover: rgb(0xd4_d4_d4).into(),
            success: rgb(0x45_a5_57).into(),
            warning: rgb(0xff_99_0a).into(),
            danger: rgb(0xe5_48_4d).into(),
            info: rgb(0x52_ae_ff).into(),
        }
    }
}

/// Applies the requested [`ThemeAppearance`] to the global GPUI Kit theme.
pub fn apply_appearance(appearance: ThemeAppearance, cx: &mut App) {
    let mode = match appearance {
        ThemeAppearance::Dark => ThemeMode::Dark,
        ThemeAppearance::Light | ThemeAppearance::System | _ => ThemeMode::Light,
    };
    Theme::change(mode, None, cx);

    let tokens = match appearance {
        ThemeAppearance::Dark => OpenAgentTokens::dark(),
        ThemeAppearance::Light | ThemeAppearance::System | _ => OpenAgentTokens::light(),
    };

    Theme::update(cx, |theme| {
        theme.font_size = crate::typography::BODY.size;
        theme.font_family = fonts::UI_FAMILY.into();
        theme.mono_font_family = fonts::MONO_FAMILY.into();
        theme.radius = crate::tokens::MD;
        theme.radius_lg = px(12.);
        theme.shadow = true;

        theme.colors.background = tokens.paper;
        theme.colors.foreground = tokens.obsidian;
        theme.colors.muted = tokens.ash;
        theme.colors.muted_foreground = tokens.graphite;
        theme.colors.border = tokens.hairline;
        theme.colors.input = tokens.hairline;
        theme.colors.primary = tokens.obsidian;
        theme.colors.primary_hover = tokens.primary_hover;
        theme.colors.primary_active = tokens.primary_hover;
        theme.colors.primary_foreground = tokens.paper;
        theme.colors.secondary = tokens.ash;
        theme.colors.secondary_hover = tokens.hairline;
        theme.colors.secondary_active = tokens.ash;
        theme.colors.secondary_foreground = tokens.obsidian;
        theme.colors.accent = tokens.whisper;
        theme.colors.accent_foreground = tokens.obsidian;
        theme.colors.list_hover = tokens.whisper;
        theme.colors.list_active = tokens.ash;
        theme.colors.list_active_border = tokens.hairline_strong;
        theme.colors.sidebar = tokens.sidebar;
        theme.colors.sidebar_foreground = tokens.obsidian;
        theme.colors.sidebar_border = tokens.hairline;
        theme.colors.sidebar_accent = tokens.ash;
        theme.colors.sidebar_accent_foreground = tokens.obsidian;
        theme.colors.popover = tokens.elevated;
        theme.colors.popover_foreground = tokens.obsidian;
        theme.colors.table_head = tokens.ash;
        theme.colors.table_head_foreground = tokens.obsidian;
        theme.colors.table_hover = tokens.whisper;
        theme.colors.table_row_border = tokens.hairline;
        theme.colors.title_bar = tokens.sidebar;
        theme.colors.title_bar_border = tokens.hairline;
        theme.colors.ring = tokens.info;
        theme.colors.success = tokens.success;
        theme.colors.success_foreground = tokens.paper;
        theme.colors.warning = tokens.warning;
        theme.colors.warning_foreground = tokens.paper;
        theme.colors.danger = tokens.danger;
        theme.colors.danger_foreground = tokens.paper;
        theme.colors.info = tokens.info;
        theme.colors.info_foreground = tokens.paper;
    });
}

/// Returns `true` when the active GPUI Kit theme is dark mode.
pub fn is_dark(cx: &App) -> bool {
    cx.theme().mode.is_dark()
}

/// Slightly elevated surface for the floating prompt composer and interactive cards.
pub fn composer_surface(cx: &App) -> Hsla {
    if is_dark(cx) {
        rgb(0x11_11_11).into()
    } else {
        rgb(0xff_ff_ff).into()
    }
}

/// Elevated card surface used by settings panels and floating controls.
pub fn card_surface(cx: &App) -> Hsla {
    composer_surface(cx)
}

/// Quiet recessed surface for code wells, terminal consoles, and diff panes.
pub fn code_well_surface(cx: &App) -> Hsla {
    if is_dark(cx) {
        rgb(0x0a_0a_0a).into()
    } else {
        rgb(0xf2_f2_f2).into()
    }
}

/// Subtle header surface for terminal wells, diff headers, and inline strips.
pub fn well_header_surface(cx: &App) -> Hsla {
    if is_dark(cx) {
        rgb(0x15_15_15).into()
    } else {
        rgb(0xf2_f2_f2).into()
    }
}

/// Soft green tint for added diff lines tuned for legibility in both themes.
pub fn diff_add_bg(cx: &App) -> Hsla {
    if is_dark(cx) {
        rgba(0x22_c5_5e_1a).into()
    } else {
        rgba(0x16_a3_4a_14).into()
    }
}

/// Soft red tint for removed diff lines tuned for legibility in both themes.
pub fn diff_del_bg(cx: &App) -> Hsla {
    if is_dark(cx) {
        rgba(0xef_44_44_1a).into()
    } else {
        rgba(0xdc_26_26_14).into()
    }
}

/// Soft green tint for the `+` diff gutter lane.
pub fn diff_add_gutter_bg(cx: &App) -> Hsla {
    if is_dark(cx) {
        rgba(0x22_c5_5e_2c).into()
    } else {
        rgba(0x16_a3_4a_22).into()
    }
}

/// Soft red tint for the `-` diff gutter lane.
pub fn diff_del_gutter_bg(cx: &App) -> Hsla {
    if is_dark(cx) {
        rgba(0xef_44_44_2c).into()
    } else {
        rgba(0xdc_26_26_22).into()
    }
}

/// Subtle user message bubble surface distinct from the main canvas.
pub fn user_bubble_surface(cx: &App) -> Hsla {
    if is_dark(cx) {
        rgb(0x1a_1a_1a).into()
    } else {
        rgb(0xf2_f2_f2).into()
    }
}
