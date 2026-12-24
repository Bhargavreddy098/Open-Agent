//! Codex-inspired neutral design tokens, iconography, and motion primitives.
//!
//! Raw hex literals live exclusively in this crate so all feature crates consume
//! semantic colors via `cx.theme()` as required by the GPUI Kit Coding Guides.

mod icons;
mod motion;
mod motion_system;
mod reveal;
mod skeleton;
mod timer;
mod verbs;

pub use icons::{
    FileIconTone, agent_state_color, agent_state_icon, file_icon_for, tool_category_icon,
    tool_status_color, tool_status_icon,
};
pub use motion::{
    MotionDiv, PULSE_DURATION, REVEAL_DURATION, agent_state_pill, fade_reveal, fade_reveal_delayed,
    fade_reveal_staggered, format_duration_ms, format_tokens, live_beacon, motion_div,
    motion_fade_up, motion_slide_x, motion_spring_in, pulse_dot,
};
pub use motion_system::{
    CINEMATIC_DURATION, COMPONENT_DURATION, EasingPreset, MICRO_DURATION, MotionDuration,
    MotionPresence, PAGE_DURATION, PANEL_DURATION, PresencePhase, STAGGER_MAX_INDEX, STAGGER_STEP,
    ambient_animation, duration_ms, ease_emphasized, ease_enter, ease_exit, ease_standard,
    motion_duration, motion_duration_ms, motion_is_full, motion_is_off, motion_is_reduced,
    motion_loops_enabled, motion_preference, motion_stagger, motion_stagger_enabled,
    reveal_animation, set_motion_preference, spring_gentle, spring_precise, spring_snappy,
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

/// Renders the rounded-square `affectui` brand mark adapting to light and dark themes.
pub fn affectui_mark(size: gpui_kit::Pixels, cx: &App) -> Div {
    let dark = is_dark(cx);
    let bg = if dark {
        rgb(0xf4_f4_f5)
    } else {
        rgb(0x0014_1416)
    };
    let fg = if dark {
        rgb(0x0014_1416)
    } else {
        rgb(0xff_ff_ff)
    };
    let inner = size * 0.44;
    let hole = size * 0.20;
    div()
        .size(size)
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded(size * 0.28)
        .bg(bg)
        .child(
            div()
                .size(inner)
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(fg)
                .child(div().size(hole).rounded_full().bg(bg)),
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
    /// Crisp light neutral palette aligned with the Kestrel Studio Stitch design tokens.
    pub fn light() -> Self {
        Self {
            obsidian: rgb(0x11_18_27).into(),
            graphite: rgb(0x5f_66_73).into(),
            smoke: rgb(0x9c_a3_af).into(),
            paper: rgb(0xff_ff_ff).into(),
            sidebar: rgb(0xf4_f4_f5).into(),
            ash: rgb(0xea_ec_ee).into(),
            hairline: rgb(0xe5_e7_eb).into(),
            hairline_strong: rgb(0xd1_d5_db).into(),
            whisper: rgb(0xf3_f4_f6).into(),
            primary_hover: rgb(0x1b_1b_1e).into(),
            success: rgb(0x15_80_3d).into(),
            warning: rgb(0xea_58_0c).into(),
            danger: rgb(0xba_1a_1a).into(),
            info: rgb(0x3b_82_f6).into(),
        }
    }

    /// Deep charcoal dark palette aligned with the Kestrel Studio Stitch dark tokens.
    pub fn dark() -> Self {
        Self {
            obsidian: rgb(0xe5_e2_e1).into(),
            graphite: rgb(0x9c_a3_af).into(),
            smoke: rgb(0x91_90_95).into(),
            paper: rgb(0x1c_1b_1c).into(),
            sidebar: rgb(0x14_13_13).into(),
            ash: rgb(0x35_34_35).into(),
            hairline: rgb(0x47_46_4b).into(),
            hairline_strong: rgb(0x63_62_68).into(),
            whisper: rgb(0x2b_2a_2a).into(),
            primary_hover: rgb(0xc8_c5_ca).into(),
            success: rgb(0x4a_de_80).into(),
            warning: rgb(0xfb_bf_24).into(),
            danger: rgb(0xff_b4_ab).into(),
            info: rgb(0x60_a5_fa).into(),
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
        theme.font_size = px(13.5);
        theme.radius = px(8.);
        theme.radius_lg = px(16.);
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
        theme.colors.secondary_hover = tokens.whisper;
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
        theme.colors.popover = tokens.paper;
        theme.colors.popover_foreground = tokens.obsidian;
        theme.colors.table_head = tokens.ash;
        theme.colors.table_head_foreground = tokens.obsidian;
        theme.colors.table_hover = tokens.whisper;
        theme.colors.table_row_border = tokens.hairline;
        theme.colors.title_bar = tokens.sidebar;
        theme.colors.title_bar_border = tokens.hairline;
        theme.colors.ring = tokens.hairline_strong;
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

/// Returns a subtle elevation shadow suitable for popovers, composers, and modals.
pub fn subtle_shadow() -> Vec<gpui_kit::BoxShadow> {
    vec![
        gpui_kit::BoxShadow {
            color: rgba(0x00_00_00_08).into(),
            offset: gpui_kit::point(px(0.), px(4.)),
            blur_radius: px(12.),
            spread_radius: px(0.),
            inset: false,
        },
        gpui_kit::BoxShadow {
            color: rgba(0x00_00_00_0c).into(),
            offset: gpui_kit::point(px(0.), px(1.)),
            blur_radius: px(2.),
            spread_radius: px(0.),
            inset: false,
        },
    ]
}

/// Returns a delicate card elevation shadow matching the `affectui` composer and sidebar cards.
pub fn card_shadow() -> Vec<gpui_kit::BoxShadow> {
    vec![
        gpui_kit::BoxShadow {
            color: rgba(0x00_00_00_06).into(),
            offset: gpui_kit::point(px(0.), px(2.)),
            blur_radius: px(8.),
            spread_radius: px(0.),
            inset: false,
        },
        gpui_kit::BoxShadow {
            color: rgba(0x00_00_00_0a).into(),
            offset: gpui_kit::point(px(0.), px(1.)),
            blur_radius: px(2.),
            spread_radius: px(0.),
            inset: false,
        },
    ]
}

/// Returns a hairline transparent color for invisible borders without layout shift.
pub fn transparent_color() -> Hsla {
    rgba(0x00_00_00_00).into()
}
