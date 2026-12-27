//! Curated offline plugin catalog tab.

use crate::settings_view::SettingsView;
use gpui_kit::component::input::Input;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    Context, CursorStyle, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_protocol::PluginCatalogEntry;
use openagent_theme::TypeRole;
use openagent_theme::TypographyExt;
use openagent_theme::card_surface;

impl SettingsView {
    pub(super) fn render_catalog_tab(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let bg = card_surface(cx);
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;
        let success = cx.theme().colors.success;
        let warning = cx.theme().colors.warning;
        let on_install = self.extensions.on_install_catalog.clone();

        let mut categories: Vec<String> = self
            .extensions
            .catalog
            .iter()
            .map(|c| c.category.clone())
            .collect();
        categories.sort();
        categories.dedup();

        let needle = self.extensions.catalog_query.trim().to_lowercase();
        let active_cat = self.extensions.catalog_category.as_deref();
        let filtered: Vec<&PluginCatalogEntry> = self
            .extensions
            .catalog
            .iter()
            .filter(|entry| {
                if let Some(cat) = active_cat
                    && entry.category != cat
                {
                    return false;
                }
                needle.is_empty()
                    || entry.name.to_lowercase().contains(&needle)
                    || entry.description.to_lowercase().contains(&needle)
                    || entry.category.to_lowercase().contains(&needle)
                    || entry
                        .tags
                        .iter()
                        .any(|t| t.to_lowercase().contains(&needle))
            })
            .collect();

        v_flex()
            .gap_3()
            .child(Input::new(&self.extensions.catalog_search_input))
            .child(
                h_flex()
                    .gap_1p5()
                    .flex_wrap()
                    .child(
                        div()
                            .id("cat-all")
                            .px_2p5()
                            .py_1()
                            .rounded_full()
                            .bg(if active_cat.is_none() { primary } else { muted })
                            .text_color(if active_cat.is_none() { primary_fg } else { fg })
                            .typography(TypeRole::Metadata)
                            .cursor(CursorStyle::PointingHand)
                            .child("All")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.extensions.catalog_category = None;
                                cx.notify();
                            })),
                    )
                    .children(categories.into_iter().map(|cat| {
                        let sel = active_cat == Some(cat.as_str());
                        let cat_set = cat.clone();
                        div()
                            .id(ElementId::from(format!("cat-{cat}")))
                            .px_2p5()
                            .py_1()
                            .rounded_full()
                            .bg(if sel { primary } else { muted })
                            .text_color(if sel { primary_fg } else { fg })
                            .typography(TypeRole::Metadata)
                            .cursor(CursorStyle::PointingHand)
                            .child(cat)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.extensions.catalog_category = Some(cat_set.clone());
                                cx.notify();
                            }))
                    })),
            )
            .children(filtered.into_iter().map(|entry| {
                let installed = self.extensions.plugins.iter().any(|p| p.id == entry.id);
                let prereq = self.extensions.prereqs.get(&entry.id);
                let ready = prereq.is_some_and(|p| p.ready);
                let badge_text = if ready {
                    "Ready".to_owned()
                } else if let Some(pr) = prereq {
                    if !pr.missing_binaries.is_empty() {
                        format!("Missing {}", pr.missing_binaries.join(", "))
                    } else if !pr.missing_credentials.is_empty() {
                        format!("Needs {}", pr.missing_credentials.join(", "))
                    } else {
                        "Needs setup".to_owned()
                    }
                } else {
                    "Unchecked".to_owned()
                };
                let cid = entry.id.clone();
                let cb = on_install.clone();

                h_flex()
                    .p_3p5()
                    .gap_3()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .justify_between()
                    .items_center()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .child(
                                        div()
                                            .typography(TypeRole::ChatMessage)
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(fg)
                                            .child(entry.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded(px(4.))
                                            .bg(muted)
                                            .typography(TypeRole::Micro)
                                            .text_color(muted_fg)
                                            .child(entry.category.clone()),
                                    )
                                    .child(
                                        div()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded(px(4.))
                                            .bg(if ready { success.opacity(0.14) } else { muted })
                                            .typography(TypeRole::Micro)
                                            .text_color(if ready { success } else { warning })
                                            .child(badge_text),
                                    ),
                            )
                            .child(
                                div()
                                    .typography(TypeRole::Compact)
                                    .text_color(muted_fg)
                                    .child(entry.description.clone()),
                            ),
                    )
                    .child(
                        div()
                            .id(ElementId::from(format!("cat-inst-{}", entry.id)))
                            .px_3()
                            .py_1()
                            .rounded_full()
                            .flex_shrink_0()
                            .bg(if installed { muted } else { primary })
                            .text_color(if installed { muted_fg } else { primary_fg })
                            .typography(TypeRole::Compact)
                            .font_weight(FontWeight::MEDIUM)
                            .cursor(CursorStyle::PointingHand)
                            .child(if installed { "Installed" } else { "Install" })
                            .on_click(move |_, window, cx| {
                                if !installed && let Some(cb) = &cb {
                                    cb(&cid, window, cx);
                                }
                            }),
                    )
            }))
    }
}
