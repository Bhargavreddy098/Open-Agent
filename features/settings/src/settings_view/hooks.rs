use super::SettingsView;
use gpui_kit::assets::IconName;
use gpui_kit::component::form::{Field, Form};
use gpui_kit::component::input::Input;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, CursorStyle, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::card_surface;

impl SettingsView {
    pub(super) fn render_hooks_section(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let muted = cx.theme().muted;
        let border = cx.theme().border;
        let bg = card_surface(cx);
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;
        let on_add = self.on_add_hook.clone();
        let on_add_trig = self.extensions.on_add_hook_with_trigger.clone();
        let on_toggle = self.on_toggle_hook.clone();
        let on_del = self.on_delete_hook.clone();
        v_flex()
            .gap_5()
            .child(Self::section_header(
                "Hooks",
                Some("Shell commands executed automatically before/after tool calls, on session start, or at turn end."),
                cx,
            ))
            .child(
                v_flex()
                    .p_4()
                    .gap_3()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .child(self.render_hook_trigger_row(cx))
                    .child(
                        Form::new()
                            .child(Field::new().label("Hook name").child(Input::new(&self.hook_name_input)))
                            .child(Field::new().label("Shell command").child(Input::new(&self.hook_command_input)))
                            .child(Field::new().label("Tool matcher").child(Input::new(&self.hook_matcher_input)))
                            .footer(
                                div()
                                    .id("settings-add-hook")
                                    .px_4()
                                    .py_1p5()
                                    .rounded_full()
                                    .bg(primary)
                                    .text_color(primary_fg)
                                    .typography(TypeRole::Compact)
                                    .font_weight(FontWeight::MEDIUM)
                                    .cursor(CursorStyle::PointingHand)
                                    .child(format!("Add {} hook", self.extensions.hook_trigger.label().to_lowercase()))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let name = this.hook_name_input.read(cx).value().trim().to_owned();
                                        let cmd = this.hook_command_input.read(cx).value().trim().to_owned();
                                        let matcher = this.hook_matcher_input.read(cx).value().trim().to_owned();
                                        let trig = this.extensions.hook_trigger;
                                        if name.is_empty() || cmd.is_empty() {
                                            return;
                                        }
                                        this.hook_name_input.update(cx, |i, cx| i.set_value("", window, cx));
                                        this.hook_command_input.update(cx, |i, cx| i.set_value("", window, cx));
                                        this.hook_matcher_input.update(cx, |i, cx| i.set_value("", window, cx));
                                        if let Some(cb) = on_add_trig.clone() {
                                            window.defer(cx, move |window, cx| {
                                                cb(&name, &cmd, &matcher, trig, window, cx);
                                            });
                                        } else if let Some(cb) = on_add.clone() {
                                            window.defer(cx, move |window, cx| {
                                                cb(&name, &cmd, &matcher, window, cx);
                                            });
                                        }
                                    })),
                            ),
                    ),
            )
            .child(self.render_recent_hooks_panel(cx))
            .child(
                v_flex()
                    .p_4()
                    .gap_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .child(
                        div()
                            .typography(TypeRole::ChatMessage)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(fg)
                            .child(format!("Configured Hooks ({})", self.hooks.len())),
                    )
                    .when(self.hooks.is_empty(), |col| {
                        col.child(
                            div()
                                .typography(TypeRole::Compact)
                                .text_color(muted_fg)
                                .child("No lifecycle hooks configured yet."),
                        )
                    })
                    .children(self.hooks.iter().map(|hook| {
                        let hid_t = hook.id.as_str().to_owned();
                        let hid_d = hook.id.as_str().to_owned();
                        let cb_t = on_toggle.clone();
                        let cb_d = on_del.clone();
                        h_flex()
                            .p_2p5()
                            .gap_2()
                            .rounded(px(6.))
                            .bg(muted.opacity(0.45))
                            .justify_between()
                            .items_center()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .typography(TypeRole::Compact)
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(fg)
                                            .child(format!("{} · {}", hook.name, hook.trigger.label())),
                                    )
                                    .child(
                                        div()
                                            .typography(TypeRole::Metadata)
                                            .text_color(muted_fg)
                                            .child(hook.command.clone()),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .child(
                                        div()
                                            .id(ElementId::from(format!("hook-tog-{}", hook.id.as_str())))
                                            .px_2()
                                            .py_0p5()
                                            .rounded(px(5.))
                                            .border_1()
                                            .border_color(border)
                                            .typography(TypeRole::Metadata)
                                            .text_color(fg)
                                            .cursor(CursorStyle::PointingHand)
                                            .child(if hook.enabled { "On" } else { "Off" })
                                            .on_click(move |_, window, cx| {
                                                if let Some(cb) = &cb_t {
                                                    cb(&hid_t, window, cx);
                                                }
                                            }),
                                    )
                                    .child(
                                        div()
                                            .id(ElementId::from(format!("hook-del-{}", hook.id.as_str())))
                                            .p_1()
                                            .cursor(CursorStyle::PointingHand)
                                            .text_color(muted_fg)
                                            .child(Icon::new(IconName::Trash).size(px(12.)))
                                            .on_click(move |_, window, cx| {
                                                if let Some(cb) = &cb_d {
                                                    cb(&hid_d, window, cx);
                                                }
                                            }),
                                    ),
                            )
                    })),
            )
            .into_any_element()
    }
}
