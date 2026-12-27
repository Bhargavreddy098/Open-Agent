//! Development-only showcase for the type scale and semantic roles.
//!
//! Open it with the `OPENAGENT_SHOWCASE=1` environment variable. It never
//! appears in the product UI and exists so typography and, later, component
//! primitives can be reviewed in isolation in both themes.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    Context, Div, FontWeight, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Window, div, px,
};

use crate::code_well_surface;
use crate::tokens::{MD, SM, SPACE_LG, SPACE_MD, SPACE_SM, SPACE_XL, SPACE_XS};
use crate::typography::{SCALE, TypeRole, TypographyExt};

/// A titled section block shared by the showcases.
pub(crate) fn free_section(title: &'static str, body: Div) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(SPACE_XS)
        .child(
            div()
                .typography(TypeRole::Title)
                .child(SharedString::from(title)),
        )
        .child(body)
}

/// Renders every semantic role and every scale step on the active surface.
#[derive(Default)]
pub struct TypographyShowcase;

impl TypographyShowcase {
    fn role_row(role: TypeRole, cx: &Context<Self>) -> Div {
        let spec = role.spec();
        let sample = match spec.family {
            crate::typography::TypeFamily::Mono => {
                "fn render(&mut self, cx: &mut Context<Self>) {}"
            }
            crate::typography::TypeFamily::Ui => "The quick brown fox jumps over the lazy dog",
        };
        let label = format!(
            "{}  {}px / {}px  w{}",
            role.name(),
            spec.step.size.as_f32(),
            spec.step.line_height.as_f32(),
            spec.weight.0
        );
        div()
            .flex()
            .items_baseline()
            .gap(SPACE_MD)
            .child(
                div()
                    .w(px(220.))
                    .flex_none()
                    .typography(TypeRole::Metadata)
                    .text_color(cx.theme().muted_foreground)
                    .child(SharedString::from(label)),
            )
            .child(div().typography(role).child(SharedString::from(sample)))
    }
}

impl Render for TypographyShowcase {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = TypeRole::ALL
            .iter()
            .fold(div().flex().flex_col().gap(SPACE_XS), |rows, role| {
                rows.child(Self::role_row(*role, cx))
            });

        let steps = SCALE
            .iter()
            .fold(div().flex().flex_col().gap(SPACE_XS), |rows, step| {
                let label = format!("{}px / {}px", step.size.as_f32(), step.line_height.as_f32());
                rows.child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(SPACE_MD)
                        .child(
                            div()
                                .w(px(220.))
                                .flex_none()
                                .typography(TypeRole::Metadata)
                                .text_color(cx.theme().muted_foreground)
                                .child(SharedString::from(label)),
                        )
                        .child(
                            div()
                                .font_family(cx.theme().font_family.clone())
                                .text_size(step.size)
                                .line_height(step.line_height)
                                .font_weight(FontWeight(440.0))
                                .child(SharedString::from("Sphinx of black quartz, judge my vow")),
                        ),
                )
            });

        let weights = [
            ("regular 440", crate::typography::WEIGHT_REGULAR),
            ("medium 530", crate::typography::WEIGHT_MEDIUM),
            ("strong 670", crate::typography::WEIGHT_STRONG),
        ]
        .iter()
        .fold(
            div().flex().flex_row().gap(SPACE_XL),
            |row, (name, weight)| {
                row.child(
                    div()
                        .font_family(cx.theme().font_family.clone())
                        .text_size(px(16.))
                        .font_weight(*weight)
                        .child(SharedString::from(*name)),
                )
            },
        );

        let monospace = div()
            .typography(TypeRole::Terminal)
            .bg(code_well_surface(cx))
            .p(SPACE_MD)
            .rounded(MD)
            .child(SharedString::from(
                "$ cargo test -j 1 -p openagent-theme\nok. 15 passed; 0 failed",
            ));

        div()
            .size_full()
            .overflow_hidden()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .p(SPACE_LG)
            .flex()
            .flex_col()
            .gap(SPACE_LG)
            .child(
                div()
                    .typography(TypeRole::Heading)
                    .child("Typography showcase"),
            )
            .child(free_section("Semantic roles", roles))
            .child(free_section("Numerical scale", steps))
            .child(free_section("Weights", weights))
            .child(free_section("Monospace block", monospace))
            .child(
                div()
                    .typography(TypeRole::Metadata)
                    .text_color(cx.theme().muted_foreground)
                    .child(SharedString::from("Open with OPENAGENT_SHOWCASE=1")),
            )
    }
}

/// Renders every shared component primitive in its variants and sizes.
#[derive(Default)]
pub struct ComponentShowcase;

impl Render for ComponentShowcase {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::components::{
            Badge, BadgeTone, ButtonVariant, ControlSize, Divider, EmptyState, Field, Keycap,
            ListRow, Progress, Segmented, SegmentedItem, StatusIndicator, StatusTone, TextField,
            button, icon_button, panel,
        };

        let buttons = div()
            .flex()
            .flex_row()
            .gap(SPACE_SM)
            .child(button(
                "sc-primary",
                "Continue",
                ButtonVariant::Primary,
                ControlSize::Default,
                cx,
            ))
            .child(button(
                "sc-secondary",
                "Cancel",
                ButtonVariant::Secondary,
                ControlSize::Default,
                cx,
            ))
            .child(button(
                "sc-ghost",
                "Configure",
                ButtonVariant::Ghost,
                ControlSize::Compact,
                cx,
            ))
            .child(button(
                "sc-outline",
                "Delete",
                ButtonVariant::Outline,
                ControlSize::Default,
                cx,
            ))
            .child(button(
                "sc-danger",
                "Delete",
                ButtonVariant::Destructive,
                ControlSize::Large,
                cx,
            ))
            .child(icon_button(
                "sc-icon",
                div()
                    .size(px(14.))
                    .rounded(SM)
                    .bg(cx.theme().muted_foreground),
                ButtonVariant::Ghost,
                ControlSize::Compact,
                cx,
            ));

        let feedback = div()
            .flex()
            .flex_row()
            .gap(SPACE_SM)
            .items_center()
            .child(Badge("Saved", BadgeTone::Success, cx))
            .child(Badge("Beta", BadgeTone::Info, cx))
            .child(Badge("Dirty", BadgeTone::Warning, cx))
            .child(Badge("Failed", BadgeTone::Danger, cx))
            .child(Badge("Neutral", BadgeTone::Neutral, cx))
            .child(Keycap("⌘K", cx))
            .child(StatusIndicator("Running tests", StatusTone::Active, cx))
            .child(StatusIndicator("Ready", StatusTone::Success, cx));

        let lists = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(ListRow("sc-row-1", "animator.rs", false, cx))
            .child(ListRow("sc-row-2", "presets.rs", true, cx))
            .child(ListRow("sc-row-3", "spring.rs", false, cx));

        let segmented = Segmented(
            vec![
                SegmentedItem::new("Plan", false),
                SegmentedItem::new("Build", true),
            ],
            cx,
        );

        let form = div()
            .flex()
            .flex_col()
            .gap(SPACE_SM)
            .child(Field(
                "Model",
                Some(SharedString::from("Used for new sessions")),
                TextField(false, cx).child("Claude Sonnet"),
                cx,
            ))
            .child(TextField(true, cx).child("Invalid key"));

        div()
            .size_full()
            .overflow_hidden()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .p(SPACE_LG)
            .flex()
            .flex_col()
            .gap(SPACE_LG)
            .child(
                div()
                    .typography(TypeRole::Heading)
                    .child("Component showcase"),
            )
            .child(free_section("Buttons", buttons))
            .child(free_section("Feedback", feedback))
            .child(free_section("Segmented", segmented))
            .child(free_section("Rows", lists))
            .child(free_section("Form", form))
            .child(free_section("Progress", Progress(0.72, cx)))
            .child(free_section("Divider", Divider::Horizontal.render(cx)))
            .child(free_section(
                "Panel",
                panel(cx)
                    .p(SPACE_MD)
                    .child("An elevated panel with a hairline ring"),
            ))
            .child(free_section(
                "Empty state",
                EmptyState(
                    "No files selected",
                    "Select a file to inspect its contents.",
                    cx,
                ),
            ))
    }
}
