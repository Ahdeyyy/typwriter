// Two operations: restore the whole workspace to a snapshot, or restore a
// single file. Both record a safety `PreRestore` snapshot of the current
// state first so the user can step back if they restored the wrong point.

use std::path::{Component, Path, PathBuf};

use log::{error, info};

use super::commit::{commit_if_changed_ctx, CommitContext, CommitTrigger};
use super::fs::WorkingTreeFs;
use super::paths::is_ignored_rel;
use super::retention::RetentionPolicy;
use super::store::{find_snapshot_by_id, read_blob};

/// Restore the working tree to match `commit_id`.
///
/// Safety: snapshot the current state as a `PreRestore` first (so the prior
/// state is still reachable in history), then write ONLY files whose hash
/// differs from the working tree (skipping unchanged assets completely!) and
/// remove any path that exists locally but isn't in the target.
pub fn restore_workspace(
    workspace_root: &Path,
    fs: &(impl WorkingTreeFs + Sync),
    ctx: &mut CommitContext,
    commit_id: &str,
) -> Result<(), String> {
    // Safety snapshot — also yields the current working tree's exact path→hash
    // map so we don't have to walk the workspace a second time.
    let (_, current_files) = commit_if_changed_ctx(
        workspace_root,
        fs,
        ctx,
        CommitTrigger::PreRestore,
        "Pre-restore snapshot",
        &RetentionPolicy::unlimited(),
    )?;

    let target = find_snapshot_by_id(fs, workspace_root, commit_id)?;

    // Write only target files whose content hash differs from what is already
    // on disk (avoids decompressing and rewriting hundreds of MB of unchanged
    // assets, flooding the OS file watcher, and invalidating `TreeIndex`).
    let mut written = 0usize;
    for (rel, hash) in &target.files {
        if is_ignored_rel(rel) {
            continue;
        }
        if current_files.get(rel) == Some(hash) {
            continue;
        }
        let bytes = read_blob(fs, workspace_root, hash)?;
        let abs = workspace_root.join(rel);
        if let Some(parent) = abs.parent() {
            fs.create_dir_all(parent)?;
        }
        fs.write_file(&abs, &bytes)?;
        let stat = fs.stat(&abs);
        ctx.index.record(rel, stat.as_ref(), hash);
        written += 1;
    }

    let mut delete_failures: Vec<(PathBuf, String)> = Vec::new();
    let mut removed = 0usize;
    for rel in current_files.keys() {
        if !target.files.contains_key(rel) {
            let abs = workspace_root.join(rel);
            if let Err(e) = fs.remove_file(&abs) {
                error!("vcs::restore_workspace: failed to remove {abs:?}: {e}");
                delete_failures.push((abs, e));
                continue;
            }
            prune_empty_parents(fs, workspace_root, &abs);
            removed += 1;
        }
    }

    if !delete_failures.is_empty() {
        let (first_path, first_err) = &delete_failures[0];
        return Err(format!(
            "restore to {} incomplete: {} file(s) could not be removed (first: {:?}: {})",
            commit_id,
            delete_failures.len(),
            first_path,
            first_err
        ));
    }

    ctx.index.retain_matching(|rel| target.files.contains_key(rel));
    ctx.index.save(fs);

    // Advance HEAD to the restored snapshot and update the cached HEAD manifest.
    super::store::write_head(fs, workspace_root, &target.id)?;
    let target_len = target.files.len();
    ctx.head_manifest = Some(target);

    info!(
        "vcs::restore_workspace: restored to {} ({written} written, {removed} removed, {target_len} total)",
        commit_id,
    );
    Ok(())
}

/// Restore a single file. The rest of the workspace is left alone. If the
/// file didn't exist in the target snapshot, this becomes a delete.
pub fn restore_file(
    workspace_root: &Path,
    fs: &(impl WorkingTreeFs + Sync),
    ctx: &mut CommitContext,
    commit_id: &str,
    rel_path: &str,
) -> Result<(), String> {
    let target_path = normalize_restore_path(rel_path)?;
    let abs = workspace_child_path(workspace_root, &target_path)?;

    let (_, current_files) = commit_if_changed_ctx(
        workspace_root,
        fs,
        ctx,
        CommitTrigger::PreRestore,
        &format!("Pre-restore (single file): {rel_path}"),
        &RetentionPolicy::unlimited(),
    )?;

    let target = find_snapshot_by_id(fs, workspace_root, commit_id)?;
    let path_key = target_path.to_string_lossy().replace('\\', "/");
    if is_ignored_rel(&path_key) {
        return Err(format!(
            "invalid restore path {rel_path:?}: workspace metadata is not versioned"
        ));
    }

    match target.files.get(&path_key) {
        Some(hash) => {
            if current_files.get(&path_key) != Some(hash) {
                let bytes = read_blob(fs, workspace_root, hash)?;
                if let Some(parent) = abs.parent() {
                    ensure_existing_ancestor_within_workspace(fs, workspace_root, parent)?;
                    fs.create_dir_all(parent)?;
                }
                fs.write_file(&abs, &bytes)?;
                let stat = fs.stat(&abs);
                ctx.index.record(&path_key, stat.as_ref(), hash);
                ctx.index.save(fs);
            }
            info!("vcs::restore_file: restored {rel_path} from {commit_id}");
        }
        None => {
            if fs.exists(&abs) {
                fs.remove_file(&abs).map_err(|e| {
                    error!("vcs::restore_file: failed to remove {abs:?}: {e}");
                    e
                })?;
                ctx.index.retain_matching(|rel| rel != path_key);
                ctx.index.save(fs);
            }
            info!("vcs::restore_file: deleted {rel_path} (absent in {commit_id})");
        }
    }
    Ok(())
}

// ─── Helpers ────────────────────────────────────────────────────────────────

fn normalize_restore_path(rel_path: &str) -> Result<PathBuf, String> {
    let normalized = rel_path.trim_start_matches(['/', '\\']).replace('\\', "/");
    if normalized.is_empty() {
        return Err("invalid restore path: empty path".into());
    }

    // `Path::components()` silently skips interior `.` segments, so it can't
    // be the only check: a `.` or `..` (or empty) segment must be rejected
    // outright — otherwise the un-normalized string leaks into snapshot keys
    // and never matches the stored `docs/main.typ` form.
    let segments_ok = normalized
        .split('/')
        .all(|segment| !segment.is_empty() && segment != "." && segment != "..");

    let path = PathBuf::from(&normalized);
    if segments_ok
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
    {
        Ok(path)
    } else {
        Err(format!(
            "invalid restore path {rel_path:?}: path must stay within the workspace"
        ))
    }
}

fn workspace_child_path(workspace_root: &Path, rel_path: &Path) -> Result<PathBuf, String> {
    let abs = workspace_root.join(rel_path);
    if abs.starts_with(workspace_root) {
        Ok(abs)
    } else {
        Err(format!(
            "restore path {rel_path:?} resolves outside workspace {workspace_root:?}"
        ))
    }
}

fn ensure_existing_ancestor_within_workspace(
    fs: &impl WorkingTreeFs,
    workspace_root: &Path,
    parent: &Path,
) -> Result<(), String> {
    let mut ancestor = parent;
    while !fs.exists(ancestor) {
        ancestor = ancestor
            .parent()
            .ok_or_else(|| format!("restore parent {parent:?} has no existing ancestor"))?;
    }

    if ancestor.starts_with(workspace_root) {
        Ok(())
    } else {
        Err(format!(
            "restore parent {parent:?} resolves outside workspace {workspace_root:?}"
        ))
    }
}

fn prune_empty_parents(fs: &impl WorkingTreeFs, workspace_root: &Path, file: &Path) {
    let mut cur = file.parent();
    while let Some(dir) = cur {
        if dir == workspace_root {
            break;
        }
        match fs.read_dir(dir) {
            Ok(entries) if entries.is_empty() => {}
            Ok(_) => break,
            Err(_) => break,
        }
        if fs.remove_dir(dir).is_err() {
            break;
        }
        cur = dir.parent();
    }
}

#[cfg(test)]
mod tests {
    use super::normalize_restore_path;
    use std::path::PathBuf;

    #[test]
    fn normalize_restore_path_allows_workspace_relative_paths() {
        assert_eq!(
            normalize_restore_path("docs/main.typ"),
            Ok(PathBuf::from("docs/main.typ"))
        );
        assert_eq!(
            normalize_restore_path("/docs\\main.typ"),
            Ok(PathBuf::from("docs/main.typ"))
        );
    }

    #[test]
    fn normalize_restore_path_rejects_traversal() {
        assert!(normalize_restore_path("../important_file").is_err());
        assert!(normalize_restore_path("docs/../../important_file").is_err());
    }

    #[test]
    fn normalize_restore_path_rejects_empty_and_current_dir_paths() {
        assert!(normalize_restore_path("").is_err());
        assert!(normalize_restore_path(".").is_err());
        assert!(normalize_restore_path("docs/./main.typ").is_err());
    }
}
