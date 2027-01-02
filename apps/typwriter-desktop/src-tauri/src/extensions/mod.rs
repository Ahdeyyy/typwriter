//! Typst-scripted extension manager (discovery, Workspace Trust, enablement,
//! circuit-breaker quarantine, and hook dispatch).

pub mod builtins;
pub mod deck;
pub mod effects;
pub mod github;
pub mod manifest;
pub mod runtime;
pub mod world;

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};

use log::{info, warn};
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as JsonValue};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_store::StoreExt;
use typst_layout::PagedDocument;

use self::builtins::{builtin_extensions, builtin_raw_source};
use self::deck::{extract_deck_snapshot, DeckSnapshot};
use self::effects::{
    validate_editor_effect_with_selection, validate_element_animations,
    validate_presentation_plan, validate_transition_spec, EditorEffectPayload,
    ElementAnimationSpec, PresentationPlan, SlideTransitionSpec, TextEditEffect, ToastEffect,
};
use self::github::{install_from_github as download_and_install_github, ExtensionInstallResult};
use self::manifest::{
    ExtensionCommandDef, ExtensionHooksDef, ExtensionManifest, ExtensionSettingDef,
};
use self::runtime::{invoke_typst_function_with_peers, prewarm_module, RuntimeError};
use self::world::{ExtensionSource, PeerExtension, MAX_EXTENSION_FILE_BYTES};

const STORE_FILE: &str = "app_data.json";
const KEY_EXTENSION_PREFS: &str = "extensions.prefs";

const TIMEOUT_PASSIVE_MS: u64 = 350;
const PASTE_TOTAL_BUDGET_MS: u64 = 1_000;
const DEFAULT_PASTE_PRIORITY: i32 = 50;
const TIMEOUT_COMMAND_MS: u64 = 2_000;
const QUARANTINE_THRESHOLD: u32 = 3;

/// Caps for snapshotting and hashing workspace extensions so an untrusted
/// repository cannot hang workspace open or exhaust memory.
const MAX_SNAPSHOT_FILES: usize = 256;
const MAX_SNAPSHOT_TOTAL_BYTES: usize = 8 * 1024 * 1024;
const MAX_SCAN_DEPTH: usize = 8;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ExtensionScope {
    Builtin,
    User,
    Workspace,
}

fn scope_rank(scope: ExtensionScope) -> u8 {
    match scope {
        ExtensionScope::Builtin => 0,
        ExtensionScope::User => 1,
        ExtensionScope::Workspace => 2,
    }
}

/// Public DTO returned to the frontend for every discovered extension
/// (including folders with invalid `extension.toml` manifests so authors get
/// immediate diagnostics in Settings instead of silent omission).
#[derive(Debug, Clone, Serialize)]
pub struct ExtensionInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub author: String,
    pub scope: ExtensionScope,
    pub valid: bool,
    pub enabled: bool,
    /// Always `true` for `builtin` and `user` extensions; workspace extensions
    /// require explicit user trust at their current SHA-256 content hash.
    pub trusted: bool,
    pub content_hash: Option<String>,
    pub quarantined: bool,
    pub last_error: Option<String>,
    pub permissions: Vec<String>,
    pub uses: Vec<String>,
    pub api_exports: Vec<String>,
    pub requires_renderer: Option<String>,
    pub commands: Vec<ExtensionCommandDef>,
    pub hooks: ExtensionHooksDef,
    /// 0-based position in the `on_paste` pipeline (only set for valid
    /// extensions that declare `hooks.on_paste`). Lower runs first.
    pub paste_rank: Option<usize>,
    pub settings_schema: Vec<ExtensionSettingDef>,
    pub settings_values: HashMap<String, JsonValue>,
    pub dir_path: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExtensionScaffoldResult {
    pub id: String,
    pub dir_path: String,
    pub entry_path: String,
    pub manifest_path: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExtensionSourcePreview {
    pub id: String,
    pub name: String,
    pub manifest: String,
    pub entry_name: String,
    pub entry_source: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct PersistedExtensionPrefs {
    /// Explicit enable/disable overrides keyed by extension id.
    #[serde(default)]
    enabled: HashMap<String, bool>,
    /// Trusted workspace extension hashes keyed by `"<canonical_workspace>::<ext_id>"`.
    #[serde(default)]
    trusted_workspace_hashes: HashMap<String, String>,
    /// Per-extension setting overrides keyed by `ext_id -> (setting_key -> value)`.
    #[serde(default)]
    settings: HashMap<String, HashMap<String, JsonValue>>,
    /// User-defined `on_paste` pipeline execution order (extension IDs, first runs first).
    #[serde(default)]
    paste_order: Vec<String>,
}

struct LoadedExtension {
    manifest: ExtensionManifest,
    scope: ExtensionScope,
    valid: bool,
    source: ExtensionSource,
    dir_path: Option<PathBuf>,
    content_hash: Option<String>,
    workspace_key: Option<String>,
    consecutive_timeouts: u32,
    quarantined: bool,
    last_error: Option<String>,
}

struct CachedDeckSnapshot {
    doc: Weak<PagedDocument>,
    labels: Vec<String>,
    snapshot: Arc<DeckSnapshot>,
}

pub(crate) struct PasteCandidate {
    pub id: String,
    pub name: String,
    pub source: ExtensionSource,
    pub entry: String,
    pub handler: String,
    pub settings: HashMap<String, JsonValue>,
    pub peers: Vec<PeerExtension>,
}

struct ActivePresentationHook {
    id: String,
    source: ExtensionSource,
    entry: String,
    handler: String,
    labels: Vec<String>,
    requires_svg: bool,
    settings: HashMap<String, JsonValue>,
    peers: Vec<PeerExtension>,
}

pub struct ExtensionManager {
    app_handle: AppHandle,
    workspace_root: RwLock<Option<PathBuf>>,
    extensions: RwLock<Vec<LoadedExtension>>,
    prefs: RwLock<PersistedExtensionPrefs>,
    deck_cache: Mutex<Option<CachedDeckSnapshot>>,
}

impl ExtensionManager {
    pub fn new(app_handle: AppHandle) -> Self {
        let prefs = load_prefs(&app_handle);
        let mgr = Self {
            app_handle,
            workspace_root: RwLock::new(None),
            extensions: RwLock::new(Vec::new()),
            prefs: RwLock::new(prefs),
            deck_cache: Mutex::new(None),
        };
        mgr.reload_inner(true);
        mgr
    }

    pub fn user_extensions_dir(&self) -> Result<PathBuf, String> {
        let dir = self
            .app_handle
            .path()
            .app_data_dir()
            .map_err(|e| format!("cannot resolve app data dir: {e}"))?
            .join("extensions");
        Ok(dir)
    }

    /// Reveal or open an extension directory/file in the OS file manager,
    /// restricted to the user extensions directory or the active workspace's
    /// `.typwriter/extensions` directory.
    pub fn reveal_extension_path(&self, raw_path: &str) -> Result<(), String> {
        let user_dir = self.user_extensions_dir()?;
        let _ = std::fs::create_dir_all(&user_dir);
        let canon_user = dunce::canonicalize(&user_dir).unwrap_or(user_dir);

        let canon_ws = self
            .workspace_root
            .read()
            .as_ref()
            .map(|r| r.join(".typwriter").join("extensions"))
            .and_then(|d| dunce::canonicalize(&d).ok());

        let target = PathBuf::from(raw_path);
        let canon_target = dunce::canonicalize(&target)
            .map_err(|e| format!("extension path does not exist ({raw_path}): {e}"))?;

        let allowed = canon_target.starts_with(&canon_user)
            || canon_ws
                .as_ref()
                .is_some_and(|ws| canon_target.starts_with(ws));
        if !allowed {
            return Err("Path is outside allowed extension directories".into());
        }

        if canon_target.is_dir() && (canon_target == canon_user || canon_ws.as_deref() == Some(canon_target.as_path())) {
            tauri_plugin_opener::open_path(&canon_target, None::<&str>).map_err(|e| e.to_string())
        } else {
            tauri_plugin_opener::reveal_item_in_dir(&canon_target).map_err(|e| e.to_string())
        }
    }

    /// Update the active workspace root (pass `None` for standalone or closed
    /// sessions) and rescan only workspace extensions, preserving already-loaded
    /// built-in and user extensions (along with their cached modules and
    /// quarantine state).
    pub fn set_workspace_root(&self, root: Option<PathBuf>) {
        let canon = root.map(|r| dunce::canonicalize(&r).unwrap_or(r));
        *self.workspace_root.write() = canon.clone();

        let ws_exts = match canon {
            Some(ref r) => {
                let ws_dir = r.join(".typwriter").join("extensions");
                if ws_dir.is_dir() {
                    let ws_tag = normalize_workspace_tag(r);
                    scan_directory(&ws_dir, ExtensionScope::Workspace, Some(&ws_tag))
                } else {
                    Vec::new()
                }
            }
            None => Vec::new(),
        };

        {
            let mut exts = self.extensions.write();
            let had_ws = exts.iter().any(|e| e.scope == ExtensionScope::Workspace);
            if !had_ws && ws_exts.is_empty() {
                return;
            }
            if had_ws {
                // Any previous workspace extension may have shadowed a built-in
                // or user extension; reload so shadowed lower-scope extensions
                // are restored even when the new workspace also has extensions.
                drop(exts);
                self.reload_inner(false);
                return;
            }
            let ws_ids: std::collections::HashSet<&str> =
                ws_exts.iter().map(|e| e.manifest.id.as_str()).collect();
            exts.retain(|e| !ws_ids.contains(e.manifest.id.as_str()));
            exts.extend(ws_exts);
            exts.sort_by(|a, b| {
                scope_rank(a.scope)
                    .cmp(&scope_rank(b.scope))
                    .then_with(|| a.manifest.id.cmp(&b.manifest.id))
            });
        }
        let _ = self.app_handle.emit("extensions:changed", ());
    }

    /// Explicit user reload: rescan `builtin`, `user`, and `workspace`
    /// extensions and clear quarantine so the user can retry fixed extensions.
    pub fn reload(&self) {
        self.reload_inner(true);
    }

    fn reload_inner(&self, clear_quarantine: bool) {
        // Preserve quarantine state for builtin/user extensions across
        // automatic workspace switches so a broken user extension doesn't
        // silently un-quarantine every time you open another folder.
        let prev_quarantine: HashMap<(ExtensionScope, String), (u32, bool, Option<String>)> =
            if clear_quarantine {
                HashMap::new()
            } else {
                self.extensions
                    .read()
                    .iter()
                    .filter(|e| e.scope != ExtensionScope::Workspace && e.quarantined)
                    .map(|e| {
                        (
                            (e.scope, e.manifest.id.clone()),
                            (e.consecutive_timeouts, e.quarantined, e.last_error.clone()),
                        )
                    })
                    .collect()
            };

        let mut by_id: HashMap<String, LoadedExtension> = HashMap::new();

        // 1. Built-in Typst extensions.
        for b in builtin_extensions() {
            let id = b.manifest.id.clone();
            by_id.insert(
                id,
                LoadedExtension {
                    manifest: b.manifest,
                    scope: ExtensionScope::Builtin,
                    valid: true,
                    source: b.source,
                    dir_path: None,
                    content_hash: None,
                    workspace_key: None,
                    consecutive_timeouts: 0,
                    quarantined: false,
                    last_error: None,
                },
            );
        }

        // 2. User-installed extensions (`<app_data_dir>/extensions/<id>/`).
        if let Ok(user_dir) = self.user_extensions_dir() {
            for ext in scan_directory(&user_dir, ExtensionScope::User, None) {
                by_id.insert(ext.manifest.id.clone(), ext);
            }
        }

        // 3. Workspace extensions (`<workspace>/.typwriter/extensions/<id>/`).
        if let Some(root) = self.workspace_root.read().clone() {
            let ws_dir = root.join(".typwriter").join("extensions");
            let ws_tag = normalize_workspace_tag(&root);
            for ext in scan_directory(&ws_dir, ExtensionScope::Workspace, Some(&ws_tag)) {
                by_id.insert(ext.manifest.id.clone(), ext);
            }
        }

        let mut loaded: Vec<LoadedExtension> = by_id.into_values().collect();
        if !prev_quarantine.is_empty() {
            for ext in &mut loaded {
                if ext.scope == ExtensionScope::Workspace {
                    continue;
                }
                if let Some((timeouts, quarantined, last_err)) =
                    prev_quarantine.get(&(ext.scope, ext.manifest.id.clone()))
                {
                    ext.consecutive_timeouts = *timeouts;
                    ext.quarantined = *quarantined;
                    if ext.last_error.is_none() {
                        ext.last_error = last_err.clone();
                    }
                }
            }
        }

        // Sort deterministically by scope rank (Builtin < User < Workspace) then
        // id so `exts.iter().rev()` ALWAYS prefers `Workspace > User > Builtin`
        // even when a higher scope overrides a built-in extension's `id`.
        loaded.sort_by(|a, b| {
            scope_rank(a.scope)
                .cmp(&scope_rank(b.scope))
                .then_with(|| a.manifest.id.cmp(&b.manifest.id))
        });

        info!("extensions: loaded {} extension(s)", loaded.len());
        *self.extensions.write() = loaded;
        self.prewarm_paste_hooks();
        let _ = self.app_handle.emit("extensions:changed", ());
    }

    /// Pre-evaluate active `on_paste` extension modules in the background so
    /// the first paste never pays cold-start Typst eval cost.
    fn prewarm_paste_hooks(&self) {
        let targets: Vec<(ExtensionSource, String, Vec<PeerExtension>)> = {
            let prefs = self.prefs.read();
            let exts = self.extensions.read();
            exts.iter()
                .filter(|e| {
                    is_active(e, &prefs)
                        && e.manifest.hooks.on_paste.is_some()
                        && e.manifest.has_permission("paste.transform")
                        && e.manifest.has_permission("editor.edit")
                })
                .map(|e| {
                    (
                        e.source.clone(),
                        e.manifest.entry.clone(),
                        resolve_peers_for(e, &exts, &prefs),
                    )
                })
                .collect()
        };
        for (source, entry, peers) in targets {
            prewarm_module(source, entry, peers);
        }
    }

    pub fn list(&self) -> Vec<ExtensionInfo> {
        let prefs = self.prefs.read();
        let exts = self.extensions.read();
        let paste_ranks = compute_paste_ranks(&exts, &prefs.paste_order);
        exts.iter()
            .map(|e| {
                let enabled = is_enabled(e, &prefs);
                let trusted = is_trusted(e, &prefs);
                let settings_values = e
                    .manifest
                    .resolve_settings(prefs.settings.get(&e.manifest.id));
                ExtensionInfo {
                    id: e.manifest.id.clone(),
                    name: e.manifest.name.clone(),
                    version: e.manifest.version.clone(),
                    description: e.manifest.description.clone(),
                    author: e.manifest.author.clone(),
                    scope: e.scope,
                    valid: e.valid,
                    enabled,
                    trusted,
                    content_hash: e.content_hash.clone(),
                    quarantined: e.quarantined,
                    last_error: e.last_error.clone(),
                    permissions: e.manifest.permissions.clone(),
                    uses: e.manifest.uses.clone(),
                    api_exports: e.manifest.api.exports.clone(),
                    requires_renderer: e.manifest.requires_renderer.clone(),
                    commands: e.manifest.commands.clone(),
                    hooks: e.manifest.hooks.clone(),
                    paste_rank: paste_ranks.get(&e.manifest.id).copied(),
                    settings_schema: e.manifest.settings.clone(),
                    settings_values,
                    dir_path: e.dir_path.as_ref().map(|p| p.to_string_lossy().into_owned()),
                }
            })
            .collect()
    }

    /// Persist a custom `on_paste` pipeline order (pass an empty list to reset
    /// to each extension's default `paste_priority`).
    pub fn set_paste_order(&self, order: Vec<String>) -> Result<(), String> {
        let mut seen = HashSet::new();
        let deduped: Vec<String> = order
            .into_iter()
            .filter(|id| !id.is_empty() && seen.insert(id.clone()))
            .collect();
        {
            let mut prefs = self.prefs.write();
            prefs.paste_order = deduped;
            save_prefs(&self.app_handle, &prefs);
        }
        let _ = self.app_handle.emit("extensions:changed", ());
        Ok(())
    }

    pub fn set_setting(&self, id: &str, key: &str, value: JsonValue) -> Result<(), String> {
        let validated = {
            let exts = self.extensions.read();
            let ext = exts
                .iter()
                .find(|e| e.manifest.id == id && e.valid)
                .ok_or_else(|| format!("extension {id:?} not found"))?;
            ext.manifest.validate_setting(key, &value)?
        };
        {
            let mut prefs = self.prefs.write();
            prefs
                .settings
                .entry(id.to_string())
                .or_default()
                .insert(key.to_string(), validated);
            save_prefs(&self.app_handle, &prefs);
        }
        let _ = self.app_handle.emit("extensions:changed", ());
        Ok(())
    }

    pub fn reset_settings(&self, id: &str) -> Result<(), String> {
        {
            let exts = self.extensions.read();
            if !exts.iter().any(|e| e.manifest.id == id && e.valid) {
                return Err(format!("extension {id:?} not found"));
            }
        }
        {
            let mut prefs = self.prefs.write();
            prefs.settings.remove(id);
            save_prefs(&self.app_handle, &prefs);
        }
        let _ = self.app_handle.emit("extensions:changed", ());
        Ok(())
    }

    /// Create a ready-to-edit starter extension in the user or active workspace
    /// extensions folder and reload extensions immediately.
    pub fn create_scaffold(
        &self,
        id: &str,
        name: &str,
        template: &str,
        scope: &str,
    ) -> Result<ExtensionScaffoldResult, String> {
        let trimmed_id = id.trim();
        let trimmed_name = name.trim();
        if trimmed_name.is_empty() {
            return Err("extension name cannot be empty".into());
        }
        let (manifest_toml, main_typ) = build_scaffold_files(trimmed_id, trimmed_name, template)?;
        // Validate the generated manifest before touching disk.
        ExtensionManifest::parse_str(&manifest_toml).map_err(|e| e.to_string())?;

        let base_dir = match scope {
            "workspace" => {
                let root = self
                    .workspace_root
                    .read()
                    .clone()
                    .ok_or_else(|| "no workspace is open".to_string())?;
                root.join(".typwriter").join("extensions")
            }
            _ => self.user_extensions_dir()?,
        };
        let ext_dir = base_dir.join(trimmed_id);
        if ext_dir.exists() {
            return Err(format!(
                "extension folder {trimmed_id:?} already exists at {}",
                ext_dir.display()
            ));
        }
        std::fs::create_dir_all(&ext_dir)
            .map_err(|e| format!("failed to create extension folder: {e}"))?;
        let manifest_path = ext_dir.join("extension.toml");
        let entry_path = ext_dir.join("main.typ");
        std::fs::write(&manifest_path, manifest_toml)
            .map_err(|e| format!("failed to write extension.toml: {e}"))?;
        std::fs::write(&entry_path, main_typ)
            .map_err(|e| format!("failed to write main.typ: {e}"))?;

        self.reload();

        Ok(ExtensionScaffoldResult {
            id: trimmed_id.to_string(),
            dir_path: ext_dir.to_string_lossy().into_owned(),
            entry_path: entry_path.to_string_lossy().into_owned(),
            manifest_path: manifest_path.to_string_lossy().into_owned(),
        })
    }

    /// Download, validate, and install an extension from a GitHub URL into the
    /// user (global) or active workspace extensions directory, then reload.
    pub fn install_from_github(
        &self,
        url: &str,
        scope: &str,
        replace: bool,
    ) -> Result<ExtensionInstallResult, String> {
        let normalized_scope = if scope == "workspace" {
            "workspace"
        } else {
            "user"
        };
        let base_dir = match normalized_scope {
            "workspace" => {
                let root = self
                    .workspace_root
                    .read()
                    .clone()
                    .ok_or_else(|| "no workspace is open".to_string())?;
                root.join(".typwriter").join("extensions")
            }
            _ => self.user_extensions_dir()?,
        };
        let result = download_and_install_github(url, &base_dir, normalized_scope, replace)?;
        self.reload();
        Ok(result)
    }

    /// Copy a built-in extension into `<app_data_dir>/extensions/<id>/` so the
    /// user (or an AI agent) can inspect, edit, and override it directly.
    pub fn fork_builtin(&self, id: &str) -> Result<ExtensionScaffoldResult, String> {
        let (manifest_toml, entry_name, entry_src) = builtin_raw_source(id)
            .ok_or_else(|| format!("built-in extension {id:?} not found"))?;
        let base_dir = self.user_extensions_dir()?;
        let ext_dir = base_dir.join(id);
        if ext_dir.exists() {
            return Err(format!(
                "user override for {id:?} already exists at {}",
                ext_dir.display()
            ));
        }
        std::fs::create_dir_all(&ext_dir)
            .map_err(|e| format!("failed to create extension folder: {e}"))?;
        let manifest_path = ext_dir.join("extension.toml");
        let entry_path = ext_dir.join(entry_name);
        std::fs::write(&manifest_path, manifest_toml)
            .map_err(|e| format!("failed to write extension.toml: {e}"))?;
        std::fs::write(&entry_path, entry_src)
            .map_err(|e| format!("failed to write {entry_name}: {e}"))?;

        self.reload();

        Ok(ExtensionScaffoldResult {
            id: id.to_string(),
            dir_path: ext_dir.to_string_lossy().into_owned(),
            entry_path: entry_path.to_string_lossy().into_owned(),
            manifest_path: manifest_path.to_string_lossy().into_owned(),
        })
    }

    /// Return the raw `extension.toml` and entry Typst source for any extension
    /// (built-in, user, or workspace) so Settings can inspect or copy it.
    pub fn get_source(&self, id: &str) -> Result<ExtensionSourcePreview, String> {
        if let Some((manifest, entry_name, entry_source)) = builtin_raw_source(id) {
            let exts = self.extensions.read();
            let is_builtin_active = exts
                .iter()
                .find(|e| e.manifest.id == id)
                .is_none_or(|e| e.scope == ExtensionScope::Builtin);
            if is_builtin_active {
                let name = exts
                    .iter()
                    .find(|e| e.manifest.id == id)
                    .map(|e| e.manifest.name.clone())
                    .unwrap_or_else(|| id.to_string());
                return Ok(ExtensionSourcePreview {
                    id: id.to_string(),
                    name,
                    manifest: manifest.trim().to_string(),
                    entry_name: entry_name.to_string(),
                    entry_source: entry_source.to_string(),
                });
            }
        }
        let (name, dir_path, entry_name) = {
            let exts = self.extensions.read();
            let ext = exts
                .iter()
                .find(|e| e.manifest.id == id)
                .ok_or_else(|| format!("extension {id:?} not found"))?;
            let dir = ext
                .dir_path
                .clone()
                .ok_or_else(|| "extension has no directory on disk".to_string())?;
            (ext.manifest.name.clone(), dir, ext.manifest.entry.clone())
        };
        let manifest = std::fs::read_to_string(dir_path.join("extension.toml"))
            .map_err(|e| format!("failed to read extension.toml: {e}"))?;
        let entry_source = std::fs::read_to_string(dir_path.join(&entry_name))
            .unwrap_or_else(|e| format!("// Could not read {entry_name}: {e}"));
        Ok(ExtensionSourcePreview {
            id: id.to_string(),
            name,
            manifest,
            entry_name,
            entry_source,
        })
    }

    pub fn set_enabled(&self, id: &str, enabled: bool) -> Result<(), String> {
        {
            let exts = self.extensions.read();
            if !exts.iter().any(|e| e.manifest.id == id) {
                return Err(format!("extension {id:?} not found"));
            }
        }
        {
            let mut prefs = self.prefs.write();
            prefs.enabled.insert(id.to_string(), enabled);
            save_prefs(&self.app_handle, &prefs);
        }
        // Re-enabling an extension clears quarantine so the user can retry.
        if enabled {
            let mut exts = self.extensions.write();
            if let Some(ext) = exts.iter_mut().find(|e| e.manifest.id == id) {
                ext.quarantined = false;
                ext.consecutive_timeouts = 0;
                ext.last_error = None;
            }
            drop(exts);
            self.prewarm_paste_hooks();
        }
        let _ = self.app_handle.emit("extensions:changed", ());
        Ok(())
    }

    /// Re-verify the workspace extension's directory on disk against
    /// `expected_hash`, snapshot its verified bytes into memory (eliminating
    /// any post-trust TOCTOU disk mutation), and persist trust.
    pub fn trust_workspace_extension(&self, id: &str, expected_hash: &str) -> Result<(), String> {
        let (dir_path, key) = {
            let exts = self.extensions.read();
            let ext = exts
                .iter()
                .find(|e| e.manifest.id == id && e.scope == ExtensionScope::Workspace)
                .ok_or_else(|| format!("workspace extension {id:?} not found"))?;
            let dir = ext
                .dir_path
                .clone()
                .ok_or_else(|| "missing workspace extension directory".to_string())?;
            let key = ext
                .workspace_key
                .clone()
                .ok_or_else(|| "missing workspace trust key".to_string())?;
            (dir, key)
        };

        let (fresh_hash, snapshot) = snapshot_and_hash_dir(&dir_path)?;
        if fresh_hash != expected_hash {
            return Err("extension files changed since inspection; reload and review again".into());
        }

        {
            let mut exts = self.extensions.write();
            if let Some(ext) = exts
                .iter_mut()
                .find(|e| e.manifest.id == id && e.scope == ExtensionScope::Workspace)
            {
                ext.content_hash = Some(fresh_hash.clone());
                ext.source = ExtensionSource::from_bytes(snapshot);
                ext.last_error = None;
            }
        }
        {
            let mut prefs = self.prefs.write();
            prefs.trusted_workspace_hashes.insert(key, fresh_hash);
            save_prefs(&self.app_handle, &prefs);
        }
        let _ = self.app_handle.emit("extensions:changed", ());
        Ok(())
    }

    /// Invoke a declared command handler on `ext_id`.
    pub fn run_command(
        &self,
        ext_id: &str,
        command_id: &str,
        mut ctx: JsonValue,
    ) -> Result<EditorEffectPayload, String> {
        let (source, entry, handler, can_edit, settings_map, peers) = {
            let prefs = self.prefs.read();
            let exts = self.extensions.read();
            let ext = exts
                .iter()
                .find(|e| e.manifest.id == ext_id)
                .ok_or_else(|| format!("extension {ext_id:?} not found"))?;
            if !is_active(ext, &prefs) {
                return Err(format!(
                    "extension {ext_id:?} is disabled, untrusted, or quarantined"
                ));
            }
            let cmd = ext
                .manifest
                .commands
                .iter()
                .find(|c| c.id == command_id)
                .ok_or_else(|| format!("command {command_id:?} not found in {ext_id:?}"))?;
            let peers = resolve_peers_for(ext, &exts, &prefs);
            (
                ext.source.clone(),
                ext.manifest.entry.clone(),
                cmd.handler.clone(),
                ext.manifest.has_permission("editor.edit"),
                ext.manifest
                    .resolve_settings(prefs.settings.get(&ext.manifest.id)),
                peers,
            )
        };

        let sel_range = extract_selection_range(&ctx);
        inject_settings(&mut ctx, &settings_map);

        let raw = self.call_with_accounting(
            ext_id,
            source,
            entry,
            handler,
            vec![ctx],
            peers,
            TIMEOUT_COMMAND_MS,
        )?;
        let mut eff = validate_editor_effect_with_selection(&raw, sel_range)?;
        if !can_edit && !eff.edits.is_empty() {
            eff.edits.clear();
            return Err(format!(
                "extension {ext_id:?} returned edits without `editor.edit` permission"
            ));
        }
        Ok(eff)
    }

    /// Run active `on_paste` hooks as a composable pipeline (in user-configured
    /// `paste_order`, falling back to `hooks.paste_priority`). Each stage
    /// receives the previous stage's transformed `paste_text` and a
    /// `transformed_by` list, unless an earlier hook sets `stop: true`.
    pub fn run_paste(&self, ctx: JsonValue) -> Result<EditorEffectPayload, String> {
        let candidates: Vec<PasteCandidate> = {
            let prefs = self.prefs.read();
            let exts = self.extensions.read();
            let mut active: Vec<&LoadedExtension> = exts
                .iter()
                .filter(|e| {
                    is_active(e, &prefs)
                        && e.manifest.hooks.on_paste.is_some()
                        && e.manifest.has_permission("paste.transform")
                        && e.manifest.has_permission("editor.edit")
                })
                .collect();
            sort_paste_extensions(&mut active, &prefs.paste_order);
            active
                .into_iter()
                .filter_map(|e| {
                    let handler = e.manifest.hooks.on_paste.clone()?;
                    Some(PasteCandidate {
                        id: e.manifest.id.clone(),
                        name: e.manifest.name.clone(),
                        source: e.source.clone(),
                        entry: e.manifest.entry.clone(),
                        handler,
                        settings: e
                            .manifest
                            .resolve_settings(prefs.settings.get(&e.manifest.id)),
                        peers: resolve_peers_for(e, &exts, &prefs),
                    })
                })
                .collect()
        };

        Ok(run_paste_pipeline(
            candidates,
            ctx,
            PASTE_TOTAL_BUDGET_MS,
            TIMEOUT_PASSIVE_MS,
            |cand, arg, timeout_ms| {
                self.call_with_accounting(
                    &cand.id,
                    cand.source.clone(),
                    cand.entry.clone(),
                    cand.handler.clone(),
                    vec![arg],
                    cand.peers.clone(),
                    timeout_ms,
                )
            },
            |ext_id, err| self.record_error(ext_id, err, false),
        ))
    }

    /// Return a cached `DeckSnapshot` for `doc` + `allowed_labels`, extracting
    /// it only once per compiled document revision so slide transitions and
    /// step animations never re-walk the entire document frame tree.
    fn deck_snapshot(&self, doc: &Arc<PagedDocument>, labels: &[String]) -> Arc<DeckSnapshot> {
        {
            let guard = self.deck_cache.lock();
            if let Some(cached) = guard.as_ref() {
                if cached.labels == labels
                    && cached
                        .doc
                        .upgrade()
                        .is_some_and(|cached_doc| Arc::ptr_eq(&cached_doc, doc))
                {
                    return Arc::clone(&cached.snapshot);
                }
            }
        }
        let snapshot = Arc::new(extract_deck_snapshot(doc, labels));
        *self.deck_cache.lock() = Some(CachedDeckSnapshot {
            doc: Arc::downgrade(doc),
            labels: labels.to_vec(),
            snapshot: Arc::clone(&snapshot),
        });
        snapshot
    }

    /// Compute the presentation plan (speaker notes, step counts, SVG hint) for `doc`.
    pub fn presentation_plan(&self, doc: &Arc<PagedDocument>) -> Result<PresentationPlan, String> {
        let Some(hook) = self.active_presentation_ext(|h| h.slide_plan.as_deref()) else {
            return Ok(PresentationPlan::default());
        };
        let deck = self.deck_snapshot(doc, &hook.labels);
        let mut deck_json = serde_json::to_value(deck.as_ref()).map_err(|e| e.to_string())?;
        inject_settings(&mut deck_json, &hook.settings);
        let raw = self.call_with_accounting(
            &hook.id,
            hook.source,
            hook.entry,
            hook.handler,
            vec![deck_json],
            hook.peers,
            TIMEOUT_COMMAND_MS,
        )?;
        validate_presentation_plan(&raw, hook.id, hook.requires_svg, doc.pages().len())
    }

    /// Compute a validated WAAPI slide transition between `from_page` and `to_page`.
    pub fn presentation_transition(
        &self,
        doc: &Arc<PagedDocument>,
        from_page: usize,
        to_page: usize,
        direction: &str,
    ) -> Result<Option<SlideTransitionSpec>, String> {
        let Some(hook) = self.active_presentation_ext(|h| h.transition.as_deref()) else {
            return Ok(None);
        };
        let deck = self.deck_snapshot(doc, &hook.labels);
        let Some(from_slide) = deck.slides.get(from_page) else {
            return Ok(None);
        };
        let Some(to_slide) = deck.slides.get(to_page) else {
            return Ok(None);
        };
        let mut req = json!({
            "from_slide": from_slide,
            "to_slide": to_slide,
            "direction": direction,
            "total_pages": deck.total_pages,
            "deck_metadata": deck.slides.first().map(|s| &s.metadata),
        });
        inject_settings(&mut req, &hook.settings);
        let raw = self.call_with_accounting(
            &hook.id,
            hook.source,
            hook.entry,
            hook.handler,
            vec![req],
            hook.peers,
            TIMEOUT_PASSIVE_MS,
        )?;
        validate_transition_spec(&raw)
    }

    /// Compute validated WAAPI element animations for `step` on `page`.
    pub fn presentation_animate_elements(
        &self,
        doc: &Arc<PagedDocument>,
        page: usize,
        step: usize,
    ) -> Result<Vec<ElementAnimationSpec>, String> {
        let Some(hook) = self.active_presentation_ext(|h| h.animate_element.as_deref()) else {
            return Ok(Vec::new());
        };
        let deck = self.deck_snapshot(doc, &hook.labels);
        let Some(slide) = deck.slides.get(page) else {
            return Ok(Vec::new());
        };
        let mut req = json!({
            "slide": slide,
            "step": step,
            "deck_metadata": deck.slides.first().map(|s| &s.metadata),
        });
        inject_settings(&mut req, &hook.settings);
        let raw = self.call_with_accounting(
            &hook.id,
            hook.source,
            hook.entry,
            hook.handler,
            vec![req],
            hook.peers,
            TIMEOUT_PASSIVE_MS,
        )?;
        validate_element_animations(&raw)
    }

    /// Pick the single highest-priority active presentation extension
    /// (`Workspace > User > Builtin`) and return its requested hook if declared.
    /// Picking one coherent extension avoids mixing `slide_plan` from one
    /// extension with `transition` / `animate_element` from another.
    fn active_presentation_ext(
        &self,
        pick_hook: impl Fn(&ExtensionHooksDef) -> Option<&str>,
    ) -> Option<ActivePresentationHook> {
        let prefs = self.prefs.read();
        let exts = self.extensions.read();
        let ext = exts.iter().rev().find(|e| {
            is_active(e, &prefs)
                && e.manifest.has_permission("presentation.animate")
                && (e.manifest.hooks.slide_plan.is_some()
                    || e.manifest.hooks.transition.is_some()
                    || e.manifest.hooks.animate_element.is_some())
        })?;
        let handler = pick_hook(&ext.manifest.hooks)?.to_string();
        let requires_svg = ext.manifest.requires_renderer.as_deref() == Some("svg")
            && ext.manifest.has_permission("preview.svg");
        let settings = ext
            .manifest
            .resolve_settings(prefs.settings.get(&ext.manifest.id));
        let peers = resolve_peers_for(ext, &exts, &prefs);
        Some(ActivePresentationHook {
            id: ext.manifest.id.clone(),
            source: ext.source.clone(),
            entry: ext.manifest.entry.clone(),
            handler,
            labels: ext.manifest.presentation.metadata_labels.clone(),
            requires_svg,
            settings,
            peers,
        })
    }

    fn call_with_accounting(
        &self,
        ext_id: &str,
        source: ExtensionSource,
        entry: String,
        handler: String,
        args: Vec<JsonValue>,
        peers: Vec<PeerExtension>,
        timeout_ms: u64,
    ) -> Result<JsonValue, String> {
        match invoke_typst_function_with_peers(source, entry, handler, args, peers, timeout_ms) {
            Ok(val) => {
                // Fast-path: skip acquiring the write lock when there is no
                // timeout or error state to clear (the common case).
                let needs_reset = self.extensions.read().iter().any(|e| {
                    e.manifest.id == ext_id
                        && (e.consecutive_timeouts > 0 || e.last_error.is_some())
                });
                if needs_reset {
                    let mut exts = self.extensions.write();
                    if let Some(ext) = exts.iter_mut().find(|e| e.manifest.id == ext_id) {
                        ext.consecutive_timeouts = 0;
                        ext.last_error = None;
                    }
                }
                Ok(val)
            }
            Err(err) => {
                let is_timeout = matches!(err, RuntimeError::Timeout(_));
                let msg = err.to_string();
                self.record_error(ext_id, msg.clone(), is_timeout);
                Err(msg)
            }
        }
    }

    fn record_error(&self, ext_id: &str, message: String, is_timeout: bool) {
        let mut changed = false;
        {
            let mut exts = self.extensions.write();
            if let Some(ext) = exts.iter_mut().find(|e| e.manifest.id == ext_id) {
                ext.last_error = Some(message.clone());
                if is_timeout {
                    ext.consecutive_timeouts += 1;
                    if ext.consecutive_timeouts >= QUARANTINE_THRESHOLD {
                        ext.quarantined = true;
                        warn!("extensions: quarantined {ext_id:?} after repeated timeouts");
                    }
                }
                changed = true;
            }
        }
        if changed {
            let _ = self.app_handle.emit("extensions:changed", ());
        }
    }
}

/// Normalize an already-canonicalized workspace root path into a stable trust key tag.
fn normalize_workspace_tag(canon_root: &Path) -> String {
    let s = canon_root.to_string_lossy().replace('\\', "/");
    #[cfg(windows)]
    {
        s.to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        s
    }
}

fn is_trusted(ext: &LoadedExtension, prefs: &PersistedExtensionPrefs) -> bool {
    match ext.scope {
        ExtensionScope::Builtin | ExtensionScope::User => true,
        ExtensionScope::Workspace => {
            let Some(key) = &ext.workspace_key else {
                return false;
            };
            let Some(hash) = &ext.content_hash else {
                return false;
            };
            prefs.trusted_workspace_hashes.get(key) == Some(hash)
        }
    }
}

/// Built-in extensions start disabled so upgrading users opt in explicitly;
/// user-installed and workspace extensions default to enabled (workspace
/// extensions remain gated on explicit Trust).
fn default_enabled(scope: ExtensionScope) -> bool {
    scope != ExtensionScope::Builtin
}

fn is_enabled(ext: &LoadedExtension, prefs: &PersistedExtensionPrefs) -> bool {
    ext.valid
        && prefs
            .enabled
            .get(&ext.manifest.id)
            .copied()
            .unwrap_or_else(|| default_enabled(ext.scope))
}

pub(crate) fn run_paste_pipeline(
    candidates: Vec<PasteCandidate>,
    ctx: JsonValue,
    total_budget_ms: u64,
    per_stage_timeout_ms: u64,
    mut call_stage: impl FnMut(&PasteCandidate, JsonValue, u64) -> Result<JsonValue, String>,
    mut on_validation_error: impl FnMut(&str, String),
) -> EditorEffectPayload {
    if candidates.is_empty() {
        return EditorEffectPayload::default();
    }

    let sel_range = extract_selection_range(&ctx);
    let original_paste = ctx
        .get("paste_text")
        .and_then(JsonValue::as_str)
        .unwrap_or("")
        .to_string();
    let mut current_paste = original_paste;
    let mut transformed_by: Vec<String> = Vec::new();
    let mut transformed_names: Vec<String> = Vec::new();
    let mut last_toast: Option<ToastEffect> = None;
    let mut last_cursor: Option<usize> = None;
    let mut changed = false;

    let started = std::time::Instant::now();
    for cand in candidates {
        let remaining = total_budget_ms.saturating_sub(started.elapsed().as_millis() as u64);
        if remaining < 25 {
            break;
        }
        let mut arg = ctx.clone();
        if let Some(obj) = arg.as_object_mut() {
            obj.insert(
                "paste_text".to_string(),
                JsonValue::String(current_paste.clone()),
            );
            obj.insert(
                "transformed_by".to_string(),
                JsonValue::Array(
                    transformed_by
                        .iter()
                        .cloned()
                        .map(JsonValue::String)
                        .collect(),
                ),
            );
        }
        inject_settings(&mut arg, &cand.settings);
        match call_stage(&cand, arg, per_stage_timeout_ms.min(remaining)) {
            Ok(raw) => match validate_editor_effect_with_selection(&raw, sel_range) {
                Ok(eff) if eff.handled && !eff.edits.is_empty() => {
                    let is_single_selection_replace = eff.edits.len() == 1
                        && sel_range.is_some_and(|(from, to)| {
                            eff.edits[0].from == from && eff.edits[0].to == to
                        });
                    if is_single_selection_replace {
                        let next_text = eff.edits[0].insert.clone();
                        if next_text != current_paste {
                            current_paste = next_text;
                            changed = true;
                            transformed_by.push(cand.id);
                            transformed_names.push(cand.name);
                            if eff.toast.is_some() {
                                last_toast = eff.toast;
                            }
                            last_cursor = eff.cursor;
                        }
                        if eff.stop {
                            break;
                        }
                    } else if !changed {
                        return eff;
                    } else {
                        break;
                    }
                }
                Ok(eff) => {
                    if eff.handled && eff.toast.is_some() {
                        last_toast = eff.toast;
                    }
                    if eff.stop {
                        break;
                    }
                }
                Err(err) => {
                    on_validation_error(&cand.id, err);
                }
            },
            Err(_) => continue,
        }
    }

    if !changed {
        return EditorEffectPayload {
            toast: last_toast,
            ..EditorEffectPayload::default()
        };
    }

    let (from, to) = sel_range.unwrap_or((0, 0));
    let toast = if transformed_names.len() >= 2 {
        Some(ToastEffect {
            level: "info".into(),
            message: format!("Transformed paste ({})", transformed_names.join(" → ")),
        })
    } else {
        last_toast
    };

    EditorEffectPayload {
        edits: vec![TextEditEffect {
            from,
            to,
            insert: current_paste,
        }],
        cursor: if transformed_names.len() == 1 {
            last_cursor
        } else {
            None
        },
        toast,
        handled: true,
        stop: false,
    }
}

fn is_active(ext: &LoadedExtension, prefs: &PersistedExtensionPrefs) -> bool {
    is_enabled(ext, prefs) && is_trusted(ext, prefs) && !ext.quarantined
}

fn sort_paste_extensions(items: &mut [&LoadedExtension], paste_order: &[String]) {
    let custom_pos: HashMap<&str, usize> = paste_order
        .iter()
        .enumerate()
        .map(|(idx, id)| (id.as_str(), idx))
        .collect();
    items.sort_by(|a, b| {
        let pa = custom_pos.get(a.manifest.id.as_str()).copied();
        let pb = custom_pos.get(b.manifest.id.as_str()).copied();
        match (pa, pb) {
            (Some(ia), Some(ib)) => ia.cmp(&ib),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => {
                let prio_a = a.manifest.hooks.paste_priority.unwrap_or(DEFAULT_PASTE_PRIORITY);
                let prio_b = b.manifest.hooks.paste_priority.unwrap_or(DEFAULT_PASTE_PRIORITY);
                prio_a
                    .cmp(&prio_b)
                    .then_with(|| scope_rank(b.scope).cmp(&scope_rank(a.scope)))
                    .then_with(|| a.manifest.id.cmp(&b.manifest.id))
            }
        }
    });
}

fn compute_paste_ranks(
    exts: &[LoadedExtension],
    paste_order: &[String],
) -> HashMap<String, usize> {
    let mut paste_exts: Vec<&LoadedExtension> = exts
        .iter()
        .filter(|e| {
            e.valid
                && e.manifest.hooks.on_paste.is_some()
                && e.manifest.has_permission("paste.transform")
                && e.manifest.has_permission("editor.edit")
        })
        .collect();
    sort_paste_extensions(&mut paste_exts, paste_order);
    paste_exts
        .into_iter()
        .enumerate()
        .map(|(idx, e)| (e.manifest.id.clone(), idx))
        .collect()
}

fn has_dependency_cycle(start_id: &str, next_id: &str, exts: &[LoadedExtension]) -> bool {
    let mut visited = HashSet::new();
    let mut stack = vec![next_id];
    while let Some(cur) = stack.pop() {
        if cur == start_id {
            return true;
        }
        if !visited.insert(cur) {
            continue;
        }
        if let Some(ext) = exts.iter().find(|e| e.manifest.id == cur) {
            for dep in &ext.manifest.uses {
                stack.push(dep.as_str());
            }
        }
    }
    false
}

/// Resolve every peer extension declared in `ext.manifest.uses` (and their
/// transitive `uses` dependencies, with cycle detection). Active, trusted
/// peers that explicitly opt in via `[api].exports` are mounted with
/// `available = true` and their resolved settings; disabled, untrusted,
/// quarantined, cyclic, or missing peers resolve to an `available = false` stub.
fn resolve_peers_for(
    ext: &LoadedExtension,
    exts: &[LoadedExtension],
    prefs: &PersistedExtensionPrefs,
) -> Vec<PeerExtension> {
    if ext.manifest.uses.is_empty() {
        return Vec::new();
    }
    let mut peers = Vec::with_capacity(ext.manifest.uses.len());
    let mut seen: HashSet<String> = HashSet::new();
    seen.insert(ext.manifest.id.clone());
    let mut queue: std::collections::VecDeque<(String, String)> = ext
        .manifest
        .uses
        .iter()
        .map(|dep| (ext.manifest.id.clone(), dep.clone()))
        .collect();

    while let Some((requester_id, peer_id)) = queue.pop_front() {
        if !seen.insert(peer_id.clone()) {
            continue;
        }
        let Some(peer) = exts.iter().find(|e| e.manifest.id == peer_id) else {
            peers.push(PeerExtension::unavailable(&peer_id));
            continue;
        };
        if !is_active(peer, prefs)
            || peer.manifest.api.exports.is_empty()
            || has_dependency_cycle(&requester_id, &peer_id, exts)
        {
            peers.push(PeerExtension::unavailable(&peer_id));
            continue;
        }
        for transitive in &peer.manifest.uses {
            if !seen.contains(transitive.as_str()) {
                queue.push_back((peer.manifest.id.clone(), transitive.clone()));
            }
        }
        let settings = peer
            .manifest
            .resolve_settings(prefs.settings.get(&peer.manifest.id));
        let mut h = DefaultHasher::new();
        peer.manifest.id.hash(&mut h);
        peer.scope.hash(&mut h);
        peer.manifest.entry.hash(&mut h);
        peer.manifest.api.exports.hash(&mut h);
        peer.content_hash.hash(&mut h);
        peer.dir_path.hash(&mut h);
        let mut keys: Vec<&String> = settings.keys().collect();
        keys.sort();
        for k in keys {
            k.hash(&mut h);
            settings[k].to_string().hash(&mut h);
        }
        peers.push(PeerExtension {
            id: peer.manifest.id.clone(),
            available: true,
            entry: peer.manifest.entry.clone(),
            exports: peer.manifest.api.exports.clone(),
            settings,
            source: Some(peer.source.clone()),
            fingerprint: h.finish(),
        });
    }
    peers
}

fn inject_settings(target: &mut JsonValue, settings: &HashMap<String, JsonValue>) {
    if let Some(obj) = target.as_object_mut() {
        let map: serde_json::Map<String, JsonValue> = settings
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        obj.insert("settings".to_string(), JsonValue::Object(map));
    }
}

fn extract_selection_range(ctx: &JsonValue) -> Option<(usize, usize)> {
    let sel = ctx.get("selection")?.as_object()?;
    let from = usize::try_from(sel.get("from")?.as_u64()?).ok()?;
    let to = usize::try_from(sel.get("to")?.as_u64()?).ok()?;
    Some((from, to.max(from)))
}

fn invalid_manifest_stub(ext_dir: &Path, scope: ExtensionScope, error: String) -> LoadedExtension {
    let folder = ext_dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("unknown");
    LoadedExtension {
        manifest: ExtensionManifest {
            id: format!("invalid:{folder}"),
            name: folder.to_string(),
            version: "0.0.0".to_string(),
            api_version: manifest::EXTENSION_API_VERSION,
            description: "Manifest failed to load — fix extension.toml and reload.".to_string(),
            author: String::new(),
            entry: "main.typ".to_string(),
            permissions: Vec::new(),
            uses: Vec::new(),
            api: manifest::ExtensionApiDef::default(),
            requires_renderer: None,
            commands: Vec::new(),
            hooks: ExtensionHooksDef::default(),
            presentation: manifest::ExtensionPresentationDef::default(),
            settings: Vec::new(),
        },
        scope,
        valid: false,
        source: ExtensionSource::from_bytes(HashMap::new()),
        dir_path: Some(ext_dir.to_path_buf()),
        content_hash: None,
        workspace_key: None,
        consecutive_timeouts: 0,
        quarantined: false,
        last_error: Some(error),
    }
}

fn build_scaffold_files(id: &str, name: &str, template: &str) -> Result<(String, String), String> {
    let escaped_name = name.replace('\\', "\\\\").replace('"', "\\\"");
    match template {
        "paste" => {
            let toml = format!(
                r#"id = "{id}"
name = "{escaped_name}"
version = "0.1.0"
api_version = 1
description = "Transform pasted text in Typst files."
author = ""
entry = "main.typ"
permissions = ["editor.edit", "paste.transform"]

[[settings]]
key = "auto_paste"
title = "Transform on paste"
description = "Automatically transform matching clipboard content on paste."
type = "bool"
default = true

[hooks]
on_paste = "on_paste"
"#
            );
            let typ = r#"#import "@typwriter/ext:0.1.0": pass, replace-selection, setting, toast

// Runs whenever plain text is pasted into a `.typ` file.
// Return `pass()` to fall through to normal paste.
#let on_paste(ctx) = {
  if not setting(ctx, "auto_paste", default: true) {
    return pass()
  }
  if ctx.cursor_context in ("raw", "comment", "string") {
    return pass()
  }
  let text = ctx.paste_text
  // Example: convert Markdown `**bold**` to Typst `*bold*`.
  if not text.contains("**") {
    return pass()
  }
  let converted = text.replace("**", "*")
  replace-selection(ctx, converted, toast: toast("Converted pasted text", level: "info"))
}
"#
            .to_string();
            Ok((toml, typ))
        }
        "presentation" => {
            let toml = format!(
                r#"id = "{id}"
name = "{escaped_name}"
version = "0.1.0"
api_version = 1
description = "Custom slide transitions and SVG element animations."
author = ""
entry = "main.typ"
permissions = ["presentation.animate", "preview.svg"]
requires_renderer = "svg"

[[settings]]
key = "duration_ms"
title = "Transition duration (ms)"
type = "number"
default = 380
min = 100
max = 2000
step = 20

[hooks]
slide_plan = "slide_plan"
transition = "transition"
animate_element = "animate_element"

[presentation]
metadata_labels = ["{id}"]
"#
            );
            let typ = r#"#import "@typwriter/ext:0.1.0": setting, track, transition-spec

#let slide_plan(deck) = {
  let slides = deck.slides.map(s => (
    page: s.page,
    notes: none,
    steps: 0,
    hidden_initially: (),
    step_targets: (),
    transition: "fade",
  ))
  (requires_svg: true, slides: slides)
}

#let transition(req) = {
  let dur = setting(req, "duration_ms", default: 380)
  transition-spec(
    outgoing: track(((opacity: 1), (opacity: 0)), duration: dur),
    incoming: track(((opacity: 0), (opacity: 1)), duration: dur),
  )
}

#let animate_element(req) = ()
"#
            .to_string();
            Ok((toml, typ))
        }
        _ => {
            let toml = format!(
                r#"id = "{id}"
name = "{escaped_name}"
version = "0.1.0"
api_version = 1
description = "Custom editor command written in pure Typst."
author = ""
entry = "main.typ"
permissions = ["editor.edit"]

[[commands]]
id = "run"
title = "{escaped_name}: Transform selection"
description = "Wrap or transform the current selection."
keywords = ["{id}"]
when = "typst-editor"
handler = "on_run"
"#
            );
            let typ = r#"#import "@typwriter/ext:0.1.0": replace-selection, toast

// Invoked from the Command Palette (`>`).
// `ctx` contains `selection` (UTF-8 byte offsets matching `ctx.text`), `file_path`,
// `cursor_context`, `text`, and `settings`.
#let on_run(ctx) = {
  let sel = ctx.selection.text
  if sel.trim() == "" {
    return (handled: true, toast: toast("Select some text first.", level: "warning"))
  }
  replace-selection(
    ctx,
    upper(sel),
    toast: toast("Transformed selection", level: "success"),
  )
}
"#
            .to_string();
            Ok((toml, typ))
        }
    }
}

fn scan_directory(
    dir: &Path,
    scope: ExtensionScope,
    workspace_tag: Option<&str>,
) -> Vec<LoadedExtension> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut dir_paths: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|ft| ft.is_dir()))
        .map(|e| e.path())
        .collect();
    // Sort directory paths deterministically before parsing so duplicate-id
    // warnings and tie-breaks never depend on filesystem iteration order.
    dir_paths.sort();

    let mut seen_ids: HashMap<String, PathBuf> = HashMap::new();
    let mut found = Vec::new();
    for ext_dir in dir_paths {
        let manifest_path = ext_dir.join("extension.toml");
        if !manifest_path.is_file() {
            continue;
        }
        let raw = match std::fs::read_to_string(&manifest_path) {
            Ok(r) => r,
            Err(err) => {
                warn!("extensions: failed to read {manifest_path:?}: {err}");
                found.push(invalid_manifest_stub(
                    &ext_dir,
                    scope,
                    format!("failed to read extension.toml: {err}"),
                ));
                continue;
            }
        };
        let manifest = match ExtensionManifest::parse_str(&raw) {
            Ok(m) => m,
            Err(err) => {
                warn!("extensions: invalid manifest at {manifest_path:?}: {err}");
                found.push(invalid_manifest_stub(&ext_dir, scope, err.to_string()));
                continue;
            }
        };
        if let Some(prev) = seen_ids.insert(manifest.id.clone(), ext_dir.clone()) {
            warn!(
                "extensions: duplicate extension id {:?} in {:?} (ignoring; already loaded from {:?})",
                manifest.id, ext_dir, prev
            );
            continue;
        }

        let workspace_key = workspace_tag.map(|tag| format!("{tag}::{}", manifest.id));
        let (source, content_hash, last_error) = match scope {
            ExtensionScope::Workspace => match snapshot_and_hash_dir(&ext_dir) {
                Ok((hash, snapshot)) => (ExtensionSource::from_bytes(snapshot), Some(hash), None),
                Err(err) => (
                    ExtensionSource::from_bytes(HashMap::new()),
                    None,
                    Some(format!("cannot verify workspace extension: {err}")),
                ),
            },
            ExtensionScope::User | ExtensionScope::Builtin => {
                (ExtensionSource::from_directory(ext_dir.clone()), None, None)
            }
        };

        found.push(LoadedExtension {
            manifest,
            scope,
            valid: true,
            source,
            dir_path: Some(ext_dir),
            content_hash,
            workspace_key,
            consecutive_timeouts: 0,
            quarantined: false,
            last_error,
        });
    }
    found.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
    found
}

/// Snapshot all regular (non-symlink) files in `dir` (up to `MAX_SCAN_DEPTH`,
/// `MAX_SNAPSHOT_FILES`, `MAX_EXTENSION_FILE_BYTES`, `MAX_SNAPSHOT_TOTAL_BYTES`)
/// and compute a deterministic SHA-256 over the exact snapshotted `(path, bytes)`
/// pairs. Using the returned snapshot as `ExtensionSource::Snapshot` guarantees
/// zero TOCTOU drift between what was hashed/trusted and what executes.
fn snapshot_and_hash_dir(dir: &Path) -> Result<(String, HashMap<String, Vec<u8>>), String> {
    let mut files = Vec::new();
    collect_files(dir, 0, &mut files)?;
    files.sort();

    let mut hasher = Sha256::new();
    let mut snapshot = HashMap::with_capacity(files.len());
    let mut total_bytes = 0usize;

    for path in files {
        let rel = path
            .strip_prefix(dir)
            .map_err(|e| format!("failed to compute relative path: {e}"))?;
        let norm = rel.to_string_lossy().replace('\\', "/");
        let meta = std::fs::metadata(&path)
            .map_err(|e| format!("failed to stat {norm}: {e}"))?;
        if !meta.is_file() {
            continue;
        }
        if meta.len() > MAX_EXTENSION_FILE_BYTES as u64 {
            return Err(format!(
                "file {norm:?} ({} bytes) exceeds {MAX_EXTENSION_FILE_BYTES}-byte limit",
                meta.len()
            ));
        }
        let bytes = std::fs::read(&path).map_err(|e| format!("failed to read {norm}: {e}"))?;
        total_bytes = total_bytes.saturating_add(bytes.len());
        if total_bytes > MAX_SNAPSHOT_TOTAL_BYTES {
            return Err(format!(
                "extension bundle exceeds {MAX_SNAPSHOT_TOTAL_BYTES}-byte limit"
            ));
        }
        hasher.update(norm.as_bytes());
        hasher.update([0]);
        hasher.update(&bytes);
        hasher.update([0]);
        snapshot.insert(norm, bytes);
    }

    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for b in digest {
        let _ = write!(&mut hex, "{b:02x}");
    }
    Ok((hex, snapshot))
}

fn collect_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) -> Result<(), String> {
    if depth > MAX_SCAN_DEPTH {
        return Err(format!(
            "extension directory exceeds maximum depth ({MAX_SCAN_DEPTH})"
        ));
    }
    let entries =
        std::fs::read_dir(dir).map_err(|e| format!("failed to read directory {dir:?}: {e}"))?;
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        if ft.is_dir() {
            collect_files(&path, depth + 1, out)?;
        } else if ft.is_file() {
            if out.len() >= MAX_SNAPSHOT_FILES {
                return Err(format!(
                    "extension directory exceeds maximum file count ({MAX_SNAPSHOT_FILES})"
                ));
            }
            out.push(path);
        }
    }
    Ok(())
}

fn load_prefs(app_handle: &AppHandle) -> PersistedExtensionPrefs {
    let Ok(store) = app_handle.store(STORE_FILE) else {
        return PersistedExtensionPrefs::default();
    };
    let Some(val) = store.get(KEY_EXTENSION_PREFS) else {
        return PersistedExtensionPrefs::default();
    };
    serde_json::from_value(val).unwrap_or_default()
}

fn save_prefs(app_handle: &AppHandle, prefs: &PersistedExtensionPrefs) {
    let Ok(store) = app_handle.store(STORE_FILE) else {
        return;
    };
    if let Ok(val) = serde_json::to_value(prefs) {
        store.set(KEY_EXTENSION_PREFS, val);
        let _ = store.save();
    }
}

#[cfg(test)]
mod tests {
    use super::{
        compute_paste_ranks, snapshot_and_hash_dir, sort_paste_extensions, ExtensionScope,
        LoadedExtension,
    };
    use crate::extensions::builtins::builtin_extensions;

    #[test]
    fn snapshot_captures_immutable_bytes_and_detects_disk_mutation() {
        let tmp = std::env::temp_dir().join(format!(
            "typwriter-ext-trust-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let entry = tmp.join("main.typ");
        std::fs::write(&entry, "#let f() = 1").unwrap();

        let (hash1, snap1) = snapshot_and_hash_dir(&tmp).expect("initial snapshot");
        assert_eq!(snap1.get("main.typ").map(Vec::as_slice), Some(&b"#let f() = 1"[..]));

        // Mutate file on disk after snapshot — snapshot bytes remain untouched,
        // while a fresh hash detects the change.
        std::fs::write(&entry, "#let f() = 999").unwrap();
        assert_eq!(snap1.get("main.typ").map(Vec::as_slice), Some(&b"#let f() = 1"[..]));
        let (hash2, _) = snapshot_and_hash_dir(&tmp).expect("second snapshot");
        assert_ne!(hash1, hash2);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn paste_order_defaults_to_priority_and_honors_user_override() {
        let loaded: Vec<LoadedExtension> = builtin_extensions()
            .into_iter()
            .map(|b| LoadedExtension {
                manifest: b.manifest,
                scope: ExtensionScope::Builtin,
                valid: true,
                source: b.source,
                dir_path: None,
                content_hash: None,
                workspace_key: None,
                consecutive_timeouts: 0,
                quarantined: false,
                last_error: None,
            })
            .collect();

        // Default order: markdown-typst (priority 20) before latex-math (priority 40)
        let default_ranks = compute_paste_ranks(&loaded, &[]);
        assert_eq!(default_ranks.get("markdown-typst"), Some(&0));
        assert_eq!(default_ranks.get("latex-math"), Some(&1));
        assert_eq!(default_ranks.get("powertyp"), None);

        // User override flips latex-math ahead of markdown-typst
        let custom = vec!["latex-math".to_string(), "markdown-typst".to_string()];
        let custom_ranks = compute_paste_ranks(&loaded, &custom);
        assert_eq!(custom_ranks.get("latex-math"), Some(&0));
        assert_eq!(custom_ranks.get("markdown-typst"), Some(&1));

        let mut refs: Vec<&LoadedExtension> = loaded
            .iter()
            .filter(|e| e.manifest.hooks.on_paste.is_some())
            .collect();
        sort_paste_extensions(&mut refs, &custom);
        let ordered_ids: Vec<&str> = refs.iter().map(|e| e.manifest.id.as_str()).collect();
        assert_eq!(ordered_ids, vec!["latex-math", "markdown-typst"]);
    }
}
