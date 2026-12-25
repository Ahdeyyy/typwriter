// Diff a snapshot against the working tree, or against another snapshot.
// Each file entry carries both before/after blob contents; the actual
// line-diff is computed in JS by `@pierre/diff` on the frontend.
//
// Files larger than `MAX_TEXT_BYTES` or containing NUL bytes are flagged as
// binary so the renderer can show a stub instead of dumping bytes.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::Serialize;

use super::fs::{FileStat, WorkingTreeFs};
use super::index::TreeIndex;
use super::paths::{is_ignored_name, is_ignored_rel};
use super::store::{find_snapshot_by_id, hex_sha256, read_blob};

/// Anything bigger than this we treat as "too large to diff inline". Keeps
/// the IPC payload reasonable and avoids choking the renderer on huge logs.
const MAX_TEXT_BYTES: usize = 256 * 1024;

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "snake_case")]
pub enum FileDiffStatus {
    Added,
    Removed,
    Modified,
}

#[derive(Serialize, Clone, Debug)]
pub struct FileDiff {
    /// Workspace-relative, forward-slash path.
    pub path: String,
    pub status: FileDiffStatus,
    /// `true` when either side is non-UTF-8 or above the size cap.
    pub binary: bool,
    /// UTF-8 content at the "from" side, or `None` if the file was added.
    pub before: Option<String>,
    /// UTF-8 content at the "to" side, or `None` if the file was removed.
    pub after: Option<String>,
    pub before_bytes: usize,
    pub after_bytes: usize,
}

#[derive(Serialize, Clone, Debug)]
pub struct WorkspaceDiff {
    pub files: Vec<FileDiff>,
}

/// Diff a snapshot against the current working tree. Compares content hashes
/// (reusing `TreeIndex` to skip reading unchanged files) BEFORE decompressing
/// blobs or loading bytes into RAM, so viewing a 1-file diff in a 200 MB
/// workspace never touches untouched assets.
pub fn diff_vs_current(
    workspace_root: &Path,
    fs: &impl WorkingTreeFs,
    index: &mut TreeIndex,
    commit_id: &str,
) -> Result<WorkspaceDiff, String> {
    let manifest = find_snapshot_by_id(fs, workspace_root, commit_id)?;
    let mut working: BTreeMap<String, (PathBuf, Option<FileStat>)> = BTreeMap::new();
    collect_working_entries(workspace_root, workspace_root, fs, &mut working)?;

    let mut all_paths: BTreeSet<&str> = BTreeSet::new();
    for p in manifest.files.keys() {
        if !is_ignored_rel(p) {
            all_paths.insert(p.as_str());
        }
    }
    for p in working.keys() {
        all_paths.insert(p.as_str());
    }

    let mut files = Vec::new();
    for path in all_paths {
        let from_hash = manifest.files.get(path);
        let to_entry = working.get(path);
        match (from_hash, to_entry) {
            (Some(fh), Some((abs, stat))) => {
                // Fast path: if `TreeIndex` confirms the working file's hash
                // matches the snapshot hash, skip BOTH disk read and zstd
                // decompression completely.
                if let Some(cached_hash) = stat.as_ref().and_then(|s| index.lookup(path, s)) {
                    if cached_hash == fh.as_str() {
                        continue;
                    }
                }
                let after_bytes = fs.read_file(abs)?;
                let cur_hash = hex_sha256(&after_bytes);
                if cur_hash == *fh {
                    continue;
                }
                let before_bytes = read_blob(fs, workspace_root, fh)?;
                if let Some(d) = file_diff(path, Some(&before_bytes), Some(&after_bytes)) {
                    files.push(d);
                }
            }
            (Some(fh), None) => {
                let before_bytes = read_blob(fs, workspace_root, fh)?;
                if let Some(d) = file_diff(path, Some(&before_bytes), None) {
                    files.push(d);
                }
            }
            (None, Some((abs, _))) => {
                let after_bytes = fs.read_file(abs)?;
                if let Some(d) = file_diff(path, None, Some(&after_bytes)) {
                    files.push(d);
                }
            }
            (None, None) => {}
        }
    }

    Ok(WorkspaceDiff { files })
}

/// Diff two snapshots. Compares hashes in `from.files` vs `to.files` first and
/// ONLY decompresses blobs for paths that were added, removed, or modified.
pub fn diff_between(
    workspace_root: &Path,
    fs: &impl WorkingTreeFs,
    from_id: &str,
    to_id: &str,
) -> Result<WorkspaceDiff, String> {
    let from = find_snapshot_by_id(fs, workspace_root, from_id)?;
    let to = find_snapshot_by_id(fs, workspace_root, to_id)?;

    let mut all_paths: BTreeSet<&str> = BTreeSet::new();
    for p in from.files.keys().chain(to.files.keys()) {
        if !is_ignored_rel(p) {
            all_paths.insert(p.as_str());
        }
    }

    let mut files = Vec::new();
    for path in all_paths {
        let fh = from.files.get(path);
        let th = to.files.get(path);
        if fh == th {
            continue;
        }
        let before = match fh {
            Some(h) => Some(read_blob(fs, workspace_root, h)?),
            None => None,
        };
        let after = match th {
            Some(h) => Some(read_blob(fs, workspace_root, h)?),
            None => None,
        };
        if let Some(d) = file_diff(path, before.as_ref(), after.as_ref()) {
            files.push(d);
        }
    }

    Ok(WorkspaceDiff { files })
}

// ─── Internal ───────────────────────────────────────────────────────────────

fn file_diff(name: &str, before: Option<&Vec<u8>>, after: Option<&Vec<u8>>) -> Option<FileDiff> {
    let (status, before_bytes, after_bytes) = match (before, after) {
        (Some(a), Some(b)) => {
            if a == b {
                return None;
            }
            (FileDiffStatus::Modified, a.len(), b.len())
        }
        (Some(a), None) => (FileDiffStatus::Removed, a.len(), 0),
        (None, Some(b)) => (FileDiffStatus::Added, 0, b.len()),
        (None, None) => return None,
    };

    let (before_str, before_binary) = before
        .map(|f| decode(f))
        .map(|(s, b)| (Some(s), b))
        .unwrap_or((None, false));

    // Skip decoding `after` if `before` is already known to be binary.
    let (after_str, after_binary) = if before_binary {
        (None, true)
    } else {
        after
            .map(|f| decode(f))
            .map(|(s, b)| (Some(s), b))
            .unwrap_or((None, false))
    };

    let binary = before_binary || after_binary;
    Some(FileDiff {
        path: name.to_string(),
        status,
        binary,
        before: if binary { None } else { before_str },
        after: if binary { None } else { after_str },
        before_bytes,
        after_bytes,
    })
}

/// Heuristic: treat content as binary if it's too large to send over IPC or
/// contains a NUL byte in the first 8 KB.
fn decode(bytes: &[u8]) -> (String, bool) {
    if bytes.len() > MAX_TEXT_BYTES {
        return (String::new(), true);
    }
    let probe_end = bytes.len().min(8 * 1024);
    if bytes[..probe_end].contains(&0) {
        return (String::new(), true);
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => (s.to_string(), false),
        Err(_) => (String::new(), true),
    }
}

fn collect_working_entries(
    workspace_root: &Path,
    dir: &Path,
    fs: &impl WorkingTreeFs,
    out: &mut BTreeMap<String, (PathBuf, Option<FileStat>)>,
) -> Result<(), String> {
    let entries = fs.read_dir(dir)?;
    for entry in entries {
        if is_ignored_name(&entry.name) {
            continue;
        }
        if entry.is_dir {
            collect_working_entries(workspace_root, &entry.path, fs, out)?;
        } else if entry.is_file {
            let rel = match entry.path.strip_prefix(workspace_root) {
                Ok(p) => p,
                Err(_) => continue,
            };
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            let stat = entry.stat.or_else(|| fs.stat(&entry.path));
            out.insert(rel_str, (entry.path, stat));
        }
    }
    Ok(())
}
