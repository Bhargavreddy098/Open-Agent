//! Numerical type scale and the semantic typography roles built on it.
//!
//! Two layers, deliberately separate. The **scale** holds the only font sizes
//! and line heights in the application. The **roles** bind a scale step to a
//! font family and a weight, so a call site names what the text is for instead
//! of three numbers.
//!
//! The adapted scale keeps this application's compact desktop density. It is
//! smaller than the upstream reference (10 to 20 px against 13 to 20 px) so
//! dense labels and metadata stay legible without growing the chrome.

use gpui_kit::{FontWeight, Pixels, SharedString, Styled, px};

use crate::fonts::{MONO_FAMILY, UI_FAMILY};

/// One step of the numerical type scale: a size and the line height that goes with it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TypeStep {
    /// Font size in pixels.
    pub size: Pixels,
    /// Line height in pixels.
    pub line_height: Pixels,
}

/// 10 px micro, badges, keycaps and counters.
pub const MICRO: TypeStep = TypeStep {
    size: px(10.0),
    line_height: px(14.0),
};
/// 11 px caption, timestamps and metadata.
pub const CAPTION: TypeStep = TypeStep {
    size: px(11.0),
    line_height: px(16.0),
};
/// 12 px compact, the workhorse size for chrome, labels and controls.
pub const COMPACT: TypeStep = TypeStep {
    size: px(12.0),
    line_height: px(16.0),
};
/// 13 px body, chat messages and prose.
pub const BODY: TypeStep = TypeStep {
    size: px(13.0),
    line_height: px(18.0),
};
/// 14 px body large, settings descriptions and emphasised copy.
pub const BODY_LARGE: TypeStep = TypeStep {
    size: px(14.0),
    line_height: px(20.0),
};
/// 16 px title, section headings and markdown headings.
pub const TITLE: TypeStep = TypeStep {
    size: px(16.0),
    line_height: px(22.0),
};
/// 20 px heading, the largest text in the application.
pub const HEADING: TypeStep = TypeStep {
    size: px(20.0),
    line_height: px(26.0),
};

/// Every scale step, ordered smallest to largest.
pub const SCALE: [TypeStep; 7] = [MICRO, CAPTION, COMPACT, BODY, BODY_LARGE, TITLE, HEADING];

/// Which font stack a role uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypeFamily {
    /// Inter, the interface font.
    Ui,
    /// IBM Plex Mono, code, terminal and tool output.
    Mono,
}

/// Regular weight, tuned for Inter's variable axis.
pub const WEIGHT_REGULAR: FontWeight = FontWeight(440.0);
/// Medium weight, for labels, controls and emphasis.
pub const WEIGHT_MEDIUM: FontWeight = FontWeight(530.0);
/// Strong weight, for the heaviest headings only.
pub const WEIGHT_STRONG: FontWeight = FontWeight(670.0);

/// What a piece of text is for. Roles name intent, not numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypeRole {
    /// 10 px, badges, keycaps, counters.
    Micro,
    /// 11 px, timestamps, secondary captions and metadata.
    Metadata,
    /// 12 px, sidebar rows, tabs and navigation chrome.
    Navigation,
    /// 12 px, dense tool and panel text that is not navigation.
    Compact,
    /// 12 px on an 18 px line, composer prompt text.
    Composer,
    /// 12 px, field and section labels.
    Label,
    /// 12 px, button and menu control text.
    Button,
    /// 13 px, text field and composer text.
    Input,
    /// 13 px, user and assistant chat messages.
    ChatMessage,
    /// 13 px on a taller line, Markdown body copy.
    Markdown,
    /// 12 px monospace on a taller line, code blocks.
    Code,
    /// 12 px monospace, inline code and file paths.
    InlineCode,
    /// 12 px monospace, terminal output.
    Terminal,
    /// 11 px monospace, tool execution output.
    ToolOutput,
    /// 14 px, settings descriptions and emphasised copy.
    BodyLarge,
    /// 16 px, section titles and Markdown headings.
    Title,
    /// 20 px, view headings.
    Heading,
}

/// A role resolved against the scale, with no theme lookup.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoleSpec {
    /// Which font stack the role uses.
    pub family: TypeFamily,
    /// Which scale step the role sits on.
    pub step: TypeStep,
    /// Resolved line height, usually the step's own and occasionally taller.
    pub line_height: Pixels,
    /// Font weight for the role.
    pub weight: FontWeight,
}

/// A role resolved to the concrete values a GPUI text style needs.
#[derive(Clone, Debug, PartialEq)]
pub struct TextStyle {
    /// Font family name registered with GPUI.
    pub family: SharedString,
    /// Font size in pixels.
    pub size: Pixels,
    /// Line height in pixels.
    pub line_height: Pixels,
    /// Font weight.
    pub weight: FontWeight,
}

impl TypeRole {
    /// Every role, in scale order then family order.
    pub const ALL: [TypeRole; 17] = [
        TypeRole::Micro,
        TypeRole::Metadata,
        TypeRole::Navigation,
        TypeRole::Compact,
        TypeRole::Composer,
        TypeRole::Label,
        TypeRole::Button,
        TypeRole::Input,
        TypeRole::ChatMessage,
        TypeRole::Markdown,
        TypeRole::Code,
        TypeRole::InlineCode,
        TypeRole::Terminal,
        TypeRole::ToolOutput,
        TypeRole::BodyLarge,
        TypeRole::Title,
        TypeRole::Heading,
    ];

    /// Stable name for the role, used by the showcase and the guardrail.
    pub fn name(self) -> &'static str {
        match self {
            TypeRole::Micro => "micro",
            TypeRole::Metadata => "metadata",
            TypeRole::Navigation => "navigation",
            TypeRole::Compact => "compact",
            TypeRole::Composer => "composer",
            TypeRole::Label => "label",
            TypeRole::Button => "button",
            TypeRole::Input => "input",
            TypeRole::ChatMessage => "chat-message",
            TypeRole::Markdown => "markdown",
            TypeRole::Code => "code",
            TypeRole::InlineCode => "inline-code",
            TypeRole::Terminal => "terminal",
            TypeRole::ToolOutput => "tool-output",
            TypeRole::BodyLarge => "body-large",
            TypeRole::Title => "title",
            TypeRole::Heading => "heading",
        }
    }

    /// The role's scale step, family and weight, with no theme lookup.
    pub fn spec(self) -> RoleSpec {
        let (family, step, weight) = match self {
            TypeRole::Micro => (TypeFamily::Ui, MICRO, WEIGHT_REGULAR),
            TypeRole::Metadata => (TypeFamily::Ui, CAPTION, WEIGHT_REGULAR),
            TypeRole::Navigation | TypeRole::Compact | TypeRole::Composer => {
                (TypeFamily::Ui, COMPACT, WEIGHT_REGULAR)
            }
            TypeRole::Label | TypeRole::Button => (TypeFamily::Ui, COMPACT, WEIGHT_MEDIUM),
            TypeRole::Input | TypeRole::ChatMessage => (TypeFamily::Ui, BODY, WEIGHT_REGULAR),

            TypeRole::Code | TypeRole::InlineCode | TypeRole::Terminal => {
                (TypeFamily::Mono, COMPACT, WEIGHT_REGULAR)
            }
            TypeRole::ToolOutput => (TypeFamily::Mono, CAPTION, WEIGHT_REGULAR),
            TypeRole::Markdown | TypeRole::BodyLarge => {
                (TypeFamily::Ui, BODY_LARGE, WEIGHT_REGULAR)
            }
            TypeRole::Title => (TypeFamily::Ui, TITLE, WEIGHT_MEDIUM),
            TypeRole::Heading => (TypeFamily::Ui, HEADING, WEIGHT_MEDIUM),
        };
        let line_height = match self {
            TypeRole::Composer => px(18.0),
            _ => step.line_height,
        };
        RoleSpec {
            family,
            step,
            line_height,
            weight,
        }
    }

    /// Resolves the role to the concrete font family, size, line height and weight.
    ///
    /// The family names are the bundled font constants, so a role needs no theme
    /// lookup and can be applied from a pure style helper that has no `App`.
    pub fn resolve(self) -> TextStyle {
        let spec = self.spec();
        TextStyle {
            family: SharedString::from(family_name(spec.family)),
            size: spec.step.size,
            line_height: spec.line_height,
            weight: spec.weight,
        }
    }
}

/// Returns the largest scale step that is not greater than `size`, snapping to
/// the nearest step when the value sits between two.
pub fn step_for_pixels(size: f32) -> TypeStep {
    let mut best = SCALE[0];
    let mut best_distance = f32::MAX;
    for step in SCALE {
        let distance = (step.size.as_f32() - size).abs();
        if distance < best_distance {
            best_distance = distance;
            best = step;
        }
    }
    best
}

/// Applies a semantic typography role to any styled element.
///
/// ```
/// use openagent_theme::{TypeRole, TypographyExt};
/// let element = gpui_kit::div().typography(TypeRole::Label);
/// ```
pub trait TypographyExt: Styled + Sized {
    /// Applies the role's font family, size, line height and weight.
    #[must_use]
    fn typography(self, role: TypeRole) -> Self {
        let style = role.resolve();
        self.font_family(style.family)
            .text_size(style.size)
            .line_height(style.line_height)
            .font_weight(style.weight)
    }
}

impl<E: Styled + Sized> TypographyExt for E {}

/// The family name each [`TypeFamily`] resolves to before theme lookup.
pub fn family_name(family: TypeFamily) -> &'static str {
    match family {
        TypeFamily::Ui => UI_FAMILY,
        TypeFamily::Mono => MONO_FAMILY,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_is_strictly_increasing_and_line_height_covers_the_size() {
        for pair in SCALE.windows(2) {
            assert!(
                pair[0].size.as_f32() < pair[1].size.as_f32(),
                "scale must increase: {:?} then {:?}",
                pair[0].size,
                pair[1].size
            );
        }
        for step in SCALE {
            assert!(
                step.line_height.as_f32() >= step.size.as_f32(),
                "line height {} must cover size {}",
                step.line_height.as_f32(),
                step.size.as_f32()
            );
        }
    }

    #[test]
    fn scale_matches_the_approved_steps() {
        let sizes: Vec<f32> = SCALE.iter().map(|s| s.size.as_f32()).collect();
        assert_eq!(sizes, vec![10.0, 11.0, 12.0, 13.0, 14.0, 16.0, 20.0]);
    }

    #[test]
    fn every_role_sits_on_a_scale_step() {
        for role in TypeRole::ALL {
            let spec = role.spec();
            assert!(
                SCALE.contains(&spec.step),
                "{} uses a step outside the scale",
                role.name()
            );
        }
    }

    #[test]
    fn roles_are_named_uniquely() {
        let mut names: Vec<&str> = TypeRole::ALL.iter().map(|r| r.name()).collect();
        names.sort_unstable();
        let count = names.len();
        names.dedup();
        assert_eq!(names.len(), count, "role names must be unique");
    }

    #[test]
    fn role_table_matches_the_documented_contract() {
        let expected: &[(TypeRole, TypeFamily, f32, f32, f32)] = &[
            (TypeRole::Micro, TypeFamily::Ui, 10.0, 14.0, 440.0),
            (TypeRole::Metadata, TypeFamily::Ui, 11.0, 16.0, 440.0),
            (TypeRole::Navigation, TypeFamily::Ui, 12.0, 16.0, 440.0),
            (TypeRole::Compact, TypeFamily::Ui, 12.0, 16.0, 440.0),
            (TypeRole::Composer, TypeFamily::Ui, 12.0, 18.0, 440.0),
            (TypeRole::Label, TypeFamily::Ui, 12.0, 16.0, 530.0),
            (TypeRole::Button, TypeFamily::Ui, 12.0, 16.0, 530.0),
            (TypeRole::Input, TypeFamily::Ui, 13.0, 18.0, 440.0),
            (TypeRole::ChatMessage, TypeFamily::Ui, 13.0, 18.0, 440.0),
            (TypeRole::Markdown, TypeFamily::Ui, 14.0, 20.0, 440.0),
            (TypeRole::Code, TypeFamily::Mono, 12.0, 16.0, 440.0),
            (TypeRole::InlineCode, TypeFamily::Mono, 12.0, 16.0, 440.0),
            (TypeRole::Terminal, TypeFamily::Mono, 12.0, 16.0, 440.0),
            (TypeRole::ToolOutput, TypeFamily::Mono, 11.0, 16.0, 440.0),
            (TypeRole::BodyLarge, TypeFamily::Ui, 14.0, 20.0, 440.0),
            (TypeRole::Title, TypeFamily::Ui, 16.0, 22.0, 530.0),
            (TypeRole::Heading, TypeFamily::Ui, 20.0, 26.0, 530.0),
        ];
        assert_eq!(expected.len(), TypeRole::ALL.len());
        for (role, family, size, line_height, weight) in expected {
            let spec = role.spec();
            assert_eq!(spec.family, *family, "{} family", role.name());
            assert_eq!(spec.step.size.as_f32(), *size, "{} size", role.name());
            assert_eq!(
                spec.line_height.as_f32(),
                *line_height,
                "{} line height",
                role.name()
            );
            assert_eq!(spec.weight.0, *weight, "{} weight", role.name());
        }
    }

    #[test]
    fn roles_are_shared_across_consumers_without_new_sizes() {
        let distinct: std::collections::BTreeSet<u32> = TypeRole::ALL
            .iter()
            .map(|role| role.spec().step.size.as_f32().to_bits())
            .collect();
        assert!(
            distinct.len() <= SCALE.len(),
            "roles may not introduce sizes outside the scale"
        );
    }

    #[test]
    fn step_lookup_snaps_off_grid_sizes_downwards_on_a_tie() {
        assert_eq!(step_for_pixels(9.5), MICRO);
        assert_eq!(step_for_pixels(10.5), MICRO);
        assert_eq!(step_for_pixels(11.5), CAPTION);
        assert_eq!(step_for_pixels(12.5), COMPACT);
        assert_eq!(step_for_pixels(13.5), BODY);
        assert_eq!(step_for_pixels(14.4), BODY_LARGE);
        assert_eq!(step_for_pixels(15.5), TITLE);
        assert_eq!(step_for_pixels(28.0), HEADING);
    }
}
