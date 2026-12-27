//! Attachment, submission, mention, and byte-size formatting types for composers.

use crate::model_picker::ModelSelection;
use gpui_kit::SharedString;
use gpui_kit::assets::IconName;
use std::path::PathBuf;

/// Metadata for a file attached to a composer draft.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttachedFile {
    path: PathBuf,
    name: SharedString,
    size_bytes: u64,
}

impl AttachedFile {
    /// Creates an attachment entry from a local filesystem path and byte length.
    pub fn from_path(path: PathBuf, size_bytes: u64) -> Self {
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        Self {
            path,
            name: name.into(),
            size_bytes,
        }
    }

    /// Returns the attached file path.
    pub fn path(&self) -> &PathBuf {
        &self.path
    }

    /// Returns the display filename.
    pub fn name(&self) -> &SharedString {
        &self.name
    }

    /// Returns the file size in bytes.
    pub const fn size_bytes(&self) -> u64 {
        self.size_bytes
    }
}

/// Formats byte sizes concisely (`420 B`, `12.4 KB`, `3.1 MB`).
// Display-only formatting to one decimal place; u64 -> f64 precision loss is
// irrelevant for realistic file sizes.
#[allow(clippy::cast_precision_loss)]
pub fn format_bytes(bytes: u64) -> String {
    if bytes >= 1_048_576 {
        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

/// Category requested from [`super::ChatComposer::on_attach`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AttachmentKind {
    /// Local document or source file.
    #[default]
    File,
    /// Image or screenshot asset.
    Image,
    /// Workspace directory or folder context.
    Folder,
    /// Connected knowledge base item.
    Knowledge,
}

impl AttachmentKind {
    /// Returns the concise UI label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::File => "File",
            Self::Image => "Image",
            Self::Folder => "Folder",
            Self::Knowledge => "Knowledge",
        }
    }

    /// Returns the matching icon.
    pub const fn icon(self) -> IconName {
        match self {
            Self::File => IconName::FileText,
            Self::Image => IconName::Image,
            Self::Folder => IconName::Folder,
            Self::Knowledge => IconName::BookOpen,
        }
    }

    /// All supported attachment kinds in picker order.
    pub const ALL: &'static [Self] = &[Self::File, Self::Image, Self::Folder, Self::Knowledge];
}

/// Category of a mention result: a file or a folder in the workspace.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MentionCategory {
    /// A workspace file.
    #[default]
    File,
    /// A workspace folder.
    Folder,
}

impl MentionCategory {
    /// Returns the concise UI label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::File => "File",
            Self::Folder => "Folder",
        }
    }

    /// Returns the matching icon.
    pub const fn icon(self) -> IconName {
        match self {
            Self::File => IconName::FileText,
            Self::Folder => IconName::Folder,
        }
    }

    /// All supported mention categories in picker order.
    pub const ALL: &'static [Self] = &[Self::File, Self::Folder];
}

/// A single mention search result returned for `@` completions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MentionResult {
    /// Stable identifier for the result (usually the workspace-relative path).
    pub id: SharedString,
    /// Filesystem path to the file or folder.
    pub path: PathBuf,
    /// Display name (filename or folder name).
    pub name: SharedString,
    /// Whether this is a file or folder.
    pub category: MentionCategory,
    /// Character ranges within `name` that match the user's query, for highlighting.
    pub matched_ranges: Vec<(usize, usize)>,
}

/// Structured prompt submission emitted by [`super::Composer`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Submission {
    /// Trimmed prompt body text.
    pub text: String,
    /// Active model selection when submitted.
    pub model: ModelSelection,
    /// Attached files included with this prompt.
    pub attachments: Vec<AttachedFile>,
}

impl Submission {
    /// Creates a new prompt submission payload.
    pub fn new(
        text: impl Into<String>,
        model: ModelSelection,
        attachments: Vec<AttachedFile>,
    ) -> Self {
        Self {
            text: text.into(),
            model,
            attachments,
        }
    }

    /// Returns `true` if there is neither non-whitespace text nor any attachments.
    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty() && self.attachments.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn submission_empty_check_respects_attachments() {
        let empty = Submission::new("   ", ModelSelection::Auto, Vec::new());
        assert!(empty.is_empty());

        let with_file = Submission::new(
            "",
            ModelSelection::model("ember/swift-2"),
            vec![AttachedFile::from_path(PathBuf::from("notes.md"), 42)],
        );
        assert!(!with_file.is_empty());
    }

    #[test]
    fn mention_category_labels_and_icons() {
        assert_eq!(MentionCategory::File.label(), "File");
        assert_eq!(MentionCategory::Folder.label(), "Folder");
        assert_eq!(MentionCategory::ALL.len(), 2);
    }
}
