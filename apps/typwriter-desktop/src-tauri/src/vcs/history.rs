// Walk the snapshot directory in reverse chronological order. "Changed files"
// for each entry is the per-path set-difference of its file map against its
// parent — the timeline UI uses this to color points by which files were
// touched.

use std::collections::HashMap;
use std::path::Path;

use serde::Serialize;

use super::commit::{changed_files, CommitTrigger};
use super::fs::WorkingTreeFs;
use super::paths::snapshots_dir;
use super::store::{find_snapshot_by_id, SnapshotManifest};

/// Single entry in the restore-point timeline.
#[derive(Serialize, Clone, Debug)]
pub struct RestorePoint {
    /// Hex snapshot id (sha-256, 64 chars).
    pub id: String,
    /// Parent snapshot id, if any.
    pub parent_id: Option<String>,
    /// Plain message (no trigger prefix — the trigger is its own field).
    pub message: String,
    /// Drives default coloring + iconography in the timeline.
    pub trigger: CommitTrigger,
    /// Seconds since the Unix epoch (matches the previous gix-based shape).
    pub timestamp_seconds: i64,
    /// Workspace-relative paths whose hash differs from the parent's. For the
    /// initial snapshot, every file is listed.
    pub changed_files: Vec<String>,
}

pub fn list_history(
    workspace_root: &Path,
    fs: &impl WorkingTreeFs,
    limit: Option<usize>,
) -> Result<Vec<RestorePoint>, String> {
    let dir = snapshots_dir(workspace_root);
    if !fs.exists(&dir) {
        return Ok(Vec::new());
    }
    let mut entries = fs.read_dir(&dir)?;
    entries.retain(|e| e.is_file && e.name.ends_with(".json"));
    if entries.is_empty() {
        return Ok(Vec::new());
    }
    // Filenames are `<timestamp_ms>_<id8>.json` — sorting newest-first lets us
    // read ONLY the newest `limit` manifests (+ any parent needed for
    // `changed_files`) instead of parsing 100% of history on every refresh.
    entries.sort_by(|a, b| b.name.cmp(&a.name));

    let take_count = limit.map(|n| n.min(entries.len())).unwrap_or(entries.len());
    if take_count == 0 {
        return Ok(Vec::new());
    }

    // Parse the newest `take_count` manifests (plus 1 extra entry if present,
    // which is almost always the parent of the oldest returned item).
    let read_count = (take_count + 1).min(entries.len());
    let mut manifests: Vec<SnapshotManifest> = Vec::with_capacity(read_count);
    for entry in entries.iter().take(read_count) {
        let bytes = fs.read_file(&entry.path)?;
        let manifest: SnapshotManifest = serde_json::from_slice(&bytes)
            .map_err(|e| format!("parse snapshot {:?}: {e}", entry.path))?;
        manifests.push(manifest);
    }

    // Map snapshot id → index into `manifests` (zero deep-cloning of manifests!).
    let mut by_id: HashMap<String, usize> = HashMap::with_capacity(manifests.len());
    for (idx, m) in manifests.iter().enumerate() {
        by_id.insert(m.id.clone(), idx);
    }

    // If any returned snapshot's parent fell outside the newest `read_count`
    // (e.g., after a restore created a branch from an older point), load just
    // that parent on demand.
    let mut extra_parents: HashMap<String, SnapshotManifest> = HashMap::new();
    for manifest in manifests.iter().take(take_count) {
        if let Some(parent_id) = manifest.parent.as_deref() {
            if !by_id.contains_key(parent_id) && !extra_parents.contains_key(parent_id) {
                if let Ok(parent_manifest) = find_snapshot_by_id(fs, workspace_root, parent_id) {
                    extra_parents.insert(parent_id.to_string(), parent_manifest);
                }
            }
        }
    }

    let mut out = Vec::with_capacity(take_count);
    for manifest in manifests.iter().take(take_count) {
        let parent = manifest.parent.as_deref().and_then(|p| {
            by_id
                .get(p)
                .map(|&idx| &manifests[idx])
                .or_else(|| extra_parents.get(p))
        });
        let changed = changed_files(manifest, parent);

        out.push(RestorePoint {
            id: manifest.id.clone(),
            parent_id: manifest.parent.clone(),
            message: manifest.message.clone(),
            trigger: manifest.trigger,
            timestamp_seconds: manifest.created_at_ms / 1000,
            changed_files: changed,
        });
    }
    Ok(out)
}
