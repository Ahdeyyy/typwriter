// Tauri commands for the editor pane (shadow writes, completions, tooltips,
// go-to-definition), backed by typst-ide.

use std::{
    path::Path,
    sync::Arc,
    time::{Instant, SystemTime},
};

use ecow::EcoString;
use log::{debug, error, info, warn};
use parking_lot::RwLock;
use serde::Serialize;
use tauri::{Manager, State};
use typst::{
    foundations::Bytes,
    syntax::{package::PackageSpec, FileId, Side, Source},
    text::{Font, FontBook},
    utils::LazyHash,
    Library, World, WorldExt,
};
use typst_ide::IdeWorld;
use typst_layout::PagedDocument;

use crate::{
    compiler::{CompileReason, PreviewPipeline},
    vcs::{CommitTrigger, SnapshotPolicy, VcsState},
    workspace::WorkspaceState,
    world::EditorWorld,
};

/// Request-local IDE world with an optional main-file and source override.
/// Neither hover nor completion queries mutate the shared compiler world.
struct MainOverrideWorld<'a> {
    inner: &'a dyn IdeWorld,
    query_main: FileId,
    query_source: Option<Source>,
}

impl<'a> MainOverrideWorld<'a> {
    fn new(inner: &'a dyn IdeWorld, query_main: FileId) -> Self {
        Self {
            inner,
            query_main,
            query_source: None,
        }
    }

    // A request-local overlay keeps evaluation and cursor offsets tied to the
    // same live buffer without overwriting the compiler's throttled shadow.
    fn with_source(inner: &'a dyn IdeWorld, source: Source) -> Self {
        Self {
            inner,
            query_main: inner.main(),
            query_source: Some(source),
        }
    }
}

impl World for MainOverrideWorld<'_> {
    fn library(&self) -> &LazyHash<Library> {
        self.inner.library()
    }

    fn book(&self) -> &LazyHash<FontBook> {
        self.inner.book()
    }

    fn main(&self) -> FileId {
        self.query_main
    }

    fn source(&self, id: FileId) -> typst::diag::FileResult<Source> {
        if let Some(source) = &self.query_source {
            if source.id() == id {
                return Ok(source.clone());
            }
        }
        self.inner.source(id)
    }

    fn file(&self, id: FileId) -> typst::diag::FileResult<Bytes> {
        if let Some(source) = &self.query_source {
            if source.id() == id {
                return Ok(Bytes::from_string(source.text().to_owned()));
            }
        }
        self.inner.file(id)
    }

    fn font(&self, index: usize) -> Option<Font> {
        self.inner.font(index)
    }

    fn today(
        &self,
        offset: Option<typst::foundations::Duration>,
    ) -> Option<typst::foundations::Datetime> {
        self.inner.today(offset)
    }
}

impl IdeWorld for MainOverrideWorld<'_> {
    fn upcast(&self) -> &dyn World {
        self
    }

    fn packages(&self) -> &[(PackageSpec, Option<EcoString>)] {
        self.inner.packages()
    }

    fn files(&self) -> Vec<FileId> {
        self.inner.files()
    }
}

// ─── Serialisable IDE response types ─────────────────────────────────────────

#[derive(Serialize)]
pub struct CompletionItem {
    pub kind: String,
    pub label: String,
    pub apply: Option<String>,
    pub detail: Option<String>,
}

#[derive(Serialize)]
pub struct CompletionsResponse {
    /// Character offset at which the completion list should replace text.
    pub from: usize,
    pub completions: Vec<CompletionItem>,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TooltipResponse {
    Text { value: String },
    Code { text: String },
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum JumpResponse {
    /// Jump to a byte offset inside a source file.
    File {
        path: String,
        start_byte: usize,
        end_byte: usize,
    },
    Url {
        url: String,
    },
    Position {
        page: usize,
        x: f64,
        y: f64,
    },
}

/// What the filesystem knows about a file Typwriter can't render itself.
/// Every field is optional: metadata reads fail on broken links, revoked
/// permissions, and (for `created`) filesystems that simply don't record it.
#[derive(Serialize)]
pub struct FileMeta {
    /// Size on disk, in bytes.
    pub size: Option<u64>,
    /// Last modification time, in milliseconds since the Unix epoch.
    pub modified: Option<i64>,
    /// Creation time, in milliseconds since the Unix epoch.
    pub created: Option<i64>,
    /// Whether the file is marked read-only.
    pub readonly: Option<bool>,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FileContentResponse {
    Text {
        content: String,
    },
    Image {
        path: String,
        mime: String,
    },
    /// Nothing we can display — the tab shows a file-info card built from
    /// [`FileMeta`] instead, so opening a PDF or a zip still tells the user
    /// something about what they clicked.
    Unsupported {
        meta: FileMeta,
    },
}

/// Read the metadata behind a file-info card. Never fails: a file we can't
/// stat still gets a card, just an emptier one.
fn file_meta(path: &Path) -> FileMeta {
    let Ok(md) = std::fs::metadata(path) else {
        return FileMeta {
            size: None,
            modified: None,
            created: None,
            readonly: None,
        };
    };
    FileMeta {
        size: Some(md.len()),
        modified: md.modified().ok().and_then(unix_millis),
        created: md.created().ok().and_then(unix_millis),
        readonly: Some(md.permissions().readonly()),
    }
}

fn unix_millis(time: SystemTime) -> Option<i64> {
    time.duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_millis() as i64)
}

// ─── Commands ─────────────────────────────────────────────────────────────────

/// Read a file from disk and return its content.
/// Text files are returned as UTF-8 strings; image files are returned as paths
/// that the frontend can convert into Tauri asset URLs.
///
/// Reads route through the workspace's [`WorkingTreeFs`].
#[tauri::command(async)]
pub fn read_file(
    path: String,
    world: State<'_, Arc<EditorWorld>>,
    workspace: State<'_, Arc<WorkspaceState>>,
    vcs: State<'_, Arc<VcsState>>,
) -> Result<FileContentResponse, String> {
    let _session = world.session_gate.read();
    if workspace.is_standalone() {
        workspace.resolve_any(&path)?;
    }
    let t = Instant::now();
    info!("read_file: path={path:?}");

    let abs = Path::new(&path);
    let ext = abs
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    // Resolve the working-tree accessor for the current workspace root. An
    // empty root (no workspace open) maps to a plain std::fs accessor, since
    // `abs` is always an absolute path the local filesystem can serve directly.
    let root = workspace.root.read().clone().unwrap_or_default();
    let fs = vcs.working_tree_fs_for(&root);

    // Determine MIME type for image extensions
    let mime = match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "bmp" => Some("image/bmp"),
        "ico" => Some("image/x-icon"),
        "avif" => Some("image/avif"),
        "tiff" | "tif" => Some("image/tiff"),
        "svg" => Some("image/svg+xml"),
        _ => None,
    };

    if let Some(mime) = mime {
        // File associations can open documents outside $HOME. Grant only this
        // root-validated asset instead of widening the global protocol scope.
        if workspace.is_standalone() {
            workspace
                .app_handle
                .asset_protocol_scope()
                .allow_file(abs)
                .map_err(|e| format!("Cannot display document asset: {e}"))?;
        }
        // Return a path the frontend turns into an asset URL — cheap, and
        // avoids base64-bloating every image over IPC.
        let metadata = std::fs::metadata(abs).map_err(|e| {
            error!(
                "read_file: io error reading image metadata path={path:?} err=\"{e}\" ({:.1}ms)",
                t.elapsed().as_secs_f64() * 1000.0
            );
            e.to_string()
        })?;
        info!(
            "read_file: ok image mime={mime} bytes={} ({:.1}ms)",
            metadata.len(),
            t.elapsed().as_secs_f64() * 1000.0
        );
        return Ok(FileContentResponse::Image {
            path: abs.to_string_lossy().into_owned(),
            mime: mime.to_string(),
        });
    }

    // Check if it's a known text extension
    let is_text = matches!(
        ext.as_str(),
        // documents / data / config
        "typ" | "txt" | "md" | "markdown" | "rst" | "adoc" | "org" | "bib"
            | "tex" | "sty" | "cls" | "json" | "jsonc" | "json5" | "toml"
            | "yaml" | "yml" | "xml" | "csv" | "tsv" | "ini" | "cfg" | "conf"
            | "env" | "properties" | "log" | "lock" | "diff" | "patch"
            | "gitignore" | "gitattributes" | "editorconfig"
        // web
            | "html" | "htm" | "css" | "scss" | "sass" | "less" | "styl"
            | "js" | "mjs" | "cjs" | "ts" | "mts" | "cts" | "jsx" | "tsx"
            | "vue" | "svelte" | "astro" | "graphql" | "gql"
        // systems / general-purpose
            | "rs" | "c" | "h" | "cpp" | "hpp" | "cc" | "hh" | "cxx" | "hxx"
            | "cs" | "java" | "kt" | "kts" | "go" | "swift" | "m" | "mm"
            | "zig" | "d" | "nim" | "pas" | "asm" | "s"
        // scripting
            | "py" | "pyw" | "rb" | "php" | "pl" | "pm" | "lua" | "sh"
            | "bash" | "zsh" | "fish" | "ps1" | "psm1" | "psd1" | "bat"
            | "cmd" | "r" | "jl" | "tcl" | "groovy" | "gradle"
        // functional
            | "hs" | "ml" | "mli" | "fs" | "fsx" | "fsi" | "clj" | "cljs"
            | "cljc" | "edn" | "elm" | "erl" | "ex" | "exs" | "scala" | "sc"
            | "lisp" | "el" | "scm" | "rkt"
        // query / build / misc
            | "sql" | "proto" | "cmake" | "mk" | "dockerfile" | "nix" | "sol"
            | "vb" | "dart" | "v" | "sv" | "svh" | "vhd" | "vhdl"
    );

    if is_text {
        let bytes = fs.read_file(abs).map_err(|e| {
            error!(
                "read_file: io error reading text path={path:?} err=\"{e}\" ({:.1}ms)",
                t.elapsed().as_secs_f64() * 1000.0
            );
            e
        })?;
        let content = String::from_utf8(bytes).map_err(|e| {
            error!(
                "read_file: non-utf8 text path={path:?} err=\"{e}\" ({:.1}ms)",
                t.elapsed().as_secs_f64() * 1000.0
            );
            e.to_string()
        })?;
        info!(
            "read_file: ok text bytes={} ({:.1}ms)",
            content.len(),
            t.elapsed().as_secs_f64() * 1000.0
        );
        return Ok(FileContentResponse::Text { content });
    }

    // Known binary formats: don't bother sniffing the bytes.
    let is_binary = matches!(
        ext.as_str(),
        "pdf"
            | "zip"
            | "gz"
            | "tgz"
            | "bz2"
            | "xz"
            | "zst"
            | "7z"
            | "rar"
            | "tar"
            | "exe"
            | "dll"
            | "so"
            | "dylib"
            | "bin"
            | "wasm"
            | "class"
            | "jar"
            | "o"
            | "a"
            | "lib"
            | "obj"
            | "pdb"
            | "pyc"
            | "ttf"
            | "otf"
            | "woff"
            | "woff2"
            | "eot"
            | "mp3"
            | "wav"
            | "flac"
            | "ogg"
            | "m4a"
            | "mp4"
            | "mkv"
            | "mov"
            | "avi"
            | "webm"
            | "db"
            | "sqlite"
            | "sqlite3"
            | "heic"
            | "psd"
    );

    /// Unknown extension: sniff the bytes. Check file size BEFORE reading so
    /// clicking a large binary file (`.dat`, `.parquet`, `.iso`, etc.) never
    /// loads hundreds of megabytes into RAM only to discard it.
    const SNIFF_MAX_BYTES: u64 = 8 * 1024 * 1024;
    if !is_binary {
        let within_limit = std::fs::metadata(abs)
            .map(|m| m.len() <= SNIFF_MAX_BYTES)
            .unwrap_or(false);
        if within_limit {
            if let Ok(bytes) = fs.read_file(abs) {
                let has_nul = bytes.iter().take(8192).any(|&b| b == 0);
                if (bytes.len() as u64) <= SNIFF_MAX_BYTES && !has_nul {
                    if let Ok(content) = String::from_utf8(bytes) {
                        info!(
                            "read_file: ok sniffed text ext={ext:?} bytes={} ({:.1}ms)",
                            content.len(),
                            t.elapsed().as_secs_f64() * 1000.0
                        );
                        return Ok(FileContentResponse::Text { content });
                    }
                }
            }
        }
    }

    info!(
        "read_file: ok unsupported ext ext={ext:?} ({:.1}ms)",
        t.elapsed().as_secs_f64() * 1000.0
    );
    Ok(FileContentResponse::Unsupported {
        meta: file_meta(abs),
    })
}

/// Show a workspace file in the OS file manager (Explorer / Finder / the
/// desktop's default), selected.
///
/// Handing a path to the system shell is a capability, so the workspace root —
/// not the caller — decides what's reachable: the path is resolved through
/// [`WorkspaceState::resolve_any`], which rejects anything outside the open
/// workspace. That's also why this lives in Rust rather than calling the
/// opener plugin from the frontend, where the permission scope would have to be
/// widened to every path on disk.
#[tauri::command(async)]
pub fn reveal_file_in_manager(
    path: String,
    workspace: State<'_, Arc<WorkspaceState>>,
) -> Result<(), String> {
    let abs = workspace.resolve_any(&path)?;
    info!("reveal_file_in_manager: abs={abs:?}");
    tauri_plugin_opener::reveal_item_in_dir(&abs).map_err(|e| {
        error!("reveal_file_in_manager: failed abs={abs:?} err=\"{e}\"");
        e.to_string()
    })
}

/// Open a workspace file in whatever application the OS associates with it.
/// Same workspace-root guard as [`reveal_file_in_manager`].
#[tauri::command(async)]
pub fn open_file_externally(
    path: String,
    workspace: State<'_, Arc<WorkspaceState>>,
) -> Result<(), String> {
    let abs = workspace.resolve_any(&path)?;
    info!("open_file_externally: abs={abs:?}");
    tauri_plugin_opener::open_path(&abs, None::<&str>).map_err(|e| {
        error!("open_file_externally: failed abs={abs:?} err=\"{e}\"");
        e.to_string()
    })
}

/// Called on every keystroke.  Writes to the in-memory shadow buffer so the
/// next compile sees the new content.  Does NOT write to disk — call
/// `save_file` explicitly for that.
///
/// Runs off the main thread (`async`), which means two writes for the same file
/// can be in flight simultaneously. `version` is the frontend's monotonic write
/// counter and orders them: a write older than the last one applied is dropped.
#[tauri::command(async)]
pub fn update_file_content(
    path: String,
    content: String,
    version: u64,
    world: State<'_, Arc<EditorWorld>>,
) -> Result<(), String> {
    let _session = world.session_gate.read();
    let t = Instant::now();
    debug!(
        "update_file_content: path={path:?} content_bytes={}",
        content.len()
    );

    let abs = Path::new(&path);
    let id = world.path_to_id(abs).ok_or_else(|| {
        let e = "Could not resolve file path to a FileId";
        error!(
            "update_file_content: err=\"{e}\" ({:.1}ms) path={path:?}",
            t.elapsed().as_secs_f64() * 1000.0
        );
        e.to_string()
    })?;
    if !world.shadow_write(id, content, version) {
        debug!("update_file_content: dropped stale write version={version} path={path:?}");
        return Ok(());
    }
    debug!(
        "update_file_content: ok ({:.1}ms)",
        t.elapsed().as_secs_f64() * 1000.0
    );
    Ok(())
}

/// Persist the current editor content to disk.
/// Called explicitly by the frontend (e.g. on Ctrl+S).
#[tauri::command(async)]
pub fn save_file(
    path: String,
    content: String,
    world: State<'_, Arc<EditorWorld>>,
    workspace: State<'_, Arc<WorkspaceState>>,
    pipeline: State<'_, Arc<PreviewPipeline>>,
    vcs: State<'_, Arc<VcsState>>,
    snapshot_policy: State<'_, Arc<RwLock<SnapshotPolicy>>>,
) -> Result<(), String> {
    let _session = world.session_gate.read();
    if workspace.is_standalone() {
        workspace.resolve_any(&path)?;
    }
    let t = Instant::now();
    info!("save_file: path={path:?} content_bytes={}", content.len());

    let abs = Path::new(&path);
    let id = world.path_to_id(abs).ok_or_else(|| {
        let e = "Could not resolve file path to a FileId";
        error!(
            "save_file: err=\"{e}\" ({:.1}ms) path={path:?}",
            t.elapsed().as_secs_f64() * 1000.0
        );
        e.to_string()
    })?;

    // Tell the watcher this write is ours *before* it happens, so the events it
    // generates are already claimable by the time they arrive. Saving cannot
    // change the shape of the file tree, and the compile is scheduled below —
    // letting the watcher react would only throw away the parse tree
    // `shadow_commit` keeps and force a full workspace re-walk in the frontend.
    workspace.note_self_write(abs);

    // Write through the working-tree accessor for the current workspace root.
    let root = workspace.root.read().clone().unwrap_or_default();
    vcs.working_tree_fs_for(&root)
        .write_file(abs, content.as_bytes())
        .map_err(|e| {
            error!(
                "save_file: io error path={path:?} err=\"{e}\" ({:.1}ms)",
                t.elapsed().as_secs_f64() * 1000.0
            );
            e
        })?;

    // Disk now matches the editor content, so the shadow override is no longer
    // needed. `shadow_commit` keeps/updates the parsed tree in sync with the
    // exact saved bytes and evicts `file_cache` for non-`.typ` assets.
    world.shadow_commit(id, &content);

    if workspace.should_generate_thumbnail_for(abs) {
        workspace.inner().spawn_generate_thumbnail(None);
    }

    // Queue a restore point. The snapshot is taken off this thread — saving
    // must not wait on a walk of the whole workspace — and is a no-op when
    // the working tree still matches HEAD (e.g. user hit save without edits).
    let file_label = abs
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| path.clone());
    let policy = snapshot_policy.read().clone();
    vcs.request_auto_snapshot(CommitTrigger::Save, &format!("Saved {file_label}"), &policy);

    pipeline.request_compile(CompileReason::Save);

    info!(
        "save_file: ok ({:.1}ms)",
        t.elapsed().as_secs_f64() * 1000.0
    );
    Ok(())
}

/// Remove the shadow override for a file (e.g. after discarding unsaved edits).
///
/// Treated as best-effort cleanup: if the path can no longer be resolved to a
/// FileId (e.g. because the workspace root has changed under us), we just log
/// and return Ok — the shadow has nothing to do anyway.
#[tauri::command(async)]
pub fn discard_shadow(path: String, world: State<'_, Arc<EditorWorld>>) -> Result<(), String> {
    let _session = world.session_gate.read();
    let t = Instant::now();
    info!("discard_shadow: path={path:?}");

    let abs = Path::new(&path);
    let Some(id) = world.path_to_id(abs) else {
        warn!(
            "discard_shadow: path outside workspace root, skipping ({:.1}ms) path={path:?}",
            t.elapsed().as_secs_f64() * 1000.0
        );
        return Ok(());
    };
    world.shadow_remove(id);
    info!(
        "discard_shadow: ok ({:.1}ms)",
        t.elapsed().as_secs_f64() * 1000.0
    );
    Ok(())
}

/// Whether it is safe to run `typst_ide` against the shared world yet.
///
/// Fonts load lazily; until they land `World::book()` serves an empty fallback.
/// comemo's memo cache is process-global, so IDE work done in that window
/// records the empty book into constraints that the compile worker (which does
/// wait for fonts) then contradicts, tripping comemo's impurity panic — fatal
/// in a synchronous command, which on Windows runs inside a WebView2 COM
/// callback that may not unwind.
///
/// Callers degrade to an empty result for the second or so a font search takes.
fn ide_world_ready(world: &Arc<EditorWorld>) -> bool {
    world.ensure_fonts_loading();
    if world.fonts_ready() {
        return true;
    }
    debug!("typst-ide: skipped — fonts still loading");
    false
}

/// Auto-complete at a UTF-16 cursor offset in the request's live source text.
///
/// `explicit` is `true` when the user explicitly requested completions
/// (Ctrl+Space) and `false` when triggered automatically after typing a
/// character.
#[tauri::command(async)]
pub fn get_completions(
    path: String,
    cursor: usize,
    explicit: bool,
    text: String,
    world: State<'_, Arc<EditorWorld>>,
    pipeline: State<'_, Arc<PreviewPipeline>>,
) -> Result<CompletionsResponse, String> {
    let _session = world.session_gate.read();
    let t = Instant::now();
    debug!("get_completions: path={path:?} cursor={cursor} explicit={explicit}");

    if !ide_world_ready(world.inner()) {
        return Ok(CompletionsResponse {
            from: cursor,
            completions: Vec::new(),
        });
    }

    let abs = Path::new(&path);
    let id = world.path_to_id(abs).ok_or_else(|| {
        let e = "Could not resolve file path";
        error!(
            "get_completions: err=\"{e}\" ({:.1}ms) path={path:?}",
            t.elapsed().as_secs_f64() * 1000.0
        );
        e.to_string()
    })?;

    // Reuse the world's cached `Source` incrementally instead of `Source::new`:
    // when unchanged (the common case right after `update_file_content`),
    // `source.replace(&text)` is a no-op; when slightly ahead, it reparses only
    // the edited range and preserves span IDs so comemo memoization stays hot.
    let source = match world.source(id) {
        Ok(mut cached) => {
            if cached.text() != text {
                cached.replace(&text);
            }
            cached
        }
        Err(_) => Source::new(id, text),
    };
    let query_world = MainOverrideWorld::with_source(&**world, source.clone());

    let text = source.text();
    let byte_cursor = utf16_to_byte(text, cursor);

    // Clone the Arc out of the mutex so the lock is released before the
    // (potentially long) IDE traversal — keeps concurrent click/hover
    // handlers from blocking on us.
    let doc = pipeline.last_document.lock().clone();
    let doc_ref: Option<&PagedDocument> = doc.as_deref();

    let result = typst_ide::autocomplete(&query_world, doc_ref, &source, byte_cursor, explicit);

    match result {
        Some((from, items)) => {
            let count = items.len();
            let response = CompletionsResponse {
                from: byte_to_utf16(text, from),
                completions: items
                    .into_iter()
                    .map(|c| CompletionItem {
                        kind: format!("{:?}", c.kind),
                        label: c.label.to_string(),
                        apply: c.apply.map(|a| a.to_string()),
                        detail: c.detail.map(|d| d.to_string()),
                    })
                    .collect(),
            };
            debug!(
                "get_completions: ok — {count} items from={from} ({:.1}ms)",
                t.elapsed().as_secs_f64() * 1000.0
            );
            Ok(response)
        }
        None => {
            debug!(
                "get_completions: ok ��� no completions ({:.1}ms)",
                t.elapsed().as_secs_f64() * 1000.0
            );
            Ok(CompletionsResponse {
                from: cursor, // already in UTF-16 units (passthrough)
                completions: vec![],
            })
        }
    }
}

/// Return a hover tooltip for the symbol at `cursor` bytes into the source.
#[tauri::command(async)]
pub fn get_tooltip(
    path: String,
    cursor: usize,
    world: State<'_, Arc<EditorWorld>>,
    pipeline: State<'_, Arc<PreviewPipeline>>,
) -> Result<Option<TooltipResponse>, String> {
    let _session = world.session_gate.read();
    let t = Instant::now();
    debug!("get_tooltip: path={path:?} cursor={cursor}");

    if !ide_world_ready(world.inner()) {
        return Ok(None);
    }

    let abs = Path::new(&path);
    let id = world.path_to_id(abs).ok_or_else(|| {
        let e = "Could not resolve file path";
        error!(
            "get_tooltip: err=\"{e}\" ({:.1}ms) path={path:?}",
            t.elapsed().as_secs_f64() * 1000.0
        );
        e.to_string()
    })?;

    let source = world.source(id).map_err(|e| {
        error!(
            "get_tooltip: source error path={path:?} err=\"{e}\" ({:.1}ms)",
            t.elapsed().as_secs_f64() * 1000.0
        );
        e.to_string()
    })?;

    let byte_cursor = utf16_to_byte(source.text(), cursor);

    let doc = pipeline.last_document.lock().clone();
    let doc_ref: Option<&PagedDocument> = doc.as_deref();

    // Try against the latest compiled document first, then document-agnostic.
    // Skip redundant `None` calls when `doc_ref` is already `None` (saves half
    // the traversals on hover misses while a document has errors).
    let mut tooltip = typst_ide::tooltip(&**world, doc_ref, &source, byte_cursor, Side::Before);
    if tooltip.is_none() && doc_ref.is_some() {
        tooltip = typst_ide::tooltip(
            &**world,
            None::<&PagedDocument>,
            &source,
            byte_cursor,
            Side::Before,
        );
    }
    if tooltip.is_none() {
        tooltip = typst_ide::tooltip(&**world, doc_ref, &source, byte_cursor, Side::After);
    }
    if tooltip.is_none() && doc_ref.is_some() {
        tooltip = typst_ide::tooltip(
            &**world,
            None::<&PagedDocument>,
            &source,
            byte_cursor,
            Side::After,
        );
    }

    // If still unresolved and this is not the configured main file, retry with
    // an override world where `main()` points to the queried file.
    if tooltip.is_none() && id != world.main() {
        let local_world = MainOverrideWorld::new(&**world, id);
        tooltip = typst_ide::tooltip(
            &local_world,
            None::<&PagedDocument>,
            &source,
            byte_cursor,
            Side::Before,
        )
        .or_else(|| {
            typst_ide::tooltip(
                &local_world,
                None::<&PagedDocument>,
                &source,
                byte_cursor,
                Side::After,
            )
        });
    }
    let found = tooltip.is_some();
    debug!(
        "get_tooltip: ok found={found} ({:.1}ms)",
        t.elapsed().as_secs_f64() * 1000.0
    );

    Ok(tooltip.map(|t| match t {
        typst_ide::Tooltip::Text(s) => TooltipResponse::Text {
            value: s.to_string(),
        },
        typst_ide::Tooltip::Code(code) => TooltipResponse::Code {
            text: code.to_string(),
        },
    }))
}

/// Return the definition location for the symbol at `cursor` bytes into the
/// source.  Returns `null` when the definition is in the standard library or
/// cannot be resolved to a file position.
#[tauri::command(async)]
pub fn get_definitions(
    path: String,
    cursor: usize,
    world: State<'_, Arc<EditorWorld>>,
    pipeline: State<'_, Arc<PreviewPipeline>>,
) -> Result<Option<JumpResponse>, String> {
    let _session = world.session_gate.read();
    let t = Instant::now();
    debug!("get_definitions: path={path:?} cursor={cursor}");

    if !ide_world_ready(world.inner()) {
        return Ok(None);
    }

    let abs = Path::new(&path);
    let id = world.path_to_id(abs).ok_or_else(|| {
        let e = "Could not resolve file path";
        error!(
            "get_definitions: err=\"{e}\" ({:.1}ms) path={path:?}",
            t.elapsed().as_secs_f64() * 1000.0
        );
        e.to_string()
    })?;

    let source = world.source(id).map_err(|e| {
        error!(
            "get_definitions: source error path={path:?} err=\"{e}\" ({:.1}ms)",
            t.elapsed().as_secs_f64() * 1000.0
        );
        e.to_string()
    })?;

    let byte_cursor = utf16_to_byte(source.text(), cursor);

    let doc = pipeline.last_document.lock().clone();
    let doc_ref: Option<&PagedDocument> = doc.as_deref();

    let def = typst_ide::definition(&**world, doc_ref, &source, byte_cursor, Side::Before);
    let result = def.and_then(|d| serialize_definition(&d, &**world));
    let found = result.is_some();
    debug!(
        "get_definitions: ok found={found} ({:.1}ms)",
        t.elapsed().as_secs_f64() * 1000.0
    );
    Ok(result)
}

// ─── Offset conversion ───────────────────────────────────────────────────────
//
// The frontend (CodeMirror) counts positions as UTF-16 code units, while
// Typst internally uses UTF-8 byte offsets. These helpers bridge the two at
// the IPC boundary so every offset crossing Tauri is in UTF-16 units.

/// Convert a UTF-8 byte offset to a UTF-16 code unit offset.
pub(crate) fn byte_to_utf16(text: &str, byte_offset: usize) -> usize {
    let mut clamped = byte_offset.min(text.len());
    while clamped > 0 && !text.is_char_boundary(clamped) {
        clamped -= 1;
    }
    // Fast path. In all-ASCII text one byte is one UTF-16 code unit, so the
    // offset is already correct. `is_ascii` is vectorised, where the
    // `encode_utf16` walk below is a per-character loop -- and Typst sources
    // are overwhelmingly ASCII, so this is the case that actually runs. Both
    // branches return the same answer; only the cost differs.
    if text.as_bytes()[..clamped].is_ascii() {
        return clamped;
    }
    text[..clamped].encode_utf16().count()
}

/// Convert a UTF-16 code unit offset to a UTF-8 byte offset.
pub(crate) fn utf16_to_byte(text: &str, utf16_offset: usize) -> usize {
    // Fast path: see `byte_to_utf16`. Checking only the prefix we would return
    // is enough -- if every byte up to there is ASCII, no earlier character
    // could have occupied more than one UTF-16 unit.
    if utf16_offset <= text.len() && text.as_bytes()[..utf16_offset].is_ascii() {
        return utf16_offset;
    }
    let mut utf16_count = 0usize;
    for (byte_idx, ch) in text.char_indices() {
        if utf16_count >= utf16_offset {
            return byte_idx;
        }
        utf16_count += ch.len_utf16();
    }
    text.len()
}

// ─── Helpers ─────────────────────────────────────────────────────────────────

/// Serialise a `typst_ide::Jump` to our IPC-safe `JumpResponse` type.
/// Byte offsets are converted to UTF-16 code unit offsets for the frontend.
pub(crate) fn serialize_jump(jump: &typst_ide::Jump, world: &EditorWorld) -> JumpResponse {
    match jump {
        typst_ide::Jump::File(id, offset) => {
            let path = world
                .id_to_path(*id)
                .ok()
                .and_then(|p| p.to_str().map(String::from))
                .unwrap_or_default();
            let utf16_offset = world
                .source(*id)
                .map(|src| byte_to_utf16(src.text(), *offset))
                .unwrap_or(*offset);
            JumpResponse::File {
                path,
                start_byte: utf16_offset,
                end_byte: utf16_offset,
            }
        }
        typst_ide::Jump::Url(url) => JumpResponse::Url {
            url: url.to_string(),
        },
        typst_ide::Jump::Position(pos) => JumpResponse::Position {
            page: pos.page.get() - 1, // 1-based → 0-based
            x: pos.point.x.to_pt(),
            y: pos.point.y.to_pt(),
        },
    }
}

/// Serialise a `typst_ide::Definition` to our IPC-safe `JumpResponse` type.
/// Returns `None` for standard-library definitions that have no source file.
pub(crate) fn serialize_definition(
    def: &typst_ide::Definition,
    world: &EditorWorld,
) -> Option<JumpResponse> {
    match def {
        typst_ide::Definition::Span(span) => {
            let id = span.id()?;
            let source = world.source(id).ok()?;
            let range = world.range(*span)?;
            let text = source.text();
            let path = world
                .id_to_path(id)
                .ok()
                .and_then(|p| p.to_str().map(String::from))
                .unwrap_or_default();
            Some(JumpResponse::File {
                path,
                start_byte: byte_to_utf16(text, range.start),
                end_byte: byte_to_utf16(text, range.end),
            })
        }
        // New in 0.15: the definition is an entire included/imported file.
        // Jump to its start.
        typst_ide::Definition::File(id) => {
            let path = world
                .id_to_path(*id)
                .ok()
                .and_then(|p| p.to_str().map(String::from))
                .unwrap_or_default();
            Some(JumpResponse::File {
                path,
                start_byte: 0,
                end_byte: 0,
            })
        }
        typst_ide::Definition::Std(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use typst::LibraryExt;

    struct CompletionTestWorld {
        source: Source,
        library: LazyHash<Library>,
        book: LazyHash<FontBook>,
    }

    impl CompletionTestWorld {
        fn new(text: &str) -> Self {
            Self {
                source: Source::detached(text),
                library: LazyHash::new(Library::default()),
                book: LazyHash::new(FontBook::new()),
            }
        }
    }

    impl World for CompletionTestWorld {
        fn library(&self) -> &LazyHash<Library> {
            &self.library
        }
        fn book(&self) -> &LazyHash<FontBook> {
            &self.book
        }
        fn main(&self) -> FileId {
            self.source.id()
        }
        fn source(&self, _id: FileId) -> typst::diag::FileResult<Source> {
            Ok(self.source.clone())
        }
        fn file(&self, _id: FileId) -> typst::diag::FileResult<Bytes> {
            Ok(Bytes::from_string(self.source.text().to_owned()))
        }
        fn font(&self, _index: usize) -> Option<Font> {
            None
        }
        fn today(
            &self,
            _offset: Option<typst::foundations::Duration>,
        ) -> Option<typst::foundations::Datetime> {
            None
        }
    }

    impl IdeWorld for CompletionTestWorld {
        fn upcast(&self) -> &dyn World {
            self
        }
    }

    #[test]
    fn completion_overlay_uses_live_source_without_changing_shared_buffer() {
        let shared = CompletionTestWorld::new("#let old = 1\n#ol");
        let live = Source::new(shared.main(), "#let current = 1\n#cur".into());
        let query = MainOverrideWorld::with_source(&shared, live.clone());
        assert_eq!(
            query.source(live.id()).expect("live source").text(),
            live.text()
        );
        assert_eq!(
            query.file(live.id()).expect("live bytes").as_slice(),
            live.text().as_bytes()
        );
        assert_eq!(shared.source.text(), "#let old = 1\n#ol");
        let (_, items) = typst_ide::autocomplete(
            &query,
            None::<&PagedDocument>,
            &live,
            live.text().len(),
            false,
        )
        .expect("local binding completions");
        assert!(items.iter().any(|item| item.label == "current"));
        assert!(!items.iter().any(|item| item.label == "old"));
    }

    #[test]
    fn semantic_completions_follow_argument_types_in_the_live_buffer() {
        let shared = CompletionTestWorld::new("#set text(font: \"stale\")");
        for (text, expected) in [
            ("#set par(justify: )", "true"),
            ("#set text(weight: )", "\"bold\""),
            ("#set text(style: )", "\"italic\""),
        ] {
            let live = Source::new(shared.main(), text.into());
            let query = MainOverrideWorld::with_source(&shared, live.clone());
            let (_, items) = typst_ide::autocomplete(
                &query,
                None::<&PagedDocument>,
                &live,
                text.len() - 1,
                false,
            )
            .expect("argument value completions");
            assert!(
                items.iter().any(|item| item.label == expected),
                "missing {expected} for {text}"
            );
        }
    }

    // ─── ASCII fast path ────────────────────────────────────────────────────
    //
    // `byte_to_utf16` / `utf16_to_byte` short-circuit when the relevant prefix
    // is ASCII. That branch must be indistinguishable from the general walk —
    // an offset that disagrees by one silently corrupts completion anchors,
    // hover targets and click-to-source jumps. These compare the two directly.

    /// The general algorithm, with no fast path — the oracle.
    fn reference_byte_to_utf16(text: &str, byte_offset: usize) -> usize {
        let clamped = byte_offset.min(text.len());
        text[..clamped].encode_utf16().count()
    }

    fn reference_utf16_to_byte(text: &str, utf16_offset: usize) -> usize {
        let mut utf16_count = 0usize;
        for (byte_idx, ch) in text.char_indices() {
            if utf16_count >= utf16_offset {
                return byte_idx;
            }
            utf16_count += ch.len_utf16();
        }
        text.len()
    }

    /// Inputs chosen so the fast path fires, fires partially, and never fires.
    const SAMPLES: &[&str] = &[
        "",
        "a",
        "= Heading

Plain ASCII body text.
",
        "aeb",
        "aéb",
        "a😀b",
        "café — naïve
",
        "= Überschrift

Deutscher Text mit Umlauten: äöüß
",
        "ASCII prefix then 😀 an emoji then more ASCII",
        "日本語のテキスト",
        "mixed 😀 ünïcode ASCII tail",
    ];

    #[test]
    fn byte_to_utf16_fast_path_matches_the_general_walk() {
        for text in SAMPLES {
            for offset in 0..=text.len() + 2 {
                // Only byte offsets on a character boundary are meaningful.
                if offset <= text.len() && !text.is_char_boundary(offset) {
                    continue;
                }
                assert_eq!(
                    byte_to_utf16(text, offset),
                    reference_byte_to_utf16(text, offset),
                    "byte_to_utf16 disagreed at offset {offset} in {text:?}",
                );
            }
        }
    }

    #[test]
    fn utf16_to_byte_fast_path_matches_the_general_walk() {
        for text in SAMPLES {
            let units = text.encode_utf16().count();
            for offset in 0..=units + 2 {
                assert_eq!(
                    utf16_to_byte(text, offset),
                    reference_utf16_to_byte(text, offset),
                    "utf16_to_byte disagreed at offset {offset} in {text:?}",
                );
            }
        }
    }

    #[test]
    fn conversions_round_trip_on_character_boundaries() {
        for text in SAMPLES {
            for offset in 0..=text.len() {
                if !text.is_char_boundary(offset) {
                    continue;
                }
                assert_eq!(
                    utf16_to_byte(text, byte_to_utf16(text, offset)),
                    offset,
                    "round trip failed at byte {offset} in {text:?}",
                );
            }
        }
    }

    #[test]
    fn non_ascii_before_the_offset_defeats_the_fast_path_correctly() {
        // The regression that a naive fast path would introduce: an offset
        // *after* a multi-byte character must not be returned unchanged.
        let text = "é abcdef";
        // "é" is 2 bytes / 1 unit, so byte 8 is unit 7 — not 8.
        assert_eq!(byte_to_utf16(text, 8), 7);
        assert_eq!(utf16_to_byte(text, 7), 8);
    }
}
