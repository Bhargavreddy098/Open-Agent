use super::SettingsView;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::InputState;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, CursorStyle, ElementId, Entity, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use openagent_protocol::{
    AppSettings, MotionPreference, ProviderSaveRequest, SettingsSection, ThemeAppearance,
};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::card_shadow;
use std::rc::Rc;

pub(super) type BackCallback = Rc<dyn Fn(&mut Window, &mut App)>;
pub(super) type ThemeCallback = Rc<dyn Fn(ThemeAppearance, &mut Window, &mut App)>;
pub(super) type MotionCallback = Rc<dyn Fn(MotionPreference, &mut Window, &mut App)>;
pub(super) type SaveProviderCallback = Rc<dyn Fn(&str, &str, &str, &mut Window, &mut App)>;
pub(super) type SaveProviderRequestCallback =
    Rc<dyn Fn(&ProviderSaveRequest, &mut Window, &mut App)>;
pub(super) type ModelTargetCallback = Rc<dyn Fn(&str, &str, &mut Window, &mut App)>;
pub(super) type StrCallback = Rc<dyn Fn(&str, &mut Window, &mut App)>;
pub(super) type SettingsCallback = Rc<dyn Fn(AppSettings, &mut Window, &mut App)>;
pub(super) type MemorySaveCallback = Rc<dyn Fn(&str, &str, &mut Window, &mut App)>;

pub(super) fn section_icon(section: SettingsSection) -> IconName {
    match section {
        SettingsSection::General => IconName::SlidersVertical,
        SettingsSection::Appearance => IconName::Palette,
        SettingsSection::Gateway => IconName::Server,
        SettingsSection::Permissions => IconName::Shield,
        SettingsSection::Environment => IconName::Terminal,
        SettingsSection::Mcp => IconName::Plug,
        SettingsSection::OpenAiPlugins => IconName::Globe,
        SettingsSection::Skills => IconName::Sparkles,
        SettingsSection::Hooks => IconName::Webhook,
        SettingsSection::Memory => IconName::BookOpen,
        SettingsSection::Shortcuts => IconName::Keyboard,
        SettingsSection::About | _ => IconName::Info,
    }
}

pub(super) fn toggle_switch(
    id: impl Into<ElementId>,
    checked: bool,
    cx: &Context<SettingsView>,
    on_toggle: impl Fn(&mut SettingsView, &mut Window, &mut Context<SettingsView>) + 'static,
) -> impl IntoElement {
    let primary = cx.theme().primary;
    let bg = cx.theme().background;
    let muted = cx.theme().muted;

    h_flex()
        .id(id.into())
        .w(px(36.))
        .h(px(20.))
        .p(px(2.))
        .flex_shrink_0()
        .items_center()
        .when(checked, gpui_kit::Styled::justify_end)
        .when(!checked, gpui_kit::Styled::justify_start)
        .rounded_full()
        .bg(if checked { primary } else { muted })
        .cursor(CursorStyle::PointingHand)
        .child(
            div()
                .size(px(16.))
                .rounded_full()
                .bg(bg)
                .shadow(card_shadow()),
        )
        .on_click(cx.listener(move |this, _, window, cx| {
            on_toggle(this, window, cx);
        }))
}

pub(super) fn input_with_value(
    window: &mut Window,
    cx: &mut Context<SettingsView>,
    value: String,
    placeholder: &'static str,
) -> Entity<InputState> {
    cx.new(|cx| {
        let mut state = InputState::new(window, cx).placeholder(placeholder);
        state.set_value(value, window, cx);
        state
    })
}

pub(super) fn set_input_value(
    input: &Entity<InputState>,
    value: String,
    window: &mut Window,
    cx: &mut Context<SettingsView>,
) {
    input.update(cx, |state, cx| {
        state.set_value(value, window, cx);
    });
}

impl SettingsView {
    pub(super) fn emit_settings(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(cb) = self.on_settings_change.clone() {
            let settings = self.settings.clone();
            window.defer(cx, move |window, cx| {
                cb(settings, window, cx);
            });
        }
    }

    pub(crate) fn section_header(
        title: impl Into<SharedString>,
        subtitle: Option<&'static str>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;

        v_flex()
            .gap_1()
            .child(
                div()
                    .typography(TypeRole::Heading)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(fg)
                    .child(title.into()),
            )
            .when_some(subtitle, |col, sub| {
                col.child(
                    div()
                        .typography(TypeRole::Compact)
                        .text_color(muted_fg)
                        .child(sub),
                )
            })
    }
}
