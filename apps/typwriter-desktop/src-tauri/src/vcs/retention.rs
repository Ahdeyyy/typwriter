// Pruning policy applied after every successful commit. Manual / Initial /
// PreRestore snapshots are always preserved; auto-snapshots (Save / Compile)
// are subject to the user's configured caps.

use std::collections::HashSet;
use std::path::Path;

use super::fs::WorkingTreeFs;
use super::store::{delete_snapshot_file, read_all_snapshots, sweep_unreferenced_objects};

/// User-configurable bounds on history size. A `0` for either field means
/// "no cap" — matches the previous gix behaviour of keeping everything.
#[derive(Clone, Copy, Debug)]
pub struct RetentionPolicy {
    /// Maximum number of *auto* snapshots to keep. Manual / Initial /
    /// PreRestore don't count against this.
    pub max_auto_count: u32,
    /// Maximum age of *auto* snapshots, in days. Older auto-snapshots get
    /// pruned even if they're under the count cap.
    pub max_auto_age_days: u32,
}

impl Default for RetentionPolicy {
    fn default() -> Self {
        Self {
            max_auto_count: 0,
            max_auto_age_days: 0,
        }
    }
}

impl RetentionPolicy {
    pub fn unlimited() -> Self {
        Self::default()
    }

    fn caps_anything(self) -> bool {
        self.max_auto_count > 0 || self.max_auto_age_days > 0
    }
}

/// Apply the retention policy: drop auto-snapshots that exceed the count or
/// age caps, then GC orphaned blob objects. HEAD is never pruned (the user
/// would be left looking at history that says "you have no current point").
///
/// Returns `Ok(true)` if any snapshot or blob object was deleted, `Ok(false)`
/// otherwise. Short-circuits immediately when nothing needs to be deleted,
/// avoiding a second manifest parse and 256-directory object sweep on every
/// normal commit.
pub fn prune_snapshots(
    fs: &impl WorkingTreeFs,
    workspace_root: &Path,
    policy: &RetentionPolicy,
) -> Result<bool, String> {
    if !policy.caps_anything() {
        return Ok(false);
    }

    let head = super::store::read_head(fs, workspace_root)?;
    let all = read_all_snapshots(fs, workspace_root)?;
    if all.is_empty() {
        return Ok(false);
    }

    // Track indices into `all` rather than deep-cloning every SnapshotManifest
    // (including its full `files` BTreeMap).
    let mut auto_indices: Vec<usize> = Vec::new();
    let mut keep_flags: Vec<bool> = vec![false; all.len()];
    for (idx, (_, manifest)) in all.iter().enumerate() {
        if manifest.trigger.is_preserved() || Some(&manifest.id) == head.as_ref() {
            keep_flags[idx] = true;
        } else {
            auto_indices.push(idx);
        }
    }

    let cutoff_ms = if policy.max_auto_age_days > 0 {
        let now_ms = super::commit::now_ms();
        Some(now_ms - (policy.max_auto_age_days as i64) * 86_400_000)
    } else {
        None
    };

    let mut survivors: Vec<usize> = Vec::with_capacity(auto_indices.len());
    let mut to_delete: Vec<usize> = Vec::new();
    for idx in auto_indices {
        if let Some(cutoff) = cutoff_ms {
            if all[idx].1.created_at_ms < cutoff {
                to_delete.push(idx);
                continue;
            }
        }
        survivors.push(idx);
    }

    if policy.max_auto_count > 0 {
        let cap = policy.max_auto_count as usize;
        if survivors.len() > cap {
            let extra = survivors.len() - cap;
            to_delete.extend(survivors.drain(..extra));
        }
    }

    // Fast path: nothing was pruned — skip deleting manifests, re-parsing
    // history, and sweeping all 256 object directories.
    if to_delete.is_empty() {
        return Ok(false);
    }

    for idx in survivors {
        keep_flags[idx] = true;
    }

    for &idx in &to_delete {
        let path = &all[idx].0;
        if let Err(err) = delete_snapshot_file(fs, path) {
            log::warn!("vcs::prune: delete {path:?}: {err}");
        }
    }

    // Compute referenced blobs directly from the in-memory `all` vector
    // instead of calling `read_all_snapshots` from disk a second time.
    let mut referenced_blobs: HashSet<String> = HashSet::new();
    for (idx, (_, manifest)) in all.iter().enumerate() {
        if !keep_flags[idx] {
            continue;
        }
        for hash in manifest.files.values() {
            referenced_blobs.insert(hash.clone());
        }
    }

    let removed = sweep_unreferenced_objects(fs, workspace_root, &referenced_blobs)?;
    if !to_delete.is_empty() || removed > 0 {
        log::info!(
            "vcs::prune: {} snapshot(s) and {} object(s) removed",
            to_delete.len(),
            removed
        );
    }
    Ok(removed > 0)
}
