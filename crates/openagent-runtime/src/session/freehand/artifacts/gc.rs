//! Reference-aware garbage collection across all five transcript roots (`G3`, `GRB-6`).

use super::types::{ArtifactError, GcReport};
use super::{ArtifactStore, is_symlink_or_reparse, is_valid_artifact_id, is_valid_shard};
use std::collections::BTreeSet;
use std::path::Path;

impl ArtifactStore {
    /// Reference-aware GC scanning all 5 transcript roots (`freehand/*/transcript.json`,
    /// `subagents/*/transcript.json` + nested, `*.bak`, `pre-compact.*`, `quarantine.*`) and
    /// deleting only unreferenced orphan blobs and stale ownership index entries.
    ///
    /// # Errors
    ///
    /// Returns [`ArtifactError`] if locking or persisting the updated index fails.
    pub fn gc_unreferenced_artifacts(&self) -> Result<GcReport, ArtifactError> {
        let mut referenced = BTreeSet::new();
        let mut scanned_roots = 0usize;
        for root_name in ["freehand", "subagents"] {
            let dir = self.data_dir.join(root_name);
            scan_transcript_tree(&dir, &mut referenced, &mut scanned_roots);
        }
        let _guard = self
            .index_lock
            .lock()
            .map_err(|_| ArtifactError::Io("artifact index lock poisoned".to_owned()))?;
        let mut deleted_blobs = 0usize;
        if let Ok(entries) = self.root_dir.entries() {
            for entry in entries.flatten() {
                let shard = entry.file_name().to_string_lossy().into_owned();
                if !is_valid_shard(&shard) {
                    continue;
                }
                let Ok(Some(shard_dir)) = self.open_shard(&shard, false) else {
                    continue;
                };
                if let Ok(blobs) = shard_dir.entries() {
                    for blob in blobs.flatten() {
                        let name = blob.file_name().to_string_lossy().into_owned();
                        if !is_valid_artifact_id(&name) || referenced.contains(&name) {
                            continue;
                        }
                        let blob_path = self.root_path.join(&shard).join(&name);
                        if let Ok(meta) = std::fs::symlink_metadata(&blob_path)
                            && !is_symlink_or_reparse(&meta)
                            && meta.is_file()
                            && shard_dir.remove_file(&name).is_ok()
                        {
                            deleted_blobs = deleted_blobs.saturating_add(1);
                        }
                    }
                }
            }
        }
        let mut index = self.load_index()?;
        let mut pruned_index_entries = 0usize;
        index.entries.retain(|id, owners| {
            if referenced.contains(id) {
                true
            } else {
                pruned_index_entries = pruned_index_entries.saturating_add(owners.len());
                false
            }
        });
        if pruned_index_entries > 0 {
            self.save_index(&index)?;
        }
        Ok(GcReport {
            scanned_roots,
            referenced_ids: referenced.len(),
            deleted_blobs,
            pruned_index_entries,
        })
    }
}

fn is_gc_scan_filename(name: &str) -> bool {
    name == "transcript.json"
        || Path::new(name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("bak"))
        || name.contains("pre-compact.")
        || name.contains("quarantine.")
}

fn scan_transcript_tree(dir: &Path, referenced: &mut BTreeSet<String>, scanned_roots: &mut usize) {
    let Ok(meta) = std::fs::symlink_metadata(dir) else {
        return;
    };
    if is_symlink_or_reparse(&meta) || !meta.is_dir() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(entry_meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if is_symlink_or_reparse(&entry_meta) {
            continue;
        }
        if entry_meta.is_dir() {
            scan_transcript_tree(&path, referenced, scanned_roots);
        } else if entry_meta.is_file()
            && let Some(name) = path.file_name().and_then(|n| n.to_str())
            && is_gc_scan_filename(name)
            && let Ok(text) = std::fs::read_to_string(&path)
        {
            *scanned_roots = scanned_roots.saturating_add(1);
            extract_hex64_ids(&text, referenced);
        }
    }
}

fn extract_hex64_ids(text: &str, out: &mut BTreeSet<String>) {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if matches!(bytes[i], b'0'..=b'9' | b'a'..=b'f') {
            let start = i;
            while i < bytes.len() && matches!(bytes[i], b'0'..=b'9' | b'a'..=b'f') {
                i += 1;
            }
            if i - start == 64 {
                out.insert(text[start..i].to_owned());
            }
        } else {
            i += 1;
        }
    }
}
