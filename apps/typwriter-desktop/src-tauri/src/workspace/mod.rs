// WorkspaceState owns the root path, active main file, preview zoom, and the
// live FS watcher. All file-system operations funnel through here so the
// EditorWorld caches stay consistent.

pub mod document;
mod error;
pub mod links;
pub(crate) mod path;
mod self_writes;
pub mod store;
pub mod text_files;
pub(crate) mod watcher;

use log::{error, info, warn};
use parking_lot::{Mutex, RwLock};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use base64::Engine;
use notify::RecommendedWatcher;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::{
    compiler::{
        fingerprint_page, open_disk_cache, render_page, CompileReason, PageFingerprint,
        PreviewPipeline,
    },
    vcs::{VcsState, WorkingTreeFs},
    world::{local_file_id, EditorWorld},
};
use path::{ExternalPath, WorkspacePath};

// ─── Recent workspace entry (returned to the frontend) ────────────────────────

#[derive(Serialize, Clone, Debug)]
pub struct RecentWorkspaceEntry {
    pub path: String,
    pub name: String,
    /// Base64-encoded PNG thumbnail, if available.
    pub thumbnail: Option<String>,
}

/// File name of the per-project snippet set inside `.typwriter/`.
const SNIPPETS_FILE: &str = "snippets.json";

// ─── File tree ────────────────────────────────────────────────────────────────

#[derive(Serialize, Clone, Debug)]
pub struct FileTreeEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub children: Vec<FileTreeEntry>,
}

// ─── External drag-and-drop ──────────────────────────────────────────────────

/// One file inside a dropped batch. `path` is relative to the batch's
/// destination directory and carries sub-directories when a folder was dropped
/// (`assets/logo.png`); `len` is how many bytes of the batch payload belong to
/// it. See [`WorkspaceState::import_dropped`].
#[derive(Deserialize, Clone, Debug)]
pub struct DroppedFile {
    pub path: String,
    pub len: usize,
}

// ─── Link updates ────────────────────────────────────────────────────────────

/// Which files [`WorkspaceState::apply_link_updates`] wrote, and which it left
/// alone because they changed after the plan was made.
#[derive(Serialize, Clone, Debug, Default)]
pub struct LinkApplyOutcome {
    pub applied: Vec<String>,
    pub skipped: Vec<String>,
}

// ─── WorkspaceState ──────────────────────────────────────────────────────────

pub struct WorkspaceState {
    pub root: RwLock<Option<PathBuf>>,
    document_path: RwLock<Option<PathBuf>>,
    pub main_file: RwLock<Option<PathBuf>>,
    pub zoom: Mutex<f32>,
    /// Keeps the watcher alive for the process lifetime.
    _watcher: Mutex<Option<RecommendedWatcher>>,
    last_thumbnail_at: Mutex<Option<Instant>>,
    last_thumbnail_fp: Mutex<Option<PageFingerprint>>,
    world: Arc<EditorWorld>,
    pipeline: Arc<PreviewPipeline>,
    /// Local-only version history. Bound to the current workspace via
    /// `VcsState::attach` whenever a folder is opened.
    pub vcs: Arc<VcsState>,
    /// Writes the editor performed itself, so the watcher can ignore the
    /// filesystem events they generate. Shared with the watcher thread.
    self_writes: Arc<self_writes::SelfWriteLog>,
    pub app_handle: AppHandle,
}

impl WorkspaceState {
    pub fn new(
        world: Arc<EditorWorld>,
        pipeline: Arc<PreviewPipeline>,
        vcs: Arc<VcsState>,
        app_handle: AppHandle,
    ) -> Self {
        Self {
            root: RwLock::new(None),
            document_path: RwLock::new(None),
            main_file: RwLock::new(None),
            zoom: Mutex::new(1.0),
            _watcher: Mutex::new(None),
            last_thumbnail_at: Mutex::new(None),
            last_thumbnail_fp: Mutex::new(None),
            world,
            pipeline,
            vcs,
            self_writes: Arc::new(self_writes::SelfWriteLog::new()),
            app_handle,
        }
    }

    /// Record that the editor is about to write `path`, so the watcher ignores
    /// the events that write produces. See [`self_writes`].
    ///
    /// Every mutation in this module claims its paths *before* touching disk:
    /// the events can arrive while the operation is still running, and a claim
    /// filed afterwards would lose the race. Missing a claim doesn't corrupt
    /// anything — the frontend has already applied the change and re-reading is
    /// idempotent — but it does cost a needless workspace re-walk, and for a
    /// file with unsaved edits it would raise a "changed on disk" prompt for a
    /// change the user just made in the app.
    pub fn note_self_write(&self, path: &Path) {
        self.self_writes.note(path);
    }

    // ─── Workspace open ────────────────────────────────────────────────────

    /// Open a directory as the workspace root.
    /// Starts the FS watcher that auto-recompiles on external changes.
    /// Returns the workspace-relative path (forward slashes) of the restored main file, if any.
    pub fn open_folder(&self, path: PathBuf) -> Result<Option<String>, String> {
        let t = Instant::now();
        info!("WorkspaceState::open_folder: path={path:?}");

        // Validate it's actually a directory.
        if !path.is_dir() {
            let e = format!("{} is not a directory", path.display());
            error!("WorkspaceState::open_folder: err=\"{e}\"");
            return Err(e);
        }

        // Kick off font loading as early as possible (idempotent).
        self.world.ensure_fonts_loading();

        // Prepare disk I/O BEFORE taking the exclusive `session_gate.write()`
        // lock: scanning the preview cache directory (up to 500 PNGs), parsing
        // `preview-manifest.json` (once!), and reading the persisted main file
        // do not mutate active session state.
        let (prepared_disk_cache, cached_manifest) = open_disk_cache(&path);
        let persisted_main = store::get_workspace_main_file(&self.app_handle, &path)
            .map(PathBuf::from)
            .filter(|p| p.exists());

        // Pre-validate persisted main file (if any) outside the session lock.
        let resolved_main: Option<(PathBuf, String, typst::syntax::FileId)> =
            persisted_main.and_then(|main_path| {
                let checked = WorkspacePath::from_absolute_inside(&path, main_path)
                    .ok()?
                    .into_path_buf();
                let rel = checked.strip_prefix(&path).ok()?;
                let id = local_file_id(rel)?;
                let rel_str = rel.to_str()?.replace('\\', "/");
                Some((checked, rel_str, id))
            });

        let restored_main: Option<String>;
        {
            let _session = self.world.lock_session_for_change();
            *self.document_path.write() = None;

            // Stop any previous watcher.
            *self._watcher.lock() = None;
            *self.last_thumbnail_at.lock() = None;
            *self.last_thumbnail_fp.lock() = None;

            // Update the EditorWorld root and flush all in-memory caches.
            self.world.set_root(path.clone());
            self.pipeline.invalidate_cache();
            self.pipeline
                .attach_prepared_disk_cache(&path, prepared_disk_cache);

            if let Some(engine) = self
                .app_handle
                .try_state::<std::sync::Arc<crate::compiler::PageDiffEngine>>()
            {
                engine.invalidate();
            }

            // Bind VCS root cheaply; the initial walk runs on its own thread
            // after the session lock is released.
            self.vcs.bind_root(&path);

            // Start a new watcher for the new root.
            let new_watcher = watcher::start_watcher(
                path.clone(),
                self.world.clone(),
                self.pipeline.clone(),
                self.app_handle.clone(),
                self.self_writes.clone(),
            )
            .map_err(|e| {
                error!(
                    "WorkspaceState::open_folder: watcher start failed err=\"{e}\" path={path:?}"
                );
                e.to_string()
            })?;

            *self._watcher.lock() = Some(new_watcher);
            *self.root.write() = Some(path.clone());

            if let Some((main_abs, rel_str, id)) = resolved_main {
                info!("WorkspaceState::open_folder: restoring main file main={main_abs:?}");
                self.world.set_main(id);
                *self.main_file.write() = Some(main_abs);
                restored_main = Some(rel_str);
            } else {
                *self.main_file.write() = None;
                restored_main = None;
            }
        }

        // Everything below runs AFTER releasing `session_gate.write()` so
        // concurrent frontend IPC (`read_file`, `get_file_tree`, etc.) and the
        // compile worker can proceed immediately.
        self.vcs.spawn_initial_snapshot(&path);

        if let Some(rel) = &restored_main {
            self.pipeline
                .restore_preview_with_manifest(rel, cached_manifest);
            self.pipeline.request_compile(CompileReason::MainFile);
        }

        store::add_recent_workspace(&self.app_handle, &path);
        let _ = store::ensure_typwriter_dir(&path);

        info!(
            "WorkspaceState::open_folder: ok restored_main={restored_main:?} ({:.1}ms)",
            t.elapsed().as_secs_f64() * 1000.0
        );
        Ok(restored_main)
    }

    /// Open a file in place. Only its dependencies are read/watched; the parent
    /// directory never becomes a workspace or receives `.typwriter` metadata.
    pub fn open_document(
        &self,
        path: PathBuf,
        root: Option<PathBuf>,
    ) -> Result<document::DocumentSession, String> {
        // Validate & read the document ONCE (previously `resolve_document` ran
        // twice, reading and UTF-8 validating the entire file from disk twice).
        let (path, default_root) = document::resolve_document(&path, None)?;
        let remembered = store::document_root(&self.app_handle, &path)
            .filter(|r| r.is_dir() && path.starts_with(r));
        let root = match root.or(remembered) {
            Some(chosen) if chosen != default_root => {
                document::validate_document_root(&path, &chosen)?
            }
            _ => default_root,
        };
        let main = path.strip_prefix(&root).map_err(|e| e.to_string())?;
        let main_id = local_file_id(main).ok_or("Invalid document path")?;
        let main_rel = main.to_string_lossy().replace('\\', "/");
        let cache_root = self
            .app_handle
            .path()
            .app_cache_dir()
            .map_err(|e| e.to_string())?
            .join("documents")
            .join(document::document_id(&path));
        let watcher = watcher::DocumentWatcher::prepare(root.clone(), self.app_handle.clone())
            .map_err(|e| format!("Cannot watch document: {e}"))?;
        let (prepared_disk_cache, _) = open_disk_cache(&cache_root);

        {
            let _session = self.world.lock_session_for_change();
            *self._watcher.lock() = None;
            self.world.set_root(root.clone());
            self.pipeline.invalidate_cache();
            self.pipeline
                .attach_prepared_disk_cache(&cache_root, prepared_disk_cache);
            self.vcs.detach();
            *self.root.write() = Some(root.clone());
            *self.document_path.write() = Some(path.clone());
            *self.main_file.write() = Some(path.clone());
            *self.last_thumbnail_at.lock() = None;
            *self.last_thumbnail_fp.lock() = None;
            if let Some(engine) = self
                .app_handle
                .try_state::<Arc<crate::compiler::PageDiffEngine>>()
            {
                engine.invalidate();
            }
            self.world.set_document_watcher(watcher.clone());
            watcher.start(
                self.world.clone(),
                self.pipeline.clone(),
                self.self_writes.clone(),
            );
            watcher.record(&path);
            self.world.set_main(main_id);
        }

        self.world.ensure_fonts_loading();
        store::remember_document(&self.app_handle, &path, &root);
        // Compilation is requested by the frontend after recovery buffers have
        // been restored. Never briefly render stale on-disk content first.
        Ok(document::DocumentSession {
            path: path.to_string_lossy().replace('\\', "/"),
            root: root.to_string_lossy().replace('\\', "/"),
            main_file: main_rel,
            session_key: path.to_string_lossy().replace('\\', "/"),
        })
    }

    pub fn is_standalone(&self) -> bool {
        self.document_path.read().is_some()
    }

    /// Stop watching/compiling a session when the editor returns home.
    pub fn close_session(&self) {
        let _session = self.world.lock_session_for_change();
        *self._watcher.lock() = None;
        self.world.set_root(PathBuf::new());
        *self.root.write() = None;
        *self.document_path.write() = None;
        *self.main_file.write() = None;
        self.vcs.detach();
        self.pipeline.invalidate_cache();
    }

    pub fn require_workspace(&self) -> Result<(), String> {
        if self.is_standalone() {
            Err("Open the containing folder as a workspace to manage project files".into())
        } else {
            Ok(())
        }
    }

    // ─── Main file ─────────────────────────────────────────────────────────

    /// Set which .typ file is compiled on preview triggers.
    pub fn set_main_file(&self, path: PathBuf) -> Result<(), String> {
        self.require_workspace()?;
        let t = Instant::now();
        info!("WorkspaceState::set_main_file: path={path:?}");

        // Snapshot the workspace root once; set_main_file is a hot path and the
        // lock is needed in three places below.
        let root = self.root.read().clone().ok_or_else(|| {
            let e = "No workspace open";
            error!("WorkspaceState::set_main_file: err=\"{e}\"");
            e.to_string()
        })?;

        let path = if path.is_absolute() {
            WorkspacePath::from_absolute_inside(&root, path)
                .map_err(|e| e.to_string())?
                .into_path_buf()
        } else {
            WorkspacePath::resolve(&root, path.to_string_lossy().as_ref())
                .map_err(|e| e.to_string())?
                .into_path_buf()
        };

        let relative = path.strip_prefix(&root).map_err(|_| {
            let e = format!("{} is not inside the workspace root", path.display());
            error!("WorkspaceState::set_main_file: err=\"{e}\" root={root:?}");
            e
        })?;
        let id = local_file_id(relative).ok_or_else(|| {
            let e = format!("{} is not a valid virtual path", relative.display());
            error!("WorkspaceState::set_main_file: err=\"{e}\"");
            e
        })?;

        self.world.set_main(id);
        self.pipeline.invalidate_cache();
        *self.main_file.write() = Some(path.clone());

        // Persist the choice so it can be restored on next open.
        store::set_workspace_main_file(&self.app_handle, &root, &path);

        info!(
            "WorkspaceState::set_main_file: ok ({:.1}ms)",
            t.elapsed().as_secs_f64() * 1000.0
        );
        Ok(())
    }

    pub fn clear_main_file(&self) {
        *self.main_file.write() = None;
        self.world.clear_main();
        self.pipeline.invalidate_cache();
    }

    /// Follow the main file through changes made *outside* the editor.
    ///
    /// The in-app file operations each maintain this pointer themselves
    /// (`rename_file` remaps it, `delete_file` clears it); nothing did so for a
    /// rename or delete performed by another program, which left the compiler
    /// resolving a path that no longer exists — every later compile failing
    /// "file not found" for a document sitting right there under its new name.
    ///
    /// This is the backend's own bookkeeping, deliberately not routed through
    /// the frontend: the world has to stay consistent whether or not a window
    /// is listening, and the queued watcher compile runs either way.
    pub(crate) fn reconcile_main_file(&self, changes: &[watcher::FileChange]) {
        // Preserve the original standalone identity when a file disappears.
        // Saving can recreate it; recreating it externally retries compilation.
        if self.is_standalone() {
            return;
        }
        for change in changes {
            // Re-read per change: an earlier one in the same batch may have
            // moved or cleared it.
            let Some(main) = self.main_file.read().clone() else {
                return;
            };
            match change.kind {
                watcher::ChangeKind::Renamed => {
                    let Some(to) = change.to.as_deref() else {
                        continue;
                    };
                    let src = Path::new(change.path.as_str());
                    let dst = Path::new(to);
                    if let Err(e) = self.update_main_file_path(src, dst, change.is_dir) {
                        warn!(
                            "WorkspaceState::reconcile_main_file: could not follow                              {src:?} -> {dst:?} err=\"{e}\""
                        );
                    }
                }
                watcher::ChangeKind::Removed => {
                    // Component-wise, so deleting `notes` never clears a main
                    // file called `notes-old.typ`. A removed directory takes
                    // everything under it, which is exactly `starts_with`.
                    if main.starts_with(Path::new(change.path.as_str())) {
                        info!(
                            "WorkspaceState::reconcile_main_file: main file removed externally                              ({main:?}) — clearing"
                        );
                        self.clear_main_file();
                    }
                }
                watcher::ChangeKind::Created | watcher::ChangeKind::Modified => {}
            }
        }
    }

    // ─── Zoom / scale ──────────────────────────────────────────────────────

    pub fn set_zoom(&self, scale: f32) {
        *self.zoom.lock() = scale;
        self.pipeline.set_zoom(scale);
    }

    pub fn get_zoom(&self) -> f32 {
        *self.zoom.lock()
    }

    // ─── Thumbnail ─────────────────────────────────────────────────────────

    /// Generate a thumbnail from the first page of the last compiled document
    /// on a detached background thread so `save_file` and `MainFile` compiles
    /// never block on PNG rasterization + disk I/O. Skips work completely when
    /// page 0's fingerprint hasn't changed since the last thumbnail.
    pub fn spawn_generate_thumbnail(self: &Arc<Self>, page0_fp: Option<PageFingerprint>) {
        if self.is_standalone() {
            return;
        }
        let Some(root) = self.root.read().clone() else {
            return;
        };
        let Some(doc) = self.pipeline.last_document.lock().clone() else {
            return;
        };
        if doc.pages().is_empty() {
            return;
        }

        let ws = Arc::clone(self);
        let _ = std::thread::Builder::new()
            .name("workspace-thumbnail".into())
            .spawn(move || {
                let fp = page0_fp.unwrap_or_else(|| fingerprint_page(&doc.pages()[0]));
                {
                    let mut last_fp = ws.last_thumbnail_fp.lock();
                    if *last_fp == Some(fp) {
                        return;
                    }
                    *last_fp = Some(fp);
                }
                match render_page(&doc.pages()[0], 1.0) {
                    Ok(png) => {
                        if let Err(e) = store::save_thumbnail(&root, &png) {
                            warn!("WorkspaceState::generate_thumbnail: save failed err=\"{e}\"");
                        }
                    }
                    Err(e) => error!("WorkspaceState::generate_thumbnail: render failed err=\"{e}\""),
                }
            });
    }

    #[allow(dead_code)]
    pub fn generate_thumbnail(&self) {
        if self.is_standalone() {
            return;
        }
        let root = match self.root.read().clone() {
            Some(r) => r,
            None => return,
        };

        let doc = match self.pipeline.last_document.lock().clone() {
            Some(d) => d,
            None => return,
        };

        if doc.pages().is_empty() {
            return;
        }

        // Render page 0 at 1.0 scale (72 dpi) — small and fast.
        match render_page(&doc.pages()[0], 1.0) {
            Ok(png) => {
                if let Err(e) = store::save_thumbnail(&root, &png) {
                    warn!("WorkspaceState::generate_thumbnail: save failed err=\"{e}\"");
                }
            }
            Err(e) => error!("WorkspaceState::generate_thumbnail: render failed err=\"{e}\""),
        }
    }

    pub fn should_generate_thumbnail_for(&self, path: &Path) -> bool {
        if self.is_standalone() {
            return false;
        }
        let is_main = self
            .main_file
            .read()
            .as_ref()
            .map(|main| main == path)
            .unwrap_or(false);
        if !is_main {
            return false;
        }

        let mut last = self.last_thumbnail_at.lock();
        let now = Instant::now();
        if let Some(previous) = *last {
            if now.duration_since(previous) < Duration::from_secs(5) {
                return false;
            }
        }

        *last = Some(now);
        true
    }

    // ─── Recent workspaces ─────────────────────────────────────────────────

    /// Remove a single entry from the recent workspaces list.
    pub fn remove_recent_workspace(&self, path: &str) {
        store::remove_recent_workspace(&self.app_handle, path);
    }

    /// Clear the entire recent workspaces list.
    pub fn clear_recent_workspaces(&self) {
        store::clear_recent_workspaces(&self.app_handle);
    }

    /// Return the recent workspaces list enriched with names and, when requested,
    /// thumbnails (loaded and base64-encoded in parallel so slow/remote paths
    /// don't serialize the home screen list).
    pub fn get_recent_workspaces(&self, include_thumbnails: bool) -> Vec<RecentWorkspaceEntry> {
        use rayon::prelude::*;

        let paths = store::get_recent_workspaces(&self.app_handle);

        let build = |p: String| {
            let path_buf = PathBuf::from(&p);
            let name = path_buf
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| p.clone());

            let thumbnail = if include_thumbnails {
                store::read_thumbnail(&path_buf)
                    .map(|bytes| base64::engine::general_purpose::STANDARD.encode(&bytes))
            } else {
                None
            };

            RecentWorkspaceEntry {
                path: p,
                name,
                thumbnail,
            }
        };

        if include_thumbnails && paths.len() > 1 {
            paths.into_par_iter().map(build).collect()
        } else {
            paths.into_iter().map(build).collect()
        }
    }

    // ─── Open tabs persistence ──────────────────────────────────────────────

    pub fn save_workspace_tabs(
        &self,
        tabs: Vec<String>,
        active_tab_id: Option<String>,
        unsaved: HashMap<String, String>,
        cursor: Option<usize>,
        session_key: Option<String>,
    ) -> Result<(), String> {
        // A debounced save may finish after switching sessions. Its captured
        // identity, rather than whichever session is now active, owns the tabs.
        if let Some(key) = session_key {
            return store::save_workspace_tabs(
                &self.app_handle,
                &PathBuf::from(key.replace('\\', "/")),
                tabs,
                active_tab_id,
                unsaved,
                cursor,
            );
        }
        let root = self.root.read();
        let Some(root) = root.as_ref() else {
            return Ok(());
        };
        let document = self.document_path.read();
        let key = document
            .as_ref()
            .map(|path| PathBuf::from(path.to_string_lossy().replace('\\', "/")));
        store::save_workspace_tabs(
            &self.app_handle,
            key.as_deref().unwrap_or(root),
            tabs,
            active_tab_id,
            unsaved,
            cursor,
        )
    }

    pub fn get_workspace_tabs(
        &self,
        root: &str,
    ) -> Option<(
        Vec<String>,
        Option<String>,
        HashMap<String, String>,
        Option<usize>,
    )> {
        store::get_workspace_tabs(&self.app_handle, &PathBuf::from(root.replace('\\', "/")))
            .or_else(|| store::get_workspace_tabs(&self.app_handle, &PathBuf::from(root)))
    }

    // ─── Project snippets ──────────────────────────────────────────────────
    //
    // The project snippet set lives in the workspace at
    // `.typwriter/snippets.json` so it travels with the document and can be
    // reviewed and committed like any other project asset.
    //
    // It is read and written here rather than through the generic file
    // commands for two reasons. The settings window — where snippets are
    // authored — has no workspace of its own to resolve a path against; the
    // root only ever lives on this side. And routing a snippet save through
    // `save_file` would drag a FileId lookup, a VCS restore point and a
    // recompile behind an edit that changes nothing about the document.

    /// Absolute path of the project snippet file, or `None` with no workspace.
    fn project_snippets_path(&self) -> Option<PathBuf> {
        if self.is_standalone() {
            return None;
        }
        self.root
            .read()
            .as_ref()
            .map(|root| root.join(store::TYPWRITER_DIR).join(SNIPPETS_FILE))
    }

    /// Raw contents of the project snippet file.
    ///
    /// `None` covers both "no workspace open" and "no snippet file", which are
    /// the same thing to the caller: there are no project snippets. Most
    /// projects never grow the file at all, so a missing one is the normal
    /// case rather than an error. Parsing stays on the frontend, which already
    /// owns the forgiving parser and reports per-entry problems to the user.
    pub fn project_snippets(&self) -> Option<String> {
        let path = self.project_snippets_path()?;
        let fs = self.working_fs().ok()?;
        if !fs.exists(&path) {
            return None;
        }
        match fs.read_file(&path) {
            Ok(bytes) => {
                match String::from_utf8(bytes) {
                    Ok(contents) => Some(contents),
                    Err(err) => {
                        warn!("WorkspaceState::project_snippets: not UTF-8 path={path:?} err=\"{err}\"");
                        None
                    }
                }
            }
            Err(err) => {
                warn!("WorkspaceState::project_snippets: read failed path={path:?} err=\"{err}\"");
                None
            }
        }
    }

    /// Replace the project snippet file, creating `.typwriter/` if needed.
    ///
    /// Written even when the set is empty, so deleting the last project
    /// snippet is durable rather than reverting on the next load.
    pub fn set_project_snippets(&self, contents: &str) -> Result<(), String> {
        let path = self
            .project_snippets_path()
            .ok_or("No workspace open — project snippets need a workspace to live in")?;
        let fs = self.working_fs()?;
        if let Some(parent) = path.parent() {
            fs.create_dir_all(parent)?;
        }
        fs.write_file(&path, contents.as_bytes())?;
        info!("WorkspaceState::set_project_snippets: wrote {path:?}");
        Ok(())
    }

    // ─── File-system helpers ───────────────────────────────────────────────

    fn resolve(&self, path: &str) -> Result<PathBuf, String> {
        self.require_workspace()?;
        let root = {
            let root = self.root.read();
            root.as_ref().ok_or("No workspace open")?.clone()
        };

        WorkspacePath::resolve(&root, path)
            .map(WorkspacePath::into_path_buf)
            .map_err(|e| e.to_string())
    }

    /// Resolve a path the frontend supplied — absolute or workspace-relative —
    /// to an absolute path inside the workspace. Unlike [`Self::resolve`] this
    /// accepts an already-absolute path (the editor tracks tabs by absolute
    /// path), but still refuses anything that escapes the root.
    pub fn resolve_any(&self, path: &str) -> Result<PathBuf, String> {
        let root = self.root.read().clone().ok_or("No workspace open")?;
        let candidate = PathBuf::from(path);
        if candidate.is_absolute() {
            WorkspacePath::from_absolute_inside(&root, candidate)
        } else {
            WorkspacePath::resolve(&root, path)
        }
        .map(WorkspacePath::into_path_buf)
        .map_err(|e| e.to_string())
    }

    /// Filesystem accessor for the current workspace root. Every structural
    /// file op routes its disk work through this [`WorkingTreeFs`].
    fn working_fs(&self) -> Result<Box<dyn WorkingTreeFs>, String> {
        let root = self.root.read().clone().ok_or("No workspace open")?;
        Ok(self.vcs.working_tree_fs_for(&root))
    }

    /// Queue a restore point recording a structural file operation onto the VCS
    /// background worker so create/delete/rename/move/import never block the
    /// UI behind a full-workspace walk or an in-flight initial snapshot.
    pub(crate) fn snapshot_file_op(&self, message: &str) {
        self.vcs.request_file_op_snapshot(message);
    }

    // ─── FS operations ─────────────────────────────────────────────────────

    /// Create an empty file at `path`.
    pub fn create_file(&self, path: &str) -> Result<(), String> {
        let t = Instant::now();
        let abs = self.resolve(path)?;
        let fs = self.working_fs()?;
        info!("WorkspaceState::create_file: abs={abs:?}");
        self.note_self_write(&abs);
        if let Some(parent) = abs.parent() {
            fs.create_dir_all(parent).map_err(|e| {
                error!(
                    "WorkspaceState::create_file: create_dir_all failed abs={abs:?} err=\"{e}\""
                );
                e
            })?;
        }
        fs.write_file(&abs, b"").map_err(|e| {
            error!("WorkspaceState::create_file: create failed abs={abs:?} err=\"{e}\"");
            e
        })?;
        self.snapshot_file_op(&format!("Created {}", basename(path)));
        info!(
            "WorkspaceState::create_file: ok ({:.1}ms)",
            t.elapsed().as_secs_f64() * 1000.0
        );
        Ok(())
    }

    /// Create a directory (and all missing ancestors) at `path`.
    pub fn create_folder(&self, path: &str) -> Result<(), String> {
        let t = Instant::now();
        let abs = self.resolve(path)?;
        info!("WorkspaceState::create_folder: abs={abs:?}");
        self.note_self_write(&abs);
        self.working_fs()?.create_dir_all(&abs).map_err(|e| {
            error!("WorkspaceState::create_folder: failed abs={abs:?} err=\"{e}\"");
            e
        })?;
        // Empty directories aren't tracked by the content-addressed store, so
        // walking the entire workspace here would always be a pure no-op.
        info!(
            "WorkspaceState::create_folder: ok ({:.1}ms)",
            t.elapsed().as_secs_f64() * 1000.0
        );
        Ok(())
    }

    /// Delete a single file and evict it from the EditorWorld caches.
    pub fn delete_file(&self, path: &str) -> Result<(), String> {
        let t = Instant::now();
        let abs = self.resolve(path)?;
        info!("WorkspaceState::delete_file: abs={abs:?}");
        self.note_self_write(&abs);
        self.working_fs()?.remove_file(&abs).map_err(|e| {
            error!("WorkspaceState::delete_file: failed abs={abs:?} err=\"{e}\"");
            e
        })?;
        if let Some(id) = self.world.path_to_id(&abs) {
            self.world.shadow_remove(id);
            self.world.invalidate_file(id);
        }
        if self
            .main_file
            .read()
            .as_ref()
            .map(|main| main == &abs)
            .unwrap_or(false)
        {
            self.clear_main_file();
        }
        self.snapshot_file_op(&format!("Deleted {}", basename(path)));
        info!(
            "WorkspaceState::delete_file: ok ({:.1}ms)",
            t.elapsed().as_secs_f64() * 1000.0
        );
        Ok(())
    }

    /// Rename (or move within the same filesystem) a single file.
    pub fn rename_file(&self, src: &str, dst: &str) -> Result<(), String> {
        let t = Instant::now();
        let src_abs = self.resolve(src)?;
        let dst_abs = self.resolve(dst)?;
        let fs = self.working_fs()?;
        info!("WorkspaceState::rename_file: src={src_abs:?} dst={dst_abs:?}");
        self.note_self_write(&src_abs);
        self.note_self_write(&dst_abs);
        if let Some(parent) = dst_abs.parent() {
            fs.create_dir_all(parent).map_err(|e| {
                error!("WorkspaceState::rename_file: create_dir_all failed dst_parent={parent:?} err=\"{e}\"");
                e
            })?;
        }
        fs.rename(&src_abs, &dst_abs).map_err(|e| {
            error!("WorkspaceState::rename_file: rename failed src={src_abs:?} dst={dst_abs:?} err=\"{e}\"");
            e
        })?;
        // Invalidate both old and destination ids so stale cached entries are
        // never served after a rename or overwrite.
        if let Some(id) = self.world.path_to_id(&src_abs) {
            self.world.shadow_remove(id);
            self.world.invalidate_file(id);
        }
        if let Some(id) = self.world.path_to_id(&dst_abs) {
            self.world.invalidate_file(id);
        }
        self.update_main_file_path(&src_abs, &dst_abs, false)?;
        let message = if dirname(src) == dirname(dst) {
            format!("Renamed {} → {}", basename(src), basename(dst))
        } else {
            format!("Moved {} → {}", basename(src), dst)
        };
        self.snapshot_file_op(&message);
        info!(
            "WorkspaceState::rename_file: ok ({:.1}ms)",
            t.elapsed().as_secs_f64() * 1000.0
        );
        Ok(())
    }

    /// Recursively delete a directory.
    /// The confirmation dialog is handled on the frontend; this method simply
    /// executes the deletion once called.
    pub fn delete_folder(&self, path: &str) -> Result<(), String> {
        let t = Instant::now();
        let abs = self.resolve(path)?;
        let fs = self.working_fs()?;
        info!("WorkspaceState::delete_folder: abs={abs:?}");

        // Claim the entire deleted subtree in O(1) and evict any cached
        // EditorWorld entries under `path` without walking thousands of files
        // on disk.
        self.self_writes.note_tree(&abs);
        self.world.invalidate_dir_rel(&path.replace('\\', "/"));

        fs.remove_dir_all(&abs).map_err(|e| {
            error!("WorkspaceState::delete_folder: failed abs={abs:?} err=\"{e}\"");
            e
        })?;
        if self
            .main_file
            .read()
            .as_ref()
            .map(|main| main.starts_with(&abs))
            .unwrap_or(false)
        {
            self.clear_main_file();
        }
        self.snapshot_file_op(&format!("Deleted folder {}", basename(path)));
        info!(
            "WorkspaceState::delete_folder: ok ({:.1}ms)",
            t.elapsed().as_secs_f64() * 1000.0
        );
        Ok(())
    }

    /// Move a single file to a new location.
    pub fn move_file(&self, src: &str, dst: &str) -> Result<(), String> {
        info!("WorkspaceState::move_file: src={src:?} dst={dst:?} (delegates to rename_file)");
        self.rename_file(src, dst)
    }

    /// Import (copy) one or more external files into a workspace directory.
    pub fn import_files(&self, sources: &[String], dest_dir: &str) -> Result<(), String> {
        let t = Instant::now();
        let dest = self.resolve(dest_dir)?;
        let fs = self.working_fs()?;
        info!(
            "WorkspaceState::import_files: dest={dest:?} count={}",
            sources.len()
        );

        if !dest.is_dir() {
            let e = format!("{} is not a directory", dest.display());
            error!("WorkspaceState::import_files: err=\"{e}\"");
            return Err(e);
        }

        for src_str in sources {
            let src_path = ExternalPath::new(src_str).map_err(|e| e.to_string())?;
            if !src_path.as_path().is_file() {
                let e = format!("Source is not a file: {}", src_path.as_path().display());
                error!("WorkspaceState::import_files: err=\"{e}\"");
                return Err(e);
            }
            let file_name = src_path.as_path().file_name().ok_or_else(|| {
                let e = format!(
                    "Cannot determine file name for {}",
                    src_path.as_path().display()
                );
                error!("WorkspaceState::import_files: err=\"{e}\"");
                e
            })?;
            let dst_path = dest.join(file_name);
            if fs.exists(&dst_path) {
                let e = format!("File already exists: {}", dst_path.display());
                error!("WorkspaceState::import_files: err=\"{e}\"");
                return Err(e);
            }
            self.note_self_write(&dst_path);
            // Stream directly via OS copy instead of buffering large assets
            // completely in RAM.
            std::fs::copy(src_path.as_path(), &dst_path).map_err(|e| {
                error!(
                    "WorkspaceState::import_files: copy failed src={src_path:?} dst={dst_path:?} err=\"{e}\""
                );
                e.to_string()
            })?;
            info!(
                "WorkspaceState::import_files: copied {:?} -> {:?}",
                src_path, dst_path
            );
        }

        let count = sources.len();
        self.snapshot_file_op(&format!(
            "Imported {count} file{} into {}",
            if count == 1 { "" } else { "s" },
            basename(dest_dir)
        ));
        info!(
            "WorkspaceState::import_files: ok ({:.1}ms)",
            t.elapsed().as_secs_f64() * 1000.0
        );
        Ok(())
    }

    /// Write a batch of files dropped onto the window into `dest_dir`.
    ///
    /// Unlike [`Self::import_files`] the bytes arrive from the frontend rather
    /// than from disk: an OS drag-and-drop hands the webview file *contents*,
    /// never paths, so there is nothing here to read. Each entry's `path` is
    /// relative to `dest_dir` and may contain sub-directories — that's how a
    /// dropped folder arrives, flattened into its leaf files.
    ///
    /// Names that would collide with something already in `dest_dir` get a
    /// ` (n)` suffix instead of failing the drop. Only the *first* segment of
    /// each entry is ever renamed, so a dropped folder keeps its internal
    /// structure and is de-duplicated as a unit.
    ///
    /// Returns the workspace-relative path of every file written.
    pub fn import_dropped(
        &self,
        dest_dir: &str,
        files: &[DroppedFile],
        payload: &[u8],
    ) -> Result<Vec<String>, String> {
        let t = Instant::now();
        let dest = self.resolve(dest_dir)?;
        let fs = self.working_fs()?;
        info!(
            "WorkspaceState::import_dropped: dest={dest:?} count={} bytes={}",
            files.len(),
            payload.len()
        );

        // A readable directory listing confirms `dest` exists and is a folder.
        if fs.read_dir(&dest).is_err() {
            let e = format!("{} is not a directory", dest.display());
            error!("WorkspaceState::import_dropped: err=\"{e}\"");
            return Err(e);
        }

        let declared: usize = files.iter().map(|f| f.len).sum();
        if declared != payload.len() {
            let e = format!(
                "Dropped payload is {} bytes, but its header declares {declared}",
                payload.len()
            );
            error!("WorkspaceState::import_dropped: err=\"{e}\"");
            return Err(e);
        }

        // Resolve every destination first: a collision on a dropped folder has
        // to rename the folder once, not once per file inside it.
        let mut renamed_roots: HashMap<String, String> = HashMap::new();
        let mut claimed: Vec<String> = Vec::new();
        let mut plan: Vec<(String, usize)> = Vec::with_capacity(files.len());
        for file in files {
            let segments = drop_path_segments(&file.path).map_err(|e| {
                error!("WorkspaceState::import_dropped: err=\"{e}\"");
                e
            })?;
            let (first, rest) = segments.split_first().expect("segments is never empty");
            let root_name = match renamed_roots.get(first) {
                Some(name) => name.clone(),
                None => {
                    let name = free_name(fs.as_ref(), &dest, first, &claimed);
                    claimed.push(name.clone());
                    renamed_roots.insert(first.clone(), name.clone());
                    name
                }
            };
            let mut rel = root_name;
            for segment in rest {
                rel.push('/');
                rel.push_str(segment);
            }
            plan.push((rel, file.len));
        }

        let dest_prefix = dest_dir.trim_end_matches(['/', '\\']);
        let mut written = Vec::with_capacity(plan.len());
        let mut offset = 0usize;
        for (rel, len) in plan {
            let bytes = &payload[offset..offset + len];
            offset += len;

            let ws_rel = if dest_prefix.is_empty() {
                rel
            } else {
                format!("{dest_prefix}/{rel}")
            };
            // Route through `resolve` so a crafted entry path can't escape the
            // workspace root, even though the segments were validated above.
            let abs = self.resolve(&ws_rel)?;
            self.note_self_write(&abs);
            if let Some(parent) = abs.parent() {
                fs.create_dir_all(parent).map_err(|e| {
                    error!("WorkspaceState::import_dropped: create_dir_all failed parent={parent:?} err=\"{e}\"");
                    e
                })?;
            }
            fs.write_file(&abs, bytes).map_err(|e| {
                error!("WorkspaceState::import_dropped: write failed dst={abs:?} err=\"{e}\"");
                e
            })?;
            written.push(ws_rel);
        }

        let count = written.len();
        let destination = if dest_prefix.is_empty() {
            "the workspace root".to_string()
        } else {
            basename(dest_prefix).to_string()
        };
        self.snapshot_file_op(&format!(
            "Imported {count} file{} into {destination}",
            if count == 1 { "" } else { "s" }
        ));
        info!(
            "WorkspaceState::import_dropped: ok — {count} file(s) ({:.1}ms)",
            t.elapsed().as_secs_f64() * 1000.0
        );
        Ok(written)
    }

    /// Move an entire directory to a new location.
    pub fn move_folder(&self, src: &str, dst: &str) -> Result<(), String> {
        let t = Instant::now();
        let src_abs = self.resolve(src)?;
        let dst_abs = self.resolve(dst)?;
        let fs = self.working_fs()?;
        info!("WorkspaceState::move_folder: src={src_abs:?} dst={dst_abs:?}");
        // Claim both source and destination subtrees in O(1) before the rename
        // instead of recursively walking every file inside.
        self.self_writes.note_tree(&src_abs);
        self.self_writes.note_tree(&dst_abs);
        if let Some(parent) = dst_abs.parent() {
            fs.create_dir_all(parent).map_err(|e| {
                error!("WorkspaceState::move_folder: create_dir_all failed dst_parent={parent:?} err=\"{e}\"");
                e
            })?;
        }
        fs.rename(&src_abs, &dst_abs).map_err(|e| {
            error!(
                "WorkspaceState::move_folder: failed src={src_abs:?} dst={dst_abs:?} err=\"{e}\""
            );
            e
        })?;
        // Watcher events for both subtrees were suppressed by `note_tree`, so
        // evict any cached/shadowed world entries under the old and new paths.
        self.world.invalidate_dir_rel(&src.replace('\\', "/"));
        self.world.invalidate_dir_rel(&dst.replace('\\', "/"));
        self.update_main_file_path(&src_abs, &dst_abs, true)?;
        let message = if dirname(src) == dirname(dst) {
            format!("Renamed folder {} → {}", basename(src), basename(dst))
        } else {
            format!("Moved folder {} → {}", basename(src), dst)
        };
        self.snapshot_file_op(&message);
        info!(
            "WorkspaceState::move_folder: ok ({:.1}ms)",
            t.elapsed().as_secs_f64() * 1000.0
        );
        Ok(())
    }

    // ─── Link updates ──────────────────────────────────────────────────────

    /// Find the path literals the given moves broke, across every `.typ` file
    /// in the workspace. Read-only: nothing is written until
    /// [`Self::apply_link_updates`].
    ///
    /// `buffers` holds the open tabs' text keyed by workspace-relative path;
    /// it wins over disk, since an open tab is what the user is looking at and
    /// may hold unsaved edits.
    ///
    /// Cost: one walk plus one read per `.typ` file, but a file is only
    /// *parsed* when it moved or mentions the name of something that did —
    /// see [`links::MoveSet::may_reference`]. Runs on the async command pool
    /// and only after a rename, never on the edit or compile paths.
    pub fn plan_link_updates(
        &self,
        moves: &[links::PathMove],
        buffers: &HashMap<String, String>,
    ) -> Result<Vec<links::FileLinkUpdate>, String> {
        use rayon::prelude::*;

        self.require_workspace()?;
        let t = Instant::now();
        let root = self.root.read().clone().ok_or("No workspace open")?;
        let moves = links::MoveSet::new(moves);
        if moves.is_empty() {
            return Ok(Vec::new());
        }

        let mut paths: Vec<String> =
            crate::commands::search::collect_candidates(&root, &["typ".to_string()])
                .iter()
                .filter_map(|abs| abs.strip_prefix(&root).ok())
                .map(|rel| rel.to_string_lossy().replace('\\', "/"))
                .collect();
        let mut seen: std::collections::HashSet<String> = paths.iter().cloned().collect();
        for path in buffers.keys() {
            if path.ends_with(".typ") && seen.insert(path.clone()) {
                paths.push(path.clone());
            }
        }

        // Memoize `exists()` stat syscalls across all files in this pass.
        let exists_cache: RwLock<HashMap<String, bool>> = RwLock::new(HashMap::new());
        let exists = |rel: &str| {
            if let Some(&hit) = exists_cache.read().get(rel) {
                return hit;
            }
            let hit = root.join(rel).exists();
            exists_cache.write().insert(rel.to_string(), hit);
            hit
        };
        let mut updates: Vec<links::FileLinkUpdate> = paths
            .par_iter()
            .filter_map(|path| {
                let text: std::borrow::Cow<'_, str> = match buffers.get(path) {
                    Some(text) => std::borrow::Cow::Borrowed(text.as_str()),
                    None => std::borrow::Cow::Owned(std::fs::read_to_string(root.join(path)).ok()?),
                };
                let edits = links::plan_file(path, &text, &moves, exists);
                (!edits.is_empty()).then(|| links::FileLinkUpdate {
                    path: path.clone(),
                    edits: links::to_utf16_edits(&text, edits),
                })
            })
            .collect();
        updates.sort_by(|a, b| a.path.cmp(&b.path));

        info!(
            "WorkspaceState::plan_link_updates: {} file(s) scanned, {} to update ({:.1}ms)",
            paths.len(),
            updates.len(),
            t.elapsed().as_secs_f64() * 1000.0
        );
        Ok(updates)
    }

    /// Write planned link edits to files on disk — files *without* an open
    /// tab; the frontend applies the rest to its buffers so they stay
    /// undoable and keep any unsaved work.
    ///
    /// Every file is re-checked first: when it changed since the plan (the
    /// edits no longer line up with what is on disk) it is skipped whole and
    /// reported, never partially rewritten. The written files share one
    /// recompile and one restore point, so the timeline can undo the lot.
    pub fn apply_link_updates(
        &self,
        updates: &[links::FileLinkUpdate],
        message: &str,
    ) -> Result<LinkApplyOutcome, String> {
        self.require_workspace()?;
        let t = Instant::now();
        let fs = self.working_fs()?;
        let mut outcome = LinkApplyOutcome::default();

        for update in updates {
            let Ok(abs) = self.resolve(&update.path) else {
                outcome.skipped.push(update.path.clone());
                continue;
            };
            let next = std::fs::read_to_string(&abs)
                .ok()
                .and_then(|text| links::apply_edits(&text, &update.edits));
            let Some(next) = next else {
                warn!(
                    "WorkspaceState::apply_link_updates: {} changed since the plan; skipped",
                    update.path
                );
                outcome.skipped.push(update.path.clone());
                continue;
            };
            self.note_self_write(&abs);
            if let Err(e) = fs.write_file(&abs, next.as_bytes()) {
                error!(
                    "WorkspaceState::apply_link_updates: write failed path={:?} err=\"{e}\"",
                    update.path
                );
                outcome.skipped.push(update.path.clone());
                continue;
            }
            // The compiler may hold the old text parsed; a shadow (an open
            // buffer) still takes precedence over disk, as it should.
            if let Some(id) = self.world.path_to_id(&abs) {
                self.world.invalidate_file(id);
            }
            outcome.applied.push(update.path.clone());
        }

        if !outcome.applied.is_empty() {
            self.pipeline.request_compile(CompileReason::Save);
            self.snapshot_file_op(message);
        }
        info!(
            "WorkspaceState::apply_link_updates: {} written, {} skipped ({:.1}ms)",
            outcome.applied.len(),
            outcome.skipped.len(),
            t.elapsed().as_secs_f64() * 1000.0
        );
        Ok(outcome)
    }

    // ─── File tree ─────────────────────────────────────────────────────────

    /// Return a recursive listing of the workspace root suitable for the
    /// sidebar file tree component.
    pub fn get_file_tree(&self) -> Result<Vec<FileTreeEntry>, String> {
        if self.is_standalone() {
            let root = self.world.root();
            return Ok(self
                .world
                .document_dependencies()
                .into_iter()
                .filter_map(|path| {
                    let rel = path
                        .strip_prefix(&root)
                        .ok()?
                        .to_string_lossy()
                        .replace('\\', "/");
                    Some(FileTreeEntry {
                        name: basename(&rel).to_string(),
                        path: rel,
                        is_dir: false,
                        children: Vec::new(),
                    })
                })
                .collect());
        }
        let root = {
            let guard = self.root.read();
            guard
                .as_ref()
                .ok_or_else(|| {
                    error!("WorkspaceState::get_file_tree: no workspace open");
                    "No workspace open".to_string()
                })?
                .clone()
        };

        // Read through the working-tree accessor for the current root.
        let fs = self.vcs.working_tree_fs_for(&root);

        // Surface an unreadable root as an explicit error instead of silently
        // returning an empty tree, and reuse the root listing instead of
        // calling `fs.read_dir(&root)` twice.
        let root_entries = fs.read_dir(&root).map_err(|e| {
            error!("WorkspaceState::get_file_tree: cannot read root={root:?} err=\"{e}\"");
            format!("Cannot read workspace folder {}: {e}", root.display())
        })?;

        Ok(build_tree_from_entries(&root, root_entries))
    }
}

impl WorkspaceState {
    fn update_main_file_path(
        &self,
        src_abs: &Path,
        dst_abs: &Path,
        is_dir: bool,
    ) -> Result<(), String> {
        let current_main = self.main_file.read().clone();
        let Some(current_main) = current_main else {
            return Ok(());
        };

        let updated_main = if is_dir {
            rewrite_path_prefix(&current_main, src_abs, dst_abs)
        } else if current_main == src_abs {
            Some(dst_abs.to_path_buf())
        } else {
            None
        };

        let Some(updated_main) = updated_main else {
            return Ok(());
        };

        let root = self.root.read();
        let root = root
            .as_ref()
            .ok_or_else(|| "No workspace open".to_string())?;
        let relative = updated_main.strip_prefix(root).map_err(|_| {
            format!(
                "{} is not inside the workspace root",
                updated_main.display()
            )
        })?;

        let id = local_file_id(relative)
            .ok_or_else(|| format!("{} is not a valid virtual path", relative.display()))?;
        self.world.set_main(id);
        *self.main_file.write() = Some(updated_main.clone());
        store::set_workspace_main_file(&self.app_handle, root, &updated_main);
        self.pipeline.invalidate_cache();

        Ok(())
    }
}

// ─── Directory reading ────────────────────────────────────────────────────────

/// Directories never shown in the file tree and never descended into. Mirrors
/// the watcher's ignore list (`watcher::IGNORED_DIRS`) so the tree walk doesn't
/// spend time (and IPC payload) recursing through huge generated/dependency
/// folders. Dot-prefixed names (`.git`, `.typwriter`, `.svelte-kit`) are already
/// filtered separately; these are the non-dotfile cases.
const IGNORED_TREE_DIRS: &[&str] = &["node_modules", "target", "dist"];
const MAX_TREE_DEPTH: usize = 32;

fn is_ignored_tree_dir(name: &str) -> bool {
    IGNORED_TREE_DIRS
        .iter()
        .any(|ignored| name.eq_ignore_ascii_case(ignored))
}

fn build_tree_from_entries(
    root: &Path,
    entries: Vec<crate::vcs::fs::WorkingEntry>,
) -> Vec<FileTreeEntry> {
    use rayon::prelude::*;

    let mut result: Vec<FileTreeEntry> = entries
        .into_par_iter()
        .filter_map(|entry| {
            let name = entry.name;
            if name.starts_with('.') {
                return None;
            }
            let is_dir = entry.is_dir;
            if is_dir && is_ignored_tree_dir(&name) {
                return None;
            }
            let rel = entry.path.strip_prefix(root).ok()?;
            let path_str = rel.to_str()?.to_string();
            let children = if is_dir {
                read_dir_recursive(&crate::vcs::fs::LocalWorkingTreeFs, root, &entry.path, 1)
            } else {
                vec![]
            };
            Some(FileTreeEntry {
                name,
                path: path_str,
                is_dir,
                children,
            })
        })
        .collect();

    result.sort_by(|a, b| match (a.is_dir, b.is_dir) {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        _ => a.name.cmp(&b.name),
    });

    result
}

fn read_dir_recursive(
    fs: &dyn WorkingTreeFs,
    root: &Path,
    dir: &Path,
    depth: usize,
) -> Vec<FileTreeEntry> {
    if depth >= MAX_TREE_DEPTH {
        warn!("read_dir_recursive: depth limit reached dir={dir:?}");
        return vec![];
    }
    let entries = match fs.read_dir(dir) {
        Ok(entries) => entries,
        Err(err) => {
            warn!("read_dir_recursive: failed to read dir={dir:?} err=\"{err}\"");
            return vec![];
        }
    };

    let mut result: Vec<FileTreeEntry> = entries
        .into_iter()
        .filter_map(|entry| {
            let name = entry.name;
            // Skip hidden files/dirs (e.g. .git).
            if name.starts_with('.') {
                return None;
            }
            let is_dir = entry.is_dir;
            // Don't surface or descend into generated/dependency directories.
            if is_dir && is_ignored_tree_dir(&name) {
                return None;
            }
            let rel = entry.path.strip_prefix(root).ok()?;
            let path_str = rel.to_str()?.to_string();
            let children = if is_dir {
                read_dir_recursive(fs, root, &entry.path, depth + 1)
            } else {
                vec![]
            };
            Some(FileTreeEntry {
                name,
                path: path_str,
                is_dir,
                children,
            })
        })
        .collect();

    // Directories first, then files; both sorted alphabetically.
    result.sort_by(|a, b| match (a.is_dir, b.is_dir) {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        _ => a.name.cmp(&b.name),
    });

    result
}

fn rewrite_path_prefix(path: &Path, src_prefix: &Path, dst_prefix: &Path) -> Option<PathBuf> {
    let suffix = path.strip_prefix(src_prefix).ok()?;
    Some(dst_prefix.join(suffix))
}

/// Split a dropped entry's relative path into validated segments.
///
/// The frontend builds these from the names the webview reports for a drag-
/// and-drop, so they're untrusted: anything that could climb out of the
/// destination directory (`..`, a Windows drive prefix) is rejected outright
/// rather than normalized away.
fn drop_path_segments(path: &str) -> Result<Vec<String>, String> {
    let mut segments = Vec::new();
    for raw in path.split(['/', '\\']) {
        let segment = raw.trim();
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." || segment.contains(':') {
            return Err(format!("Refusing dropped path: {path}"));
        }
        segments.push(segment.to_string());
    }
    if segments.is_empty() {
        return Err(format!("Dropped entry has no file name: {path}"));
    }
    Ok(segments)
}

/// Pick a name inside `dest` that collides with neither an existing entry nor
/// one already claimed by this batch, suffixing ` (n)` before the extension the
/// way desktop file managers do.
fn free_name(fs: &dyn WorkingTreeFs, dest: &Path, name: &str, claimed: &[String]) -> String {
    // macOS and Windows are case-insensitive, so `claimed` is compared that way
    // too — `fs.exists` already answers for the real filesystem's rules.
    let taken = |candidate: &str| {
        fs.exists(&dest.join(candidate))
            || claimed.iter().any(|c| c.eq_ignore_ascii_case(candidate))
    };
    if !taken(name) {
        return name.to_string();
    }

    // Dotfiles (`.gitignore`) have no stem to suffix — treat the whole name as
    // the stem so they become `.gitignore (1)`.
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, Some(ext)),
        _ => (name, None),
    };
    for n in 1..10_000u32 {
        let candidate = match ext {
            Some(ext) => format!("{stem} ({n}).{ext}"),
            None => format!("{stem} ({n})"),
        };
        if !taken(&candidate) {
            return candidate;
        }
    }
    // 10k collisions on one name is pathological; fall back to a timestamp so
    // the drop still lands somewhere instead of failing.
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    match ext {
        Some(ext) => format!("{stem} ({unique}).{ext}"),
        None => format!("{stem} ({unique})"),
    }
}

/// Last path segment of a workspace-relative (forward- or back-slash) path,
/// used to build human-readable restore-point messages.
fn basename(path: &str) -> &str {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
}

/// Parent portion of a workspace-relative path, or `""` for a top-level entry.
/// Used to distinguish a rename (same parent) from a move (different parent).
fn dirname(path: &str) -> &str {
    let trimmed = path.trim_end_matches(['/', '\\']);
    match trimmed.rfind(['/', '\\']) {
        Some(idx) => &trimmed[..idx],
        None => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vcs::fs::WorkingEntry;
    use std::collections::HashSet;

    /// Only `exists` matters for the drop-name helpers; the rest of the trait
    /// is never reached from them.
    struct FakeFs {
        existing: HashSet<PathBuf>,
    }

    impl FakeFs {
        fn with(names: &[&str]) -> Self {
            Self {
                existing: names.iter().map(|n| PathBuf::from("/ws").join(n)).collect(),
            }
        }
    }

    impl WorkingTreeFs for FakeFs {
        fn read_dir(&self, _dir: &Path) -> Result<Vec<WorkingEntry>, String> {
            unimplemented!()
        }
        fn read_file(&self, _path: &Path) -> Result<Vec<u8>, String> {
            unimplemented!()
        }
        fn write_file(&self, _path: &Path, _bytes: &[u8]) -> Result<(), String> {
            unimplemented!()
        }
        fn create_dir_all(&self, _path: &Path) -> Result<(), String> {
            unimplemented!()
        }
        fn remove_file(&self, _path: &Path) -> Result<(), String> {
            unimplemented!()
        }
        fn remove_dir(&self, _path: &Path) -> Result<(), String> {
            unimplemented!()
        }
        fn exists(&self, path: &Path) -> bool {
            self.existing.contains(path)
        }
    }

    #[test]
    fn drop_path_segments_splits_on_either_separator() {
        assert_eq!(
            drop_path_segments("assets/logos\\mark.png").unwrap(),
            vec!["assets", "logos", "mark.png"]
        );
    }

    #[test]
    fn drop_path_segments_drops_noise_segments() {
        assert_eq!(
            drop_path_segments("./assets//mark.png").unwrap(),
            vec!["assets", "mark.png"]
        );
    }

    #[test]
    fn drop_path_segments_rejects_escapes() {
        assert!(drop_path_segments("../outside.png").is_err());
        assert!(drop_path_segments("assets/../../outside.png").is_err());
        assert!(drop_path_segments("C:/Windows/system.ini").is_err());
        assert!(drop_path_segments("   ").is_err());
    }

    #[test]
    fn free_name_keeps_an_unused_name() {
        let fs = FakeFs::with(&["other.png"]);
        assert_eq!(
            free_name(&fs, Path::new("/ws"), "logo.png", &[]),
            "logo.png"
        );
    }

    #[test]
    fn free_name_suffixes_before_the_extension() {
        let fs = FakeFs::with(&["logo.png", "logo (1).png"]);
        assert_eq!(
            free_name(&fs, Path::new("/ws"), "logo.png", &[]),
            "logo (2).png"
        );
    }

    #[test]
    fn free_name_suffixes_extensionless_names_whole() {
        let fs = FakeFs::with(&["assets", ".gitignore"]);
        assert_eq!(
            free_name(&fs, Path::new("/ws"), "assets", &[]),
            "assets (1)"
        );
        assert_eq!(
            free_name(&fs, Path::new("/ws"), ".gitignore", &[]),
            ".gitignore (1)"
        );
    }

    #[test]
    fn free_name_avoids_names_claimed_earlier_in_the_batch() {
        let fs = FakeFs::with(&["logo.png"]);
        let claimed = vec!["logo (1).png".to_string()];
        assert_eq!(
            free_name(&fs, Path::new("/ws"), "logo.png", &claimed),
            "logo (2).png"
        );
    }
}
