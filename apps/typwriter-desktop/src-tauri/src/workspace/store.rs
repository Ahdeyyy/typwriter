// Persistence helpers using tauri-plugin-store.
//
// Stored in a single JSON file ("app_data.json") located in the Tauri app
// data directory.  Two keys are used:
//
//   KEY_RECENT_WORKSPACES    – JSON array of path strings (max 10, newest first)
//   KEY_WORKSPACE_MAIN_FILES – JSON object  { "<root_path>": "<main_file_path>" }
//
// Thumbnail PNGs are written directly to `<workspace_root>/.typwriter/thumbnail.png`.

use std::collections::HashMap;
use std::path::Path;
use std::time::Instant;

use log::{info, warn};
use serde_json::{json, Value as JsonValue};
use tauri::{AppHandle, Manager};
use tauri_plugin_store::StoreExt;

const STORE_FILE: &str = "app_data.json";
const MAX_RECENT: usize = 10;

// JSON keys inside the store file. Keep all references to these strings
// going through these constants so a rename can never silently drift.
const KEY_RECENT_WORKSPACES: &str = "recent_workspaces";
const KEY_WORKSPACE_MAIN_FILES: &str = "workspace_main_files";
const KEY_WORKSPACE_OPEN_TABS: &str = "workspace_open_tabs";
const KEY_RECENT_DOCUMENTS: &str = "recent_documents";
const KEY_DOCUMENT_ROOTS: &str = "document_roots";
static TABS_WRITE_LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

/// Recent standalone files are separate from folders and never create sidecars.
pub fn recent_documents(handle: &AppHandle) -> Vec<String> {
    handle
        .store(STORE_FILE)
        .ok()
        .and_then(|store| store.get(KEY_RECENT_DOCUMENTS))
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}

pub fn remember_document(handle: &AppHandle, path: &Path, root: &Path) {
    let Ok(store) = handle.store(STORE_FILE) else {
        return;
    };
    let path = path.to_string_lossy().replace('\\', "/");
    let root_str = root.to_string_lossy().replace('\\', "/");
    let mut recent: Vec<String> = store
        .get(KEY_RECENT_DOCUMENTS)
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    let mut roots = store
        .get(KEY_DOCUMENT_ROOTS)
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();

    let already_top = recent.first().map(|s| s.as_str()) == Some(path.as_str());
    let same_root = roots.get(&path).and_then(|v| v.as_str()) == Some(root_str.as_str());
    if already_top && same_root {
        return;
    }

    if !already_top {
        recent.retain(|entry| entry != &path);
        recent.insert(0, path.clone());
        recent.truncate(MAX_RECENT);
        store.set(KEY_RECENT_DOCUMENTS, json!(recent));
    }
    if !same_root {
        roots.insert(path, json!(root_str));
        store.set(KEY_DOCUMENT_ROOTS, json!(roots));
    }
    if let Err(err) = store.save() {
        warn!("Could not remember document: {err}");
    }
}

pub fn document_root(handle: &AppHandle, path: &Path) -> Option<std::path::PathBuf> {
    let key = path.to_string_lossy().replace('\\', "/");
    handle
        .store(STORE_FILE)
        .ok()?
        .get(KEY_DOCUMENT_ROOTS)?
        .get(&key)?
        .as_str()
        .map(std::path::PathBuf::from)
}

pub fn remove_recent_document(handle: &AppHandle, path: &str) {
    let Ok(store) = handle.store(STORE_FILE) else {
        return;
    };
    let mut recent: Vec<String> = store
        .get(KEY_RECENT_DOCUMENTS)
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    let before = recent.len();
    recent.retain(|entry| entry != path);
    if recent.len() == before {
        return;
    }
    store.set(KEY_RECENT_DOCUMENTS, json!(recent));
    if let Err(err) = store.save() {
        warn!("Could not remove recent document: {err}");
    }
}

// ─── Recent workspaces ────────────────────────────────────────────────────────

/// Add `root` to the front of the recent-workspaces list, deduplicating
/// and capping at [`MAX_RECENT`] entries.
pub fn add_recent_workspace(handle: &AppHandle, root: &Path) {
    // The onboarding tutorial drives a disposable scratch workspace under
    // app-data; it must never surface in the user's recent-workspaces list.
    if is_onboarding_workspace(handle, root) {
        return;
    }

    let t = Instant::now();
    let Ok(store) = handle.store(STORE_FILE) else {
        warn!("store: could not open {STORE_FILE}");
        return;
    };

    let path_str = root.to_string_lossy().to_string();

    let mut list: Vec<String> = store
        .get(KEY_RECENT_WORKSPACES)
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();

    // Already at the head of the recent list — skip rewriting `app_data.json`.
    if list.first() == Some(&path_str) {
        return;
    }

    // Remove duplicates of this path.
    list.retain(|p| p != &path_str);

    // Prepend.
    list.insert(0, path_str.clone());

    // Cap at MAX_RECENT.
    list.truncate(MAX_RECENT);

    store.set(KEY_RECENT_WORKSPACES, json!(list));
    let _ = store.save();
    info!(
        "store: added recent workspace ({:.1}ms)",
        t.elapsed().as_secs_f64() * 1000.0
    );
}

/// True when `root` is the onboarding tutorial's scratch workspace
/// (`<app_data>/onboarding`). `Path` equality compares parsed components, so
/// it is insensitive to `/` vs `\` separators.
fn is_onboarding_workspace(handle: &AppHandle, root: &Path) -> bool {
    handle
        .path()
        .app_data_dir()
        .map(|base| base.join("onboarding").as_path() == root)
        .unwrap_or(false)
}

/// Remove a single workspace path from the recent list.
pub fn remove_recent_workspace(handle: &AppHandle, path: &str) {
    let Ok(store) = handle.store(STORE_FILE) else {
        warn!("store: could not open {STORE_FILE}");
        return;
    };

    let mut list: Vec<String> = store
        .get(KEY_RECENT_WORKSPACES)
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();

    list.retain(|p| p != path);

    store.set(KEY_RECENT_WORKSPACES, json!(list));
    let _ = store.save();
    info!("store: removed recent workspace {path:?}");
}

/// Clear the entire recent workspaces list.
pub fn clear_recent_workspaces(handle: &AppHandle) {
    let Ok(store) = handle.store(STORE_FILE) else {
        warn!("store: could not open {STORE_FILE}");
        return;
    };

    store.set(KEY_RECENT_WORKSPACES, json!(Vec::<String>::new()));
    let _ = store.save();
    info!("store: cleared recent workspaces");
}

/// Return the recent workspaces list (newest first).
pub fn get_recent_workspaces(handle: &AppHandle) -> Vec<String> {
    let Ok(store) = handle.store(STORE_FILE) else {
        return vec![];
    };

    store
        .get(KEY_RECENT_WORKSPACES)
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}

// ─── Per-workspace main file ──────────────────────────────────────────────────

/// Persist which `.typ` file is the main file for the workspace at `root`.
pub fn set_workspace_main_file(handle: &AppHandle, root: &Path, main_file: &Path) {
    let t = Instant::now();
    let Ok(store) = handle.store(STORE_FILE) else {
        warn!("store: could not open {STORE_FILE}");
        return;
    };

    let root_key = root.to_string_lossy().to_string();
    let main_val = main_file.to_string_lossy().to_string();

    let mut map: serde_json::Map<String, JsonValue> = store
        .get(KEY_WORKSPACE_MAIN_FILES)
        .and_then(|v| {
            if let JsonValue::Object(m) = v {
                Some(m)
            } else {
                None
            }
        })
        .unwrap_or_default();

    if map.get(&root_key).and_then(|v| v.as_str()) == Some(main_val.as_str()) {
        return;
    }

    map.insert(root_key, json!(main_val));

    store.set(KEY_WORKSPACE_MAIN_FILES, JsonValue::Object(map));
    let _ = store.save();
    info!(
        "store: set workspace main file ({:.1}ms)",
        t.elapsed().as_secs_f64() * 1000.0
    );
}

/// Look up the persisted main file for the workspace rooted at `root`.
pub fn get_workspace_main_file(handle: &AppHandle, root: &Path) -> Option<String> {
    let store = handle.store(STORE_FILE).ok()?;

    let root_key = root.to_string_lossy().to_string();

    let map: serde_json::Map<String, JsonValue> =
        store.get(KEY_WORKSPACE_MAIN_FILES).and_then(|v| {
            if let JsonValue::Object(m) = v {
                Some(m)
            } else {
                None
            }
        })?;

    map.get(&root_key)
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

// ─── Per-workspace open tabs ─────────────────────────────────────────────────

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionTabsFile {
    #[serde(default)]
    tabs: Vec<String>,
    #[serde(default)]
    active_tab_id: Option<String>,
    #[serde(default)]
    unsaved: HashMap<String, String>,
    #[serde(default)]
    cursor: Option<usize>,
}

/// Per-session file path under `<app_data_dir>/sessions/<sha256>.json`.
/// Keeping open tabs and unsaved hot-exit buffers out of monolithic
/// `app_data.json` avoids serializing and IPC-broadcasting every workspace's
/// unsaved text buffers on every tab switch, cursor move, or edit.
fn session_tabs_path(handle: &AppHandle, root: &Path) -> Option<std::path::PathBuf> {
    let dir = handle.path().app_data_dir().ok()?.join("sessions");
    let normalized = root.to_string_lossy().replace('\\', "/");
    let hash = crate::workspace::document::document_id(Path::new(&normalized));
    Some(dir.join(format!("{hash}.json")))
}

/// Legacy session path hash that did not normalize Windows backslashes.
/// Kept only as a read fallback in [`get_workspace_tabs`].
fn legacy_session_tabs_path(handle: &AppHandle, root: &Path) -> Option<std::path::PathBuf> {
    let dir = handle.path().app_data_dir().ok()?.join("sessions");
    let key = root.to_string_lossy();
    let hash = crate::workspace::document::document_id(Path::new(key.as_ref()));
    Some(dir.join(format!("{hash}.json")))
}

/// Persist the list of open tabs, the active tab, any unsaved editor buffers
/// (`relPath -> content`), and the active tab's caret offset for the workspace
/// at `root`. The unsaved map powers hot-exit restore: edits that never reached
/// disk survive a teardown. `cursor` is a UTF-16 code-unit offset (CodeMirror's
/// coordinate space) and is `None` whenever the active tab has no caret — an
/// image or unsupported tab, or no tab at all.
pub fn save_workspace_tabs(
    handle: &AppHandle,
    root: &Path,
    tabs: Vec<String>,
    active_tab_id: Option<String>,
    unsaved: HashMap<String, String>,
    cursor: Option<usize>,
) -> Result<(), String> {
    // Visibility/autosave and a session switch can persist concurrently. Keep
    // writes atomic per session key.
    let _write = TABS_WRITE_LOCK.lock();
    let t = Instant::now();

    if let Some(path) = session_tabs_path(handle, root) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Cannot create session storage dir: {e}"))?;
        }
        let payload = SessionTabsFile {
            tabs,
            active_tab_id,
            unsaved,
            cursor,
        };
        let bytes = serde_json::to_vec(&payload)
            .map_err(|e| format!("Cannot serialize session recovery data: {e}"))?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, &bytes)
            .map_err(|e| format!("Cannot write session recovery data: {e}"))?;
        if let Err(err) = std::fs::rename(&tmp, &path) {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("Cannot save session recovery data: {err}"));
        }
        log::debug!(
            "store: saved workspace tabs ({:.1}ms, {} bytes)",
            t.elapsed().as_secs_f64() * 1000.0,
            bytes.len()
        );
        return Ok(());
    }

    let store = handle
        .store(STORE_FILE)
        .map_err(|e| format!("Cannot open session storage: {e}"))?;

    let root_key = root.to_string_lossy().to_string();

    let mut map: serde_json::Map<String, JsonValue> = store
        .get(KEY_WORKSPACE_OPEN_TABS)
        .and_then(|v| {
            if let JsonValue::Object(m) = v {
                Some(m)
            } else {
                None
            }
        })
        .unwrap_or_default();

    map.insert(
        root_key,
        json!({
            "tabs": tabs,
            "activeTabId": active_tab_id,
            "unsaved": unsaved,
            "cursor": cursor,
        }),
    );

    store.set(KEY_WORKSPACE_OPEN_TABS, JsonValue::Object(map));
    store
        .save()
        .map_err(|e| format!("Cannot save session recovery data: {e}"))?;
    info!(
        "store: saved workspace tabs ({:.1}ms)",
        t.elapsed().as_secs_f64() * 1000.0
    );
    Ok(())
}

/// Look up the persisted open tabs for the workspace rooted at `root`.
/// Reads the fast per-session file first, falling back to legacy entries stored
/// in `app_data.json` so existing users keep their open tabs seamlessly.
pub fn get_workspace_tabs(
    handle: &AppHandle,
    root: &Path,
) -> Option<(
    Vec<String>,
    Option<String>,
    HashMap<String, String>,
    Option<usize>,
)> {
    for path in [
        session_tabs_path(handle, root),
        legacy_session_tabs_path(handle, root),
    ]
    .into_iter()
    .flatten()
    {
        if let Ok(bytes) = std::fs::read(&path) {
            if let Ok(file) = serde_json::from_slice::<SessionTabsFile>(&bytes) {
                return Some((file.tabs, file.active_tab_id, file.unsaved, file.cursor));
            }
        }
    }

    let store = handle.store(STORE_FILE).ok()?;
    let root_key = root.to_string_lossy().to_string();

    let map: serde_json::Map<String, JsonValue> =
        store.get(KEY_WORKSPACE_OPEN_TABS).and_then(|v| {
            if let JsonValue::Object(m) = v {
                Some(m)
            } else {
                None
            }
        })?;

    let entry = map.get(&root_key)?;
    let tabs: Vec<String> = entry
        .get("tabs")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();
    let active_tab_id: Option<String> = entry
        .get("activeTabId")
        .and_then(|v| v.as_str().map(|s| s.to_string()));
    // `unsaved` is absent for stores written before hot-exit landed — default
    // to empty so older state still restores cleanly.
    let unsaved: HashMap<String, String> = entry
        .get("unsaved")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();
    // Absent for stores written before caret restore landed — `None` simply
    // means "open the active tab at the top", the old behaviour.
    let cursor: Option<usize> = entry
        .get("cursor")
        .and_then(|v| v.as_u64())
        .map(|n| n as usize);

    Some((tabs, active_tab_id, unsaved, cursor))
}

// ─── .typwriter folder & thumbnail ───────────────────────────────────────────

pub(super) const TYPWRITER_DIR: &str = ".typwriter";
const THUMBNAIL_FILE: &str = "thumbnail.png";

/// Ensure the `.typwriter` metadata directory exists inside `root`.
pub fn ensure_typwriter_dir(root: &Path) -> Result<(), String> {
    let dir = root.join(TYPWRITER_DIR);
    std::fs::create_dir_all(&dir).map_err(|e| format!("Failed to create .typwriter dir: {e}"))
}

/// Write a thumbnail PNG to `<root>/.typwriter/thumbnail.png`.
pub fn save_thumbnail(root: &Path, png_bytes: &[u8]) -> Result<(), String> {
    let t = Instant::now();
    let dir = root.join(TYPWRITER_DIR);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(THUMBNAIL_FILE);
    std::fs::write(&path, png_bytes).map_err(|e| format!("Failed to write thumbnail: {e}"))?;
    info!(
        "store: saved thumbnail {} bytes ({:.1}ms)",
        png_bytes.len(),
        t.elapsed().as_secs_f64() * 1000.0
    );
    Ok(())
}

/// Read the thumbnail for a workspace (if it exists) and return raw PNG bytes.
pub fn read_thumbnail(root: &Path) -> Option<Vec<u8>> {
    let path = root.join(TYPWRITER_DIR).join(THUMBNAIL_FILE);
    std::fs::read(&path).ok()
}
