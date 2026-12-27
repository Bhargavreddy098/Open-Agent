//! Compact agent and execution-mode selectors for the composer toolbar.
//!
//! Pure UI/UX components that render the current agent/execution mode, cycle
//! on click, and report changes through callbacks. No execution behavior is
//! touched here — only presentation, focus rings, tooltips, and layout.

use gpui_kit::assets::IconName;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex};
use gpui_kit::{
    App, FontWeight, IntoElement, ParentElement as _, RenderOnce, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use openagent_protocol::{EffortLevel, PermissionMode};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::{SessionWidth, dropdown_trigger};
use std::rc::Rc;

type PermissionModeCallback = Rc<dyn Fn(PermissionMode, &mut Window, &mut App)>;
type EffortCallback = Rc<dyn Fn(EffortLevel, &mut Window, &mut App)>;
type SessionWidthCallback = Rc<dyn Fn(SessionWidth, &mut Window, &mut App)>;

pub(super) fn permission_mode_meta(mode: PermissionMode) -> (IconName, &'static str, &'static str) {
    match mode {
        PermissionMode::Ask => (
            IconName::Hand,
            "Ask",
            "Prompt before edits and shell commands (click to cycle)",
        ),
        PermissionMode::AcceptEdits => (
            IconName::FilePenLine,
            "Accept edits",
            "Auto-approve file edits, prompt before shell commands (click to cycle)",
        ),
        PermissionMode::Plan => (
            IconName::ListChecks,
            "Plan",
            "Readonly planning and exploration (click to cycle)",
        ),
        PermissionMode::Auto => (
            IconName::Zap,
            "Auto",
            "Auto-approve safe edits and test commands (click to cycle)",
        ),
        PermissionMode::Bypass | _ => (
            IconName::ShieldAlert,
            "Bypass",
            "Execute tools without prompting (click to cycle)",
        ),
    }
}

fn effort_meta(level: EffortLevel) -> (&'static str, &'static str) {
    match level {
        EffortLevel::Low => ("Low", "Minimal reasoning latency (click to cycle)"),
        EffortLevel::Medium => ("Medium", "Balanced reasoning depth (click to cycle)"),
        EffortLevel::High | _ => ("High", "Deep multi-step reasoning (click to cycle)"),
    }
}

/// The next permission mode in the cycle `Ask -> AcceptEdits -> Plan -> Auto -> Bypass -> Ask`.
const fn next_permission_mode(mode: PermissionMode) -> PermissionMode {
    match mode {
        PermissionMode::Ask => PermissionMode::AcceptEdits,
        PermissionMode::AcceptEdits => PermissionMode::Plan,
        PermissionMode::Plan => PermissionMode::Auto,
        PermissionMode::Auto => PermissionMode::Bypass,
        PermissionMode::Bypass | _ => PermissionMode::Ask,
    }
}

/// The next effort level in the cycle `Low -> Medium -> High -> Low`.
const fn next_effort_level(level: EffortLevel) -> EffortLevel {
    match level {
        EffortLevel::Low => EffortLevel::Medium,
        EffortLevel::Medium => EffortLevel::High,
        EffortLevel::High | _ => EffortLevel::Low,
    }
}

/// Compact pill that cycles the active [`PermissionMode`] and reports the
/// chosen mode through `on_change`.
#[derive(IntoElement)]
pub struct PermissionModeSelector {
    mode: PermissionMode,
    on_change: Option<PermissionModeCallback>,
}

impl PermissionModeSelector {
    /// Creates a selector showing `mode`.
    pub fn new(mode: PermissionMode) -> Self {
        Self {
            mode,
            on_change: None,
        }
    }

    /// Registers the change callback fired after cycling to a new mode.
    #[must_use]
    pub fn on_change(
        mut self,
        handler: impl Fn(PermissionMode, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for PermissionModeSelector {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let muted_fg = cx.theme().muted_foreground;
        let (icon, label, tooltip_text) = permission_mode_meta(self.mode);
        let is_bypass = self.mode == PermissionMode::Bypass;
        let is_auto = self.mode == PermissionMode::Auto;
        let text_color = if is_bypass {
            cx.theme().colors.warning
        } else if is_auto {
            cx.theme().colors.info
        } else {
            muted_fg
        };
        let bg = if is_bypass {
            cx.theme().colors.warning.opacity(0.12)
        } else {
            cx.theme().background
        };
        let on_change = self.on_change;

        dropdown_trigger("composer-permission-mode", cx)
            .h(px(28.))
            .px(px(8.))
            .gap_1()
            .text_color(text_color)
            .bg(bg)
            .child(Icon::new(icon).size(px(13.)))
            .child(
                div()
                    .typography(TypeRole::Compact)
                    .font_weight(FontWeight::MEDIUM)
                    .max_w(px(110.))
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(label),
            )
            .tooltip(move |window, cx| Tooltip::new(tooltip_text.to_owned()).build(window, cx))
            .on_click(move |_, window, cx| {
                let next = next_permission_mode(self.mode);
                if let Some(cb) = &on_change {
                    cb(next, window, cx);
                }
            })
    }
}

/// Compact pill that cycles the active [`EffortLevel`] and reports the
/// chosen level through `on_change`. Disabled (muted, non-cycling) when the
/// active model does not support reasoning effort.
#[derive(IntoElement)]
pub struct EffortSelector {
    level: EffortLevel,
    enabled: bool,
    on_change: Option<EffortCallback>,
}

impl EffortSelector {
    /// Creates a selector showing `level`.
    pub fn new(level: EffortLevel) -> Self {
        Self {
            level,
            enabled: true,
            on_change: None,
        }
    }

    /// Whether reasoning effort can be changed (model supports it).
    #[must_use]
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Registers the change callback fired after cycling to a new level.
    #[must_use]
    pub fn on_change(
        mut self,
        handler: impl Fn(EffortLevel, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for EffortSelector {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let muted_fg = cx.theme().muted_foreground;
        let (label, tooltip_text) = effort_meta(self.level);
        let enabled = self.enabled;
        let text_color = if enabled {
            muted_fg
        } else {
            muted_fg.opacity(0.45)
        };
        let on_change = self.on_change;

        dropdown_trigger("composer-effort-pill", cx)
            .h(px(28.))
            .px(px(8.))
            .gap(px(6.))
            .text_color(text_color)
            .bg(cx.theme().background)
            .child(Icon::new(IconName::BrainCircuit).size(px(12.5)))
            .child(
                div()
                    .typography(TypeRole::Compact)
                    .font_weight(FontWeight::MEDIUM)
                    .max_w(px(90.))
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(label),
            )
            .tooltip(move |window, cx| {
                Tooltip::new(if enabled {
                    tooltip_text.to_owned()
                } else {
                    "Active model does not support reasoning effort".to_owned()
                })
                .build(window, cx)
            })
            .on_click(move |_, window, cx| {
                if !enabled {
                    return;
                }
                let next = next_effort_level(self.level);
                if let Some(cb) = &on_change {
                    cb(next, window, cx);
                }
            })
    }
}

/// Compact pill that cycles the session width `Default -> Focused -> Wide`
/// and reports the chosen width through `on_change`.
#[derive(IntoElement)]
pub struct SessionWidthSelector {
    width: SessionWidth,
    on_change: Option<SessionWidthCallback>,
}

impl SessionWidthSelector {
    /// Creates a selector showing `width`.
    pub fn new(width: SessionWidth) -> Self {
        Self {
            width,
            on_change: None,
        }
    }

    /// Registers the change callback fired after cycling to a new width.
    #[must_use]
    pub fn on_change(
        mut self,
        handler: impl Fn(SessionWidth, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for SessionWidthSelector {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let muted_fg = cx.theme().muted_foreground;
        let label = self.width.label();
        let on_change = self.on_change;

        dropdown_trigger("composer-session-width", cx)
            .h(px(28.))
            .px(px(8.))
            .gap(px(6.))
            .text_color(muted_fg)
            .bg(cx.theme().background)
            .child(Icon::new(IconName::LayoutGrid).size(px(12.5)))
            .child(
                div()
                    .typography(TypeRole::Compact)
                    .font_weight(FontWeight::MEDIUM)
                    .max_w(px(90.))
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(label),
            )
            .tooltip(move |window, cx| {
                Tooltip::new(format!("Session width: {label} (click to cycle)")).build(window, cx)
            })
            .on_click(move |_, window, cx| {
                let next = self.width.next();
                if let Some(cb) = &on_change {
                    cb(next, window, cx);
                }
            })
    }
}

/// A compact toolbar row combining the permission mode, effort level, session
/// width and model selectors so execution-mode controls stay grouped, focused
/// and responsive without clipping.
#[derive(IntoElement)]
pub struct AgentModeToolbar {
    permission_mode: PermissionMode,
    on_permission_mode_change: Option<PermissionModeCallback>,
    effort: EffortLevel,
    reasoning_supported: bool,
    on_effort_change: Option<EffortCallback>,
    session_width: SessionWidth,
    on_session_width_change: Option<SessionWidthCallback>,
    model_label: SharedString,
    is_auto_model: bool,
    on_model_toggle: Option<ModelToggleCallback>,
}

type ModelToggleCallback = Rc<dyn Fn(&mut Window, &mut App)>;

impl AgentModeToolbar {
    /// Creates a toolbar bound to the current execution-mode state.
    pub fn new(
        permission_mode: PermissionMode,
        effort: EffortLevel,
        reasoning_supported: bool,
        session_width: SessionWidth,
        model_label: SharedString,
    ) -> Self {
        Self {
            permission_mode,
            on_permission_mode_change: None,
            effort,
            reasoning_supported,
            on_effort_change: None,
            session_width,
            on_session_width_change: None,
            model_label,
            is_auto_model: false,
            on_model_toggle: None,
        }
    }

    /// Marks the active model label as the automatic selection.
    #[must_use]
    pub fn auto_model(mut self, is_auto: bool) -> Self {
        self.is_auto_model = is_auto;
        self
    }

    /// Registers the permission-mode change callback.
    #[must_use]
    pub fn on_permission_mode_change(
        mut self,
        handler: impl Fn(PermissionMode, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_permission_mode_change = Some(Rc::new(handler));
        self
    }

    /// Registers the effort change callback.
    #[must_use]
    pub fn on_effort_change(
        mut self,
        handler: impl Fn(EffortLevel, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_effort_change = Some(Rc::new(handler));
        self
    }

    /// Registers the session width change callback.
    #[must_use]
    pub fn on_session_width_change(
        mut self,
        handler: impl Fn(SessionWidth, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_session_width_change = Some(Rc::new(handler));
        self
    }

    /// Registers the model toggle callback (opens the model picker).
    #[must_use]
    pub fn on_model_toggle(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_model_toggle = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for AgentModeToolbar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let muted_fg = cx.theme().muted_foreground;
        let info = cx.theme().colors.info;

        let model_icon = if self.is_auto_model {
            IconName::Sparkles
        } else {
            IconName::FileCode
        };
        let model_text_color = if self.is_auto_model { info } else { muted_fg };

        let model_label = self.model_label.clone();
        let model_toggle = self.on_model_toggle;

        h_flex()
            .gap_1()
            .items_center()
            .min_w_0()
            .flex_wrap()
            .child(PermissionModeSelector::new(self.permission_mode).on_change(
                move |mode, window, cx| {
                    if let Some(cb) = &self.on_permission_mode_change {
                        cb(mode, window, cx);
                    }
                },
            ))
            .child(
                EffortSelector::new(self.effort)
                    .enabled(self.reasoning_supported)
                    .on_change(move |level, window, cx| {
                        if let Some(cb) = &self.on_effort_change {
                            cb(level, window, cx);
                        }
                    }),
            )
            .child(SessionWidthSelector::new(self.session_width).on_change(
                move |width, window, cx| {
                    if let Some(cb) = &self.on_session_width_change {
                        cb(width, window, cx);
                    }
                },
            ))
            .child(
                dropdown_trigger("composer-model-pill", cx)
                    .h(px(28.))
                    .px(px(8.))
                    .gap_1()
                    .text_color(model_text_color)
                    .bg(cx.theme().background)
                    .child(Icon::new(model_icon).size(px(12.5)))
                    .child(
                        div()
                            .typography(TypeRole::Compact)
                            .font_weight(FontWeight::MEDIUM)
                            .max_w(px(120.))
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(model_label.clone()),
                    )
                    .child(
                        Icon::new(IconName::ChevronDown)
                            .size(px(12.))
                            .text_color(muted_fg),
                    )
                    .tooltip(move |window, cx| {
                        Tooltip::new(format!("Model: {model_label} (click to choose)"))
                            .build(window, cx)
                    })
                    .on_click(move |_, window, cx| {
                        if let Some(cb) = &model_toggle {
                            cb(window, cx);
                        }
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permission_mode_cycle_returns_to_start() {
        let mut mode = PermissionMode::Ask;
        for _ in 0..5 {
            mode = next_permission_mode(mode);
        }
        assert_eq!(mode, PermissionMode::Ask);
    }

    #[test]
    fn effort_cycle_returns_to_start() {
        let mut level = EffortLevel::Low;
        for _ in 0..3 {
            level = next_effort_level(level);
        }
        assert_eq!(level, EffortLevel::Low);
    }

    #[test]
    fn session_width_cycle_returns_to_start() {
        let mut width = SessionWidth::Default;
        for _ in 0..3 {
            width = width.next();
        }
        assert_eq!(width, SessionWidth::Default);
    }
}
