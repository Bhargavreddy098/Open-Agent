//! Bundled fonts and their registration with GPUI.
//!
//! Inter Variable carries the interface, IBM Plex Mono carries code, terminal
//! and tool output. Both ship under the SIL Open Font License 1.1, and both
//! licence texts live beside the assets in `assets/fonts/`.
//!
//! The family names below were read from each file's `name` table rather than
//! guessed. `InterVariable.ttf` reports `Inter`, not `Inter Variable`.

use std::borrow::Cow;

use gpui_kit::{App, Result};

/// Family name of the bundled interface font.
pub const UI_FAMILY: &str = "Inter";
/// Family name of the bundled monospace font.
pub const MONO_FAMILY: &str = "IBM Plex Mono";

/// The bundled interface font, `InterVariable.ttf`.
pub const INTER_VARIABLE: &[u8] = include_bytes!("../assets/fonts/InterVariable.ttf");
/// The bundled monospace regular, `IBMPlexMono-Regular.ttf`.
pub const IBM_PLEX_MONO_REGULAR: &[u8] = include_bytes!("../assets/fonts/IBMPlexMono-Regular.ttf");
/// The bundled monospace medium, `IBMPlexMono-Medium.ttf`.
pub const IBM_PLEX_MONO_MEDIUM: &[u8] = include_bytes!("../assets/fonts/IBMPlexMono-Medium.ttf");

/// Every bundled font face, in registration order.
pub const FACES: [&[u8]; 3] = [INTER_VARIABLE, IBM_PLEX_MONO_REGULAR, IBM_PLEX_MONO_MEDIUM];

/// Registers the bundled font faces with GPUI's text system.
///
/// Call once after `gpui_kit::init`. A failure here is a startup error, not a
/// reason to continue with a missing font.
pub fn register_fonts(cx: &mut App) -> Result<()> {
    cx.text_system()
        .add_fonts(FACES.iter().map(|bytes| Cow::Borrowed(*bytes)).collect())
}

/// Total bytes of bundled font data.
pub fn bundled_bytes() -> usize {
    FACES.iter().map(|face| face.len()).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_face_is_a_parseable_truetype_file() {
        for face in FACES {
            assert!(face.len() > 100_000, "face is suspiciously small");
            // TrueType sfnt version 0x00010000.
            assert_eq!(&face[..4], &[0x00, 0x01, 0x00, 0x00]);
        }
    }

    #[test]
    fn family_names_match_the_font_name_tables() {
        assert_eq!(
            name_table_family(INTER_VARIABLE).as_deref(),
            Some(UI_FAMILY)
        );
        assert_eq!(
            name_table_family(IBM_PLEX_MONO_REGULAR).as_deref(),
            Some(MONO_FAMILY)
        );
    }

    #[test]
    fn bundled_size_stays_within_the_approved_budget() {
        // Approved at roughly 1.13 MiB.
        assert!(bundled_bytes() < 1_200_000);
        assert!(bundled_bytes() > 1_000_000);
    }

    /// Reads name ID 16 (typographic family) or 1 (family) from the sfnt `name` table.
    fn name_table_family(face: &[u8]) -> Option<String> {
        let table_count = u16::from_be_bytes([face[4], face[5]]) as usize;
        let mut name_offset = None;
        for index in 0..table_count {
            let record = 12 + index * 16;
            let tag = &face[record..record + 4];
            if tag == b"name" {
                let offset = u32::from_be_bytes([
                    face[record + 8],
                    face[record + 9],
                    face[record + 10],
                    face[record + 11],
                ]) as usize;
                name_offset = Some(offset);
                break;
            }
        }
        let base = name_offset?;
        let count = u16::from_be_bytes([face[base + 2], face[base + 3]]) as usize;
        let storage = base + u16::from_be_bytes([face[base + 4], face[base + 5]]) as usize;
        let mut family = None;
        for index in 0..count {
            let record = base + 6 + index * 12;
            let platform = u16::from_be_bytes([face[record], face[record + 1]]);
            if platform != 3 {
                continue;
            }
            let name_id = u16::from_be_bytes([face[record + 6], face[record + 7]]);
            if name_id != 1 && name_id != 16 {
                continue;
            }
            let length = u16::from_be_bytes([face[record + 8], face[record + 9]]) as usize;
            let start =
                storage + u16::from_be_bytes([face[record + 10], face[record + 11]]) as usize;
            let mut text = String::new();
            for pair in face[start..start + length].chunks_exact(2) {
                text.push(char::from_u32(u32::from(u16::from_be_bytes([
                    pair[0], pair[1],
                ])))?);
            }
            if name_id == 16 || family.is_none() {
                family = Some(text);
            }
        }
        family
    }
}
