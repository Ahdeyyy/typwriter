// Build a snapshot from the working tree, dedupe against HEAD, persist
// manifest + new blobs, advance HEAD, then prune. Every read/write goes
// through `WorkingTreeFs`.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use log::{debug, info};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use super::fs::{FileStat, WorkingTreeFs};
use super::index::TreeIndex;
use super::paths::{is_ignored_name, object_path};
use super::retention::{prune_snapshots, RetentionPolicy};
use super::store::{
    build_manifest, find_snapshot_by_id, read_head, write_blob_if_missing,
    write_head, write_snapshot, SnapshotManifest,
};

/// What caused this snapshot. Stored as an enum field on the manifest (not
/// parsed out of a free-form commit message like the previous gix-based
/// system did) so the timeline UI doesn't depend on string format.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CommitTrigger {
    /// First commit when history is initialized.
    Initial,
    /// User explicitly created a restore point.
    Manual,
    /// Triggered by saving a file.
    Save,
    /// Triggered by a successful compile.
    Compile,
    /// Snapshot of working state captured before restoring (safety net).
    PreRestore,
    /// Triggered by a structural file operation (create / delete / rename /
    /// move / import) so the change can be undone from the timeline.
    FileOp,
}

impl CommitTrigger {
    pub(crate) fn tag(self) -> &'static str {
        match self {
            CommitTrigger::Initial => "initial",
            CommitTrigger::Manual => "manual",
            CommitTrigger::Save => "save",
            CommitTrigger::Compile => "compile",
            CommitTrigger::PreRestore => "pre-restore",
            CommitTrigger::FileOp => "file-op",
        }
    }

    /// Manual / Initial / PreRestore / FileOp snapshots are user-driven or
    /// safety-critical — they never get pruned by retention rules. FileOp
    /// points record structural changes (delete / rename / move) and are the
    /// recovery anchor for them, so they must survive aggressive retention.
    pub fn is_preserved(self) -> bool {
        matches!(
            self,
            CommitTrigger::Manual
                | CommitTrigger::Initial
                | CommitTrigger::PreRestore
                | CommitTrigger::FileOp
        )
    }
}

/// Per-workspace in-memory state carried across consecutive commits under
/// `VcsState::commit_lock`:
///   * `index` — stat cache (`path -> (len, mtime, hash)`).
///   * `head_manifest` — cached HEAD `(id, manifest)` so every save doesn't
///     scan `snapshots/` and re-parse HEAD JSON.
///   * `verified_blobs` — hashes known to exist in `objects/` since the last
///     prune, avoiding an `fs.exists()` syscall per unchanged file on every walk.
pub struct CommitContext {
    pub index: TreeIndex,
    pub head_manifest: Option<SnapshotManifest>,
    pub verified_blobs: HashSet<String>,
}

impl CommitContext {
    pub fn load(fs: &impl WorkingTreeFs, root: &Path) -> Self {
        Self {
            index: TreeIndex::load(fs, root),
            head_manifest: None,
            verified_blobs: HashSet::new(),
        }
    }

    pub fn root(&self) -> &Path {
        self.index.root()
    }
}

/// Walk the working tree, hash every file whose stat changed since the last
/// walk (see [`TreeIndex`]), write blobs that aren't already in the object
/// store, and compare the resulting (path → hash) map against HEAD. If
/// identical, no-op. Otherwise persist the manifest and update HEAD.
///
/// Returns `(Option<new_snapshot_id>, working_tree_files)` so callers like
/// `restore_workspace` can reuse the working-tree hash map without walking the
/// workspace a second time.
pub fn commit_if_changed_ctx(
    workspace_root: &Path,
    fs: &(impl WorkingTreeFs + Sync),
    ctx: &mut CommitContext,
    trigger: CommitTrigger,
    message: &str,
    retention: &RetentionPolicy,
) -> Result<(Option<String>, BTreeMap<String, String>), String> {
    let files = build_tree(workspace_root, fs, &mut ctx.index, &mut ctx.verified_blobs)?;

    let parent_id = read_head(fs, workspace_root)?;
    if let Some(parent) = parent_id.as_deref() {
        let cached_matches = ctx
            .head_manifest
            .as_ref()
            .is_some_and(|m| m.id == parent);
        if !cached_matches {
            ctx.head_manifest = find_snapshot_by_id(fs, workspace_root, parent).ok();
        }
        if let Some(parent_manifest) = &ctx.head_manifest {
            if parent_manifest.files == files {
                debug!("vcs::commit: working tree matches HEAD, skipping");
                return Ok((None, files));
            }
        }
    } else {
        ctx.head_manifest = None;
    }

    let created_at_ms = now_ms();
    let manifest = build_manifest(
        parent_id,
        created_at_ms,
        trigger,
        message,
        files.clone(),
    );

    write_snapshot(fs, workspace_root, &manifest)?;
    write_head(fs, workspace_root, &manifest.id)?;

    let id = manifest.id.clone();
    let short = &id[..id.len().min(8)];
    info!("vcs::commit: {} {} -> {}", trigger.tag(), short, message);
    ctx.head_manifest = Some(manifest);

    // Pruning runs after each successful commit. Only clear `verified_blobs`
    // if objects were actually swept from disk.
    match prune_snapshots(fs, workspace_root, retention) {
        Ok(true) => ctx.verified_blobs.clear(),
        Ok(false) => {}
        Err(err) => log::warn!("vcs::commit: prune failed: {err}"),
    }

    Ok((Some(id), files))
}

/// Walk the working tree, hash every file whose stat changed since the last
/// walk (see [`TreeIndex`]), write blobs that aren't already in the object
/// store, and compare the resulting (path → hash) map against HEAD. If
/// identical, no-op. Otherwise persist the manifest and update HEAD.
///
/// Returns the new snapshot id, or `None` when there was nothing to commit.
#[allow(dead_code)]
pub fn commit_if_changed(
    workspace_root: &Path,
    fs: &(impl WorkingTreeFs + Sync),
    index: &mut TreeIndex,
    trigger: CommitTrigger,
    message: &str,
    retention: &RetentionPolicy,
) -> Result<Option<String>, String> {
    let mut verified = HashSet::new();
    let files = build_tree(workspace_root, fs, index, &mut verified)?;

    let parent_id = read_head(fs, workspace_root)?;
    if let Some(parent) = parent_id.as_deref() {
        if let Ok(parent_manifest) = find_snapshot_by_id(fs, workspace_root, parent) {
            if parent_manifest.files == files {
                debug!("vcs::commit: working tree matches HEAD, skipping");
                return Ok(None);
            }
        }
    }

    let created_at_ms = now_ms();
    let manifest = build_manifest(
        parent_id.clone(),
        created_at_ms,
        trigger,
        message,
        files,
    );

    write_snapshot(fs, workspace_root, &manifest)?;
    write_head(fs, workspace_root, &manifest.id)?;

    let short = &manifest.id[..manifest.id.len().min(8)];
    info!("vcs::commit: {} {} -> {}", trigger.tag(), short, message);

    if let Err(err) = prune_snapshots(fs, workspace_root, retention) {
        log::warn!("vcs::commit: prune failed: {err}");
    }

    Ok(Some(manifest.id))
}

/// Recursively walk `workspace_root`, skipping the ignored metadata dirs,
/// and build a flat path → blob-hash map. Uncached files are read, hashed, and
/// zstd-compressed in parallel via Rayon.
pub(crate) fn build_tree(
    workspace_root: &Path,
    fs: &(impl WorkingTreeFs + Sync),
    index: &mut TreeIndex,
    verified_blobs: &mut HashSet<String>,
) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    let mut to_hash: Vec<(String, PathBuf, Option<FileStat>)> = Vec::new();
    walk_collect(
        workspace_root,
        workspace_root,
        fs,
        index,
        verified_blobs,
        &mut out,
        &mut to_hash,
    )?;

    if to_hash.len() > 1 {
        let hashed: Result<Vec<(String, Option<FileStat>, String)>, String> = to_hash
            .into_par_iter()
            .map(|(rel_str, abs, stat)| {
                let bytes = fs.read_file(&abs)?;
                let hash = write_blob_if_missing(fs, workspace_root, &bytes)?;
                Ok((rel_str, stat, hash))
            })
            .collect();
        for (rel_str, stat, hash) in hashed? {
            index.record(&rel_str, stat.as_ref(), &hash);
            verified_blobs.insert(hash.clone());
            out.insert(rel_str, hash);
        }
    } else if let Some((rel_str, abs, stat)) = to_hash.into_iter().next() {
        let bytes = fs.read_file(&abs)?;
        let hash = write_blob_if_missing(fs, workspace_root, &bytes)?;
        index.record(&rel_str, stat.as_ref(), &hash);
        verified_blobs.insert(hash.clone());
        out.insert(rel_str, hash);
    }

    index.retain_matching(|rel| out.contains_key(rel));
    index.save(fs);
    Ok(out)
}

fn walk_collect(
    workspace_root: &Path,
    dir: &Path,
    fs: &impl WorkingTreeFs,
    index: &TreeIndex,
    verified_blobs: &mut HashSet<String>,
    out: &mut BTreeMap<String, String>,
    to_hash: &mut Vec<(String, PathBuf, Option<FileStat>)>,
) -> Result<(), String> {
    let entries = fs.read_dir(dir)?;
    for entry in entries {
        if is_ignored_name(&entry.name) {
            continue;
        }
        if entry.is_dir {
            walk_collect(
                workspace_root,
                &entry.path,
                fs,
                index,
                verified_blobs,
                out,
                to_hash,
            )?;
        } else if entry.is_file {
            let rel = match entry.path.strip_prefix(workspace_root) {
                Ok(p) => p,
                Err(_) => continue,
            };
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            // Reuse metadata already fetched by `read_dir` (free on Windows)
            // before falling back to a separate `stat()` syscall.
            let stat = entry.stat.or_else(|| fs.stat(&entry.path));
            let cached = stat.as_ref().and_then(|stat| {
                let hash = index.lookup(&rel_str, stat)?;
                if verified_blobs.contains(hash) {
                    return Some(hash.to_string());
                }
                if fs.exists(&object_path(workspace_root, hash)) {
                    verified_blobs.insert(hash.to_string());
                    return Some(hash.to_string());
                }
                None
            });
            match cached {
                Some(hash) => {
                    out.insert(rel_str, hash);
                }
                None => {
                    to_hash.push((rel_str, entry.path, stat));
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Convenience: take a manifest and return sorted paths whose hashes differ
/// from (or are absent in) the given parent map. Linear O(N + M) merge over
/// the two already-sorted `BTreeMap`s (zero sorting or deduplication).
pub fn changed_files(
    manifest: &SnapshotManifest,
    parent: Option<&SnapshotManifest>,
) -> Vec<String> {
    let Some(parent) = parent else {
        return manifest.files.keys().cloned().collect();
    };
    let mut out = Vec::new();
    let mut a = manifest.files.iter().peekable();
    let mut b = parent.files.iter().peekable();
    while let (Some(&(ak, av)), Some(&(bk, bv))) = (a.peek(), b.peek()) {
        match ak.cmp(bk) {
            std::cmp::Ordering::Less => {
                out.push(ak.clone());
                a.next();
            }
            std::cmp::Ordering::Greater => {
                out.push(bk.clone());
                b.next();
            }
            std::cmp::Ordering::Equal => {
                if av != bv {
                    out.push(ak.clone());
                }
                a.next();
                b.next();
            }
        }
    }
    for (ak, _) in a {
        out.push(ak.clone());
    }
    for (bk, _) in b {
        out.push(bk.clone());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vcs::fs::LocalWorkingTreeFs;
    use crate::vcs::store::read_head;
    use std::path::PathBuf;

    struct TempWorkspace(PathBuf);

    impl TempWorkspace {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("typwriter-commit-{tag}-{}", now_ms()));
            std::fs::create_dir_all(dir.join("chapters")).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempWorkspace {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn commit(root: &Path) -> Option<String> {
        // A fresh index per call, as after an app restart: whatever was
        // persisted is all the walk gets to rely on.
        let fs = LocalWorkingTreeFs;
        let mut index = TreeIndex::load(&fs, root);
        commit_if_changed(
            root,
            &fs,
            &mut index,
            CommitTrigger::Save,
            "test",
            &RetentionPolicy::unlimited(),
        )
        .unwrap()
    }

    #[test]
    fn unchanged_tree_is_a_no_op_and_edits_are_still_seen() {
        let ws = TempWorkspace::new("roundtrip");
        let root = ws.0.as_path();
        std::fs::write(root.join("main.typ"), "= Hello").unwrap();
        std::fs::write(root.join("chapters/one.typ"), "one").unwrap();
        // A subfolder that was opened as its own workspace: its metadata must
        // stay out of the parent's snapshots.
        std::fs::create_dir_all(root.join("chapters/.typwriter/cache")).unwrap();
        std::fs::write(root.join("chapters/.typwriter/cache/page.png"), "png").unwrap();

        let first = commit(root).expect("first commit snapshots the tree");
        assert_eq!(commit(root), None);

        // Same length, so only the mtime (or a re-hash) can reveal the edit.
        std::fs::write(root.join("chapters/one.typ"), "two").unwrap();
        let second = commit(root).expect("an edit produces a new snapshot");
        assert_ne!(first, second);
        assert_eq!(read_head(&LocalWorkingTreeFs, root).unwrap(), Some(second.clone()));

        let manifest = find_snapshot_by_id(&LocalWorkingTreeFs, root, &second).unwrap();
        assert_eq!(
            manifest.files.keys().collect::<Vec<_>>(),
            ["chapters/one.typ", "main.typ"]
        );
        assert_eq!(find_snapshot_by_id(&LocalWorkingTreeFs, root, &first).unwrap().id, first);

        std::fs::remove_file(root.join("main.typ")).unwrap();
        assert!(commit(root).is_some());
    }
}
