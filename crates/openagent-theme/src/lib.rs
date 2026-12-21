//! Codex-inspired neutral design tokens, iconography, and motion primitives.
//!
//! Raw hex literals live exclusively in this crate so all feature crates consume
//! semantic colors via `cx.theme()` as required by the GPUI Kit Coding Guides.

mod icons;
mod motion;

pub use icons::{
    FileIconTone, agent_state_color, agent_state_icon, file_icon_for, tool_category_icon,
    tool_status_color, tool_status_icon,
};
pub use motion::{
    PULSE_DURATION, REVEAL_DURATION, agent_state_pill, fade_reveal, format_duration_ms,
    format_tokens, live_beacon, pulse_dot,
};

use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode};
use gpui_kit::{
    App, AssetSource, Hsla, ParentElement as _, Result, SharedString, Styled as _, px, rgb, rgba,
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
    /// Crisp light neutral palette inspired by Codex & Linear light mode.
    pub fn light() -> Self {
        Self {
            obsidian: rgb(0x14_14_14).into(),
            graphite: rgb(0x5c_5c_63).into(),
            smoke: rgb(0x8c_8c_96).into(),
            paper: rgb(0xff_ff_ff).into(),
            sidebar: rgb(0xf7_f7_f8).into(),
            ash: rgb(0xef_ef_f1).into(),
            hairline: rgba(0x14_14_14_14).into(),
            hairline_strong: rgba(0x14_14_14_33).into(),
            whisper: rgba(0x14_14_14_08).into(),
            primary_hover: rgb(0x27_27_2a).into(),
            success: rgb(0x15_80_3d).into(),
            warning: rgb(0xb4_53_09).into(),
            danger: rgb(0xb9_1c_1c).into(),
            info: rgb(0x1d_4e_d8).into(),
        }
    }

    /// Deep graphite/obsidian dark palette inspired by Codex, Cursor & Claude Code.
    pub fn dark() -> Self {
        Self {
            obsidian: rgb(0xec_ec_ee).into(),
            graphite: rgb(0x9a_9a_a3).into(),
            smoke: rgb(0x6e_6e_77).into(),
            paper: rgb(0x0f_0f_11).into(),
            sidebar: rgb(0x14_14_17).into(),
            ash: rgb(0x1c_1c_20).into(),
            hairline: rgba(0xff_ff_ff_14).into(),
            hairline_strong: rgba(0xff_ff_ff_2e).into(),
            whisper: rgba(0xff_ff_ff_0b).into(),
            primary_hover: rgb(0xd4_d4_d8).into(),
            success: rgb(0x4a_de_80).into(),
            warning: rgb(0xfb_bf_24).into(),
            danger: rgb(0xf8_71_71).into(),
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
        theme.radius = px(6.);
        theme.radius_lg = px(10.);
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

/// Returns a hairline transparent color for invisible borders without layout shift.
pub fn transparent_color() -> Hsla {
    rgba(0x00_00_00_00).into()
}
