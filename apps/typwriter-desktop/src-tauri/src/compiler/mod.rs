// PreviewPipeline orchestrates the full compile -> diff -> render -> emit cycle.
//
// Only pages whose frame content actually changed between two consecutive
// compilations are re-rendered. All other pages are either served from the
// PageCache (keyed by content hash, not index) or do nothing.

mod cache;
mod compile;
mod diff;
mod disk_cache;
mod page_diff;
mod render;
mod snapshot_world;

pub use cache::{key_to_path, parse_key, parse_svg_key, zoom_to_bucket, PageCacheKey};
pub use compile::{
    collect_workspace_diagnostics, compile_document, dedup_merge, CompileOutput,
    SerializedDiagnostic, WorkspaceDiagCache,
};
pub use diff::{fingerprint_page, fingerprint_pages, PageFingerprint};
pub use disk_cache::{open_default as open_disk_cache, DiskCache, ParsedManifest};
pub use page_diff::{PageDiffEngine, PageDiffSide};
pub use render::{namespace_svg_ids, render_page, render_page_svg};

use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc,
    },
    thread,
    time::Instant,
};

use log::{error, info, warn};
use parking_lot::{Mutex, RwLock};

use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::vcs::{CommitTrigger, SnapshotPolicy, VcsState};
use crate::workspace::WorkspaceState;
use crate::world::EditorWorld;
use cache::PageCache;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use lru::LruCache;
use typst_layout::PagedDocument;

/// Inline SVG payload for a single page, used by presentation mode to animate
/// slides and `<g data-typst-label="...">` elements directly in the DOM.
#[derive(Serialize, Clone, Debug)]
pub struct PageSvgResponse {
    pub page: usize,
    pub fingerprint: String,
    pub svg: String,
    pub width_pt: f64,
    pub height_pt: f64,
}

const SVG_CACHE_CAPACITY: usize = 256;

// IPC payloads

#[derive(Serialize, Clone)]
struct DiagnosticsPayload {
    errors: Vec<SerializedDiagnostic>,
    warnings: Vec<SerializedDiagnostic>,
}

#[derive(Serialize, Clone)]
struct TotalPagesPayload {
    count: usize,
}

#[derive(Serialize, Clone)]
struct PageUpdatedPayload {
    index: usize,
    // URL path component (`{fp_hex}-{zoom_bucket}`). The webview fetches the
    // PNG bytes from `previewimg://localhost/{path}.png`, which keeps the IPC
    // event tiny and lets the browser cache by URL. The field name is
    // historical — preserved so the frontend payload type doesn't change.
    fingerprint: String,
}

#[derive(Serialize, Clone)]
struct PageRemovedPayload {
    index: usize,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CompileReason {
    Typing,
    Save,
    Watcher,
    Explicit,
    MainFile,
    Zoom,
}

impl Default for CompileReason {
    fn default() -> Self {
        Self::Explicit
    }
}

/// Whether a compile of this `reason` should recompute the whole-workspace
/// ("extra") diagnostics. Only reasons that can change *other* files' contents
/// or reachability warrant the (expensive) full walk; `Typing`/`Zoom` reuse the
/// cached extras since they only affect the main compile, which is fully
/// re-diagnosed anyway. Exhaustive `match` (no wildcard) so a new variant forces
/// an explicit decision here.
fn refreshes_workspace_diags(reason: CompileReason) -> bool {
    match reason {
        CompileReason::Save
        | CompileReason::Watcher
        | CompileReason::Explicit
        | CompileReason::MainFile => true,
        CompileReason::Typing | CompileReason::Zoom => false,
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug)]
#[serde(rename_all = "snake_case")]
enum CompileStatus {
    Started,
    Idle,
}

#[derive(Serialize, Clone, Copy, Debug)]
struct CompileStatePayload {
    status: CompileStatus,
    revision: u64,
    reason: CompileReason,
    /// The pages currently on screen come from an older compile because the
    /// most recent one produced no document. Carried on every state event
    /// (including `Started`, since a recompile doesn't un-stale the render
    /// until it succeeds) so any window can label the preview without
    /// listening to diagnostics — the popout never initializes that store.
    stale: bool,
}

// Export config types

#[derive(serde::Deserialize, Serialize, Clone, Debug)]
pub struct PdfExportConfig {
    pub path: String,
    pub title: Option<String>,
    pub author: Option<String>,
    // PDF standard identifier: "1.7", "a-2b", etc. None means default (1.7).
    pub pdf_standard: Option<String>,
    // When true, stamp the PDF with the current local date as the creation
    // timestamp (used only if the document's `set document(date: ..)` is auto).
    pub include_date: Option<bool>,
    // When true, write a human-readable (uncompressed) PDF. Defaults to false,
    // which produces a smaller, space-optimized file (Typst 0.15 default).
    pub pretty: Option<bool>,
}

#[derive(serde::Deserialize, Serialize, Clone, Debug)]
pub struct PngExportConfig {
    pub dir: String,
    // Pixels per point. 1.0 -> 72 dpi, 2.0 -> 144 dpi (retina).
    pub scale: Option<f32>,
    pub prefix: Option<String>,
    // Page range string like "1-3, 5, 7-9". None means all pages.
    pub page_range: Option<String>,
}

#[derive(serde::Deserialize, Serialize, Clone, Debug)]
pub struct SvgExportConfig {
    pub dir: String,
    pub prefix: Option<String>,
    // Page range string like "1-3, 5, 7-9". None means all pages.
    pub page_range: Option<String>,
}

#[derive(serde::Deserialize, Serialize, Clone, Debug)]
pub struct HtmlExportConfig {
    pub path: String,
    // When true, write human-readable (indented) HTML. Defaults to false, which
    // produces minified output (Typst 0.15 default).
    pub pretty: Option<bool>,
}

// Export helpers

fn parse_page_indices(range_str: &str, total_pages: usize) -> Result<Vec<usize>, String> {
    let mut indices = Vec::new();
    for part in range_str.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some((a, b)) = part.split_once('-') {
            let start: usize = a
                .trim()
                .parse()
                .map_err(|_| format!("Invalid page number: '{}'", a.trim()))?;
            let end: usize = b
                .trim()
                .parse()
                .map_err(|_| format!("Invalid page number: '{}'", b.trim()))?;
            if start == 0 || end == 0 {
                return Err("Page numbers must be 1 or greater".into());
            }
            if start > end {
                return Err(format!("Invalid range: {start}-{end}"));
            }
            if end > total_pages {
                return Err(format!(
                    "Page {end} exceeds document length ({total_pages})"
                ));
            }
            for p in start..=end {
                indices.push(p - 1);
            }
        } else {
            let p: usize = part
                .parse()
                .map_err(|_| format!("Invalid page number: '{part}'"))?;
            if p == 0 {
                return Err("Page numbers must be 1 or greater".into());
            }
            if p > total_pages {
                return Err(format!("Page {p} exceeds document length ({total_pages})"));
            }
            indices.push(p - 1);
        }
    }
    if indices.is_empty() {
        return Err("No pages specified".into());
    }
    indices.sort();
    indices.dedup();
    Ok(indices)
}

/// Parse a PDF standard specifier into a [`typst_pdf::PdfStandards`]. As of
/// Typst 0.15 multiple *compatible* standards can be combined (e.g. archival +
/// accessibility, `"a-2b+ua-1"`); the input is split on `+` or `,` and each
/// part is mapped to a `PdfStandard` variant. The kit rejects incompatible
/// combinations.
fn parse_pdf_standard(s: &str) -> Result<typst_pdf::PdfStandards, String> {
    use typst_pdf::PdfStandard;
    let mut standards = Vec::new();
    for part in s.split(['+', ',']) {
        let part = part.trim().to_lowercase();
        if part.is_empty() {
            continue;
        }
        let standard = match part.as_str() {
            "1.4" => PdfStandard::V_1_4,
            "1.5" => PdfStandard::V_1_5,
            "1.6" => PdfStandard::V_1_6,
            "1.7" => PdfStandard::V_1_7,
            "2.0" => PdfStandard::V_2_0,
            "a-1b" => PdfStandard::A_1b,
            "a-1a" => PdfStandard::A_1a,
            "a-2b" => PdfStandard::A_2b,
            "a-2u" => PdfStandard::A_2u,
            "a-2a" => PdfStandard::A_2a,
            "a-3b" => PdfStandard::A_3b,
            "a-3u" => PdfStandard::A_3u,
            "a-3a" => PdfStandard::A_3a,
            "a-4" => PdfStandard::A_4,
            "a-4f" => PdfStandard::A_4f,
            "a-4e" => PdfStandard::A_4e,
            "ua-1" => PdfStandard::Ua_1,
            other => return Err(format!("Unknown PDF standard: '{other}'")),
        };
        standards.push(standard);
    }
    if standards.is_empty() {
        return Err("No PDF standard specified".into());
    }
    // `PdfStandards::new` returns a `HintedString`, which has no `Display` impl.
    typst_pdf::PdfStandards::new(&standards).map_err(|e| format!("Invalid PDF standard: {e:?}"))
}

/// How many pages the background render pass holds in memory at a time.
/// Smaller batches let adjacent pages emit sooner and let rapid typing cancel
/// stale renders without waiting for 16 full page rasterizations.
const RENDER_BATCH: usize = 8;

/// Tasks sent to the dedicated background disk-cache writer thread so PNG
/// persistence and manifest writes never sit on the live preview critical path
/// or hold `page_cache.lock()`.
enum DiskWriteTask {
    Page {
        dir: PathBuf,
        key: PageCacheKey,
        bytes: Arc<[u8]>,
    },
    Manifest {
        root: PathBuf,
        main_rel: String,
        pages: Vec<Option<PageCacheKey>>,
    },
}

#[derive(Default)]
struct CompileQueueState {
    next_revision: u64,
}

/// Merge two queued compile reasons without letting a cheaper request (like
/// `Zoom` or `Typing`) discard a pending full compile, workspace-diagnostics
/// refresh, or post-compile snapshot.
fn coalesce_reason(prev: CompileReason, next: CompileReason) -> CompileReason {
    use CompileReason::*;
    match (prev, next) {
        // A full compile already renders at the latest `self.zoom`, so a
        // subsequent `Zoom` must never downgrade a compile into a zoom-only
        // reuse of the stale document.
        (p, Zoom) if p != Zoom => p,
        // Never let `Typing` drop a pending disk-backed diag refresh / snapshot.
        (p @ (Save | Watcher | Explicit | MainFile), Typing) => p,
        // Preserve `MainFile` warm-up semantics over non-disk-changing reasons.
        (MainFile, _) => MainFile,
        (_, n) => n,
    }
}

/// Drain every pending request from `rx`, coalescing reasons so a cheaper
/// request (such as `Zoom`) never drops a queued compile or snapshot.
fn drain_latest(rx: &Receiver<CompileReason>) -> Option<CompileReason> {
    let mut merged: Option<CompileReason> = None;
    while let Ok(reason) = rx.try_recv() {
        merged = Some(match merged {
            Some(prev) => coalesce_reason(prev, reason),
            None => reason,
        });
    }
    merged
}

/// Drain every pending request and coalesce it with `initial`.
fn drain_latest_reason(rx: &Receiver<CompileReason>, initial: CompileReason) -> CompileReason {
    match drain_latest(rx) {
        Some(next) => coalesce_reason(initial, next),
        None => initial,
    }
}

pub struct PreviewPipeline {
    world: Arc<EditorWorld>,
    /// What the frontend has been told about, paired with the bytes that were
    /// in the cache at emit time. `Some((fp, zoom))` means "we emitted this
    /// `(fp, zoom)` key for the slot and the cache had bytes for it at that
    /// moment"; `None` means the slot exists but has never been emitted.
    ///
    /// Updated atomically — a single write at the end of (or each exit point
    /// from) `compile_and_emit` — so an aborted compile can never leave the
    /// frontend pointing at a fingerprint that was never rendered.
    last_emitted: Mutex<Vec<Option<PageCacheKey>>>,
    /// Diagnostics from `.typ` files not reachable from the main file
    /// (errors, warnings). Refreshed only on Save/Watcher/Explicit/MainFile
    /// compiles — recomputing it fully recompiles every other file in the
    /// workspace, far too costly to do per keystroke. Reused as-is on
    /// Typing/Zoom so the emitted diagnostic set stays complete every time.
    workspace_diags: Mutex<(Vec<SerializedDiagnostic>, Vec<SerializedDiagnostic>)>,
    /// Per-file diagnostics from the last workspace-wide pass, keyed by entry
    /// file and validated against the content of everything that file read.
    /// Lets a refresh recompile only the files whose inputs actually moved
    /// instead of the whole workspace.
    workspace_diag_cache: Mutex<WorkspaceDiagCache>,
    page_cache: Mutex<PageCache>,
    /// Resolution-independent SVG cache keyed by `PageFingerprint`. Populated
    /// lazily when SVG preview mode or inline presentation rendering asks for a
    /// page so PNG-mode typing pays zero extra render cost.
    svg_cache: Mutex<LruCache<PageFingerprint, Arc<str>>>,
    /// Persistent on-disk mirror of `page_cache`, scoped to the open workspace.
    /// `None` until a workspace is attached via [`Self::attach_disk_cache`].
    /// Lookups fall through to disk on in-memory LRU misses, and renders write
    /// to both layers so subsequent app sessions skip re-rendering.
    disk_cache: Arc<Mutex<Option<DiskCache>>>,
    /// Workspace root of the attached disk cache. Held so the preview manifest
    /// (which lives alongside the cached PNGs) can be read/written without
    /// threading the path through every call.
    workspace_root: Mutex<Option<PathBuf>>,
    // The most recently successfully compiled document.
    // Held so IDE features (hover, go-to-def, jump-from-click) can use it.
    pub last_document: Mutex<Option<Arc<PagedDocument>>>,
    /// Fingerprints corresponding to `last_document`, cached so zoom-only
    /// re-renders skip `typst::compile`, diagnostics, and re-fingerprinting.
    last_fingerprints: Mutex<Option<Vec<PageFingerprint>>>,
    /// Channel feeding the background disk-cache writer thread.
    disk_writer_tx: Sender<DiskWriteTask>,
    app_handle: AppHandle,
    // Preview zoom: pixels per typst point. Default 2.0 (retina).
    pub zoom: Mutex<f32>,
    // The page index currently visible in the frontend preview pane.
    // Used to prioritise rendering so the user sees instant updates.
    visible_page: Mutex<usize>,
    compile_queue: Mutex<CompileQueueState>,
    compile_tx: Sender<CompileReason>,
    compile_rx: Mutex<Option<Receiver<CompileReason>>>,
    request_counter: AtomicU64,
    /// The most recent compile-state we told the frontend (Started/Idle).
    /// Re-emitted by [`Self::emit_current_state`] so a preview pane that mounts
    /// *after* a compile was kicked off (e.g. the workspace page mounting only
    /// once the user navigates to it, by which point the original `Started`
    /// event has already fired) still learns a compile is in flight and shows
    /// the "Compiling" indicator.
    last_compile_state: Mutex<CompileStatePayload>,
    /// Whether the last compile failed to produce a document, i.e. whether the
    /// render the frontend is showing is stale. Stamped onto every
    /// [`CompileStatePayload`].
    last_compile_failed: AtomicBool,
    /// Set when a compile's reason calls for recomputing `workspace_diags`,
    /// cleared once that has actually happened. Only the compile worker
    /// touches it; see [`Self::refresh_workspace_diags`].
    workspace_diags_dirty: AtomicBool,
    /// Version-control state. Used to auto-commit a restore point whenever
    /// a compile succeeds (the user's "good known state").
    vcs: Arc<VcsState>,
}

impl PreviewPipeline {
    pub fn new(world: Arc<EditorWorld>, app_handle: AppHandle, vcs: Arc<VcsState>) -> Self {
        let (compile_tx, compile_rx) = mpsc::channel();
        let (disk_writer_tx, disk_writer_rx) = mpsc::channel::<DiskWriteTask>();
        let disk_cache: Arc<Mutex<Option<DiskCache>>> = Arc::new(Mutex::new(None));
        let disk_cache_bg = Arc::clone(&disk_cache);
        let _ = thread::Builder::new()
            .name("preview-disk-writer".into())
            .spawn(move || Self::run_disk_writer(disk_cache_bg, disk_writer_rx));
        Self {
            world,
            last_emitted: Mutex::new(Vec::new()),
            workspace_diags: Mutex::new((Vec::new(), Vec::new())),
            workspace_diag_cache: Mutex::new(WorkspaceDiagCache::new()),
            page_cache: Mutex::new(PageCache::default()),
            svg_cache: Mutex::new(LruCache::new(
                NonZeroUsize::new(SVG_CACHE_CAPACITY).expect("non-zero SVG cache capacity"),
            )),
            disk_cache,
            workspace_root: Mutex::new(None),
            last_document: Mutex::new(None),
            last_fingerprints: Mutex::new(None),
            disk_writer_tx,
            app_handle,
            zoom: Mutex::new(2.0),
            visible_page: Mutex::new(0),
            compile_queue: Mutex::new(CompileQueueState::default()),
            compile_tx,
            compile_rx: Mutex::new(Some(compile_rx)),
            request_counter: AtomicU64::new(0),
            last_compile_state: Mutex::new(CompileStatePayload {
                status: CompileStatus::Idle,
                revision: 0,
                reason: CompileReason::default(),
                stale: false,
            }),
            last_compile_failed: AtomicBool::new(false),
            workspace_diags_dirty: AtomicBool::new(false),
            vcs,
        }
    }

    fn run_disk_writer(
        disk_cache: Arc<Mutex<Option<DiskCache>>>,
        rx: Receiver<DiskWriteTask>,
    ) {
        while let Ok(first) = rx.recv() {
            // Drain pending tasks so rapid consecutive manifest updates
            // coalesce into a single write instead of rewriting JSON repeatedly.
            let mut pages_to_write: Vec<(PathBuf, PageCacheKey, Arc<[u8]>)> = Vec::new();
            let mut latest_manifest: Option<(PathBuf, String, Vec<Option<PageCacheKey>>)> = None;

            let mut push_task = |task: DiskWriteTask| match task {
                DiskWriteTask::Page { dir, key, bytes } => {
                    pages_to_write.push((dir, key, bytes));
                }
                DiskWriteTask::Manifest {
                    root,
                    main_rel,
                    pages,
                } => {
                    latest_manifest = Some((root, main_rel, pages));
                }
            };
            push_task(first);
            while let Ok(next) = rx.try_recv() {
                push_task(next);
            }

            for (dir, key, bytes) in pages_to_write {
                if !disk_cache::write_png_atomic(&dir, key, &bytes) {
                    continue;
                }
                // Update LRU metadata under a brief lock; delete any evicted
                // files outside the lock.
                let evictions = {
                    let mut guard = disk_cache.lock();
                    if let Some(cache) = guard.as_mut() {
                        if cache.dir() == dir {
                            cache.track_and_collect_evictions(key, bytes.len() as u64)
                        } else {
                            Vec::new()
                        }
                    } else {
                        Vec::new()
                    }
                };
                for path in evictions {
                    let _ = std::fs::remove_file(path);
                }
            }

            if let Some((root, main_rel, pages)) = latest_manifest {
                disk_cache::write_manifest(&root, &main_rel, &pages);
            }
        }
    }

    pub fn start_worker(self: &Arc<Self>) {
        let Some(rx) = self.compile_rx.lock().take() else {
            return;
        };
        let pipeline = Arc::clone(self);
        thread::spawn(move || {
            pipeline.run_compile_worker(rx);
        });
    }

    pub fn invalidate_cache(&self) {
        // In-memory state only. The on-disk cache is intentionally preserved
        // across workspace open / main-file change / clear-main — it is the
        // persistent layer and its keys (content-hash + zoom) are immune to
        // accidental collision with stale state.
        self.page_cache.lock().clear();
        self.svg_cache.lock().clear();
        *self.last_emitted.lock() = Vec::new();
        *self.last_document.lock() = None;
        *self.last_fingerprints.lock() = None;
        // Drop dead comemo memoization entries from the previous workspace/file
        // so switching sessions doesn't leak gigabytes of stale frames.
        typst::comemo::evict(0);
        // The incoming workspace/main file inherits no staleness from the old one.
        self.last_compile_failed.store(false, Ordering::Release);
        // Drop cached cross-file diagnostics: they belong to the previous
        // workspace/main-file and must not bleed into the next one. The
        // following compile uses a non-Typing reason and repopulates them.
        *self.workspace_diags.lock() = (Vec::new(), Vec::new());
        self.workspace_diag_cache.lock().clear();
    }

    /// Bind a pre-opened disk cache to a workspace root (lets `open_folder` /
    /// `open_document` run the directory scan BEFORE taking `session_gate.write()`).
    pub fn attach_prepared_disk_cache(&self, workspace_root: &Path, cache: DiskCache) {
        *self.disk_cache.lock() = Some(cache);
        *self.workspace_root.lock() = Some(workspace_root.to_path_buf());
    }

    /// Bind the persistent on-disk cache to a workspace root. Subsequent
    /// renders write PNGs into `<root>/.typwriter/cache/previews/`, and
    /// page-byte lookups fall through to disk on LRU misses.
    #[allow(dead_code)]
    pub fn attach_disk_cache(&self, workspace_root: &Path) {
        let (cache, _) = disk_cache::open_default(workspace_root);
        self.attach_prepared_disk_cache(workspace_root, cache);
    }

    /// Paint the previously-rendered preview from disk *before* the next compile
    /// runs, reusing an already-parsed manifest when available so workspace open
    /// never reads `preview-manifest.json` twice.
    pub fn restore_preview_with_manifest(
        &self,
        main_rel: &str,
        manifest: Option<ParsedManifest>,
    ) {
        let manifest = manifest.or_else(|| {
            let root = self.workspace_root.lock().clone()?;
            disk_cache::read_manifest(&root)
        });
        let Some((manifest_main, pages)) = manifest else {
            return;
        };
        if manifest_main != main_rel || pages.is_empty() {
            return;
        }

        let count = pages.len();
        let mut emitted: Vec<Option<PageCacheKey>> = vec![None; count];
        let mut to_emit: Vec<(usize, PageCacheKey)> = Vec::with_capacity(count);
        {
            let mut disk = self.disk_cache.lock();
            let Some(disk) = disk.as_mut() else {
                return;
            };
            for (idx, slot) in pages.iter().enumerate() {
                let Some(key) = slot else { continue };
                if !disk.contains(*key) {
                    continue;
                }
                emitted[idx] = Some(*key);
                to_emit.push((idx, *key));
            }
        }

        if to_emit.is_empty() {
            return;
        }
        let painted = to_emit.len();
        *self.last_emitted.lock() = emitted;
        let _ = self
            .app_handle
            .emit("preview:total-pages", TotalPagesPayload { count });
        for (idx, key) in to_emit {
            let _ = self.app_handle.emit(
                "preview:page-updated",
                PageUpdatedPayload {
                    index: idx,
                    fingerprint: key_to_path(key),
                },
            );
        }
        info!("restore_preview: painted {painted}/{count} cached page(s) for main={main_rel:?}");
    }

    #[allow(dead_code)]
    pub fn restore_preview(&self, main_rel: &str) {
        self.restore_preview_with_manifest(main_rel, None);
    }

    /// Re-emit total-pages and every previously-emitted page key. Used when a
    /// new webview (e.g. the popped-out preview window) needs to populate its
    /// UI from the existing compiled state without forcing a recompile.
    pub fn emit_current_state(&self) {
        let emitted: Vec<Option<PageCacheKey>> = self.last_emitted.lock().clone();
        let count = emitted.len();

        let _ = self
            .app_handle
            .emit("preview:total-pages", TotalPagesPayload { count });
        for (idx, slot) in emitted.into_iter().enumerate() {
            if let Some(key) = slot {
                let _ = self.app_handle.emit(
                    "preview:page-updated",
                    PageUpdatedPayload {
                        index: idx,
                        fingerprint: key_to_path(key),
                    },
                );
            }
        }

        // Re-publish the current compile status so a freshly-mounted preview
        // pane (which missed the original Started event fired before it
        // listened) reflects an in-flight compile and shows "Compiling".
        let compile_state = *self.last_compile_state.lock();
        if let Err(err) = self.app_handle.emit("preview:compile-state", compile_state) {
            error!("emit preview:compile-state (current state) failed err=\"{err}\"");
        }
    }

    /// Non-blocking in-memory LRU check for SVG markup.
    pub fn try_page_svg_in_memory(&self, fp: PageFingerprint) -> Option<Arc<str>> {
        self.svg_cache.try_lock()?.get(&fp).cloned()
    }

    fn get_or_render_svg(&self, fp: PageFingerprint, page: &typst_layout::Page) -> Arc<str> {
        if let Some(cached) = self.svg_cache.lock().get(&fp).cloned() {
            return cached;
        }
        let svg: Arc<str> = Arc::from(render_page_svg(page));
        self.svg_cache.lock().put(fp, Arc::clone(&svg));
        svg
    }

    /// Look up or lazily render SVG markup for a page fingerprint.
    pub fn page_svg(&self, fp: PageFingerprint) -> Option<Arc<str>> {
        if let Some(svg) = self.svg_cache.lock().get(&fp).cloned() {
            return Some(svg);
        }
        let doc = self.last_document.lock().clone()?;
        let fps = self.last_fingerprints.lock().clone()?;
        let page_idx = fps.iter().position(|&candidate| candidate == fp)?;
        let page = doc.pages().get(page_idx)?;
        Some(self.get_or_render_svg(fp, page))
    }

    /// Fetch an inline SVG string for `page_index`, optionally prefixing its
    /// `<defs>` IDs so multiple slides can coexist in the presentation DOM.
    pub fn page_svg_inline(
        &self,
        page_index: usize,
        id_prefix: Option<&str>,
    ) -> Result<PageSvgResponse, String> {
        let doc = self
            .last_document
            .lock()
            .clone()
            .ok_or_else(|| "No compiled document available".to_string())?;
        let page = doc
            .pages()
            .get(page_index)
            .ok_or_else(|| format!("Page index {page_index} out of bounds"))?;
        let fp = self
            .last_fingerprints
            .lock()
            .as_ref()
            .and_then(|fps| fps.get(page_index).copied())
            .unwrap_or_else(|| fingerprint_page(page));
        let raw_svg = self.get_or_render_svg(fp, page);
        let svg = match id_prefix {
            Some(prefix) if !prefix.is_empty() => namespace_svg_ids(&raw_svg, prefix),
            _ => raw_svg.to_string(),
        };
        let size = page.frame.size();
        Ok(PageSvgResponse {
            page: page_index,
            fingerprint: format!("{fp:032x}"),
            svg,
            width_pt: size.x.to_pt(),
            height_pt: size.y.to_pt(),
        })
    }

    /// Non-blocking in-memory LRU check used by `previewimg://` to serve hot
    /// pages immediately without even spawning a blocking threadpool task.
    pub fn try_page_bytes_in_memory(&self, key: PageCacheKey) -> Option<Arc<[u8]>> {
        self.page_cache.try_lock()?.get(key)
    }

    /// Look up the PNG bytes for a cache key. Used by the `previewimg`
    /// URI scheme handler to serve images to the webview without going
    /// through the JS bridge.
    ///
    /// Lookup order: in-memory LRU → on-disk cache. The `disk_cache` lock is
    /// released BEFORE calling `fs::read` so concurrent WebView2 image fetches
    /// read from disk in parallel instead of serializing behind one mutex.
    pub fn page_bytes(&self, key: PageCacheKey) -> Option<Arc<[u8]>> {
        if let Some(bytes) = self.page_cache.lock().get(key) {
            return Some(bytes);
        }
        let path = {
            let mut disk = self.disk_cache.lock();
            disk.as_mut()?.path_if_present(key)?
        };
        let bytes: Arc<[u8]> = match std::fs::read(&path) {
            Ok(raw) => Arc::from(raw),
            Err(err) => {
                warn!("DiskCache::get: read failed path={path:?} err=\"{err}\"");
                if let Some(disk) = self.disk_cache.lock().as_mut() {
                    disk.forget(key);
                }
                return None;
            }
        };
        self.page_cache.lock().insert(key, Arc::clone(&bytes));
        Some(bytes)
    }

    pub fn set_zoom(&self, zoom: f32) {
        *self.zoom.lock() = zoom;
        // No cache invalidation: zoom is part of the cache key, so renderings
        // at the previous scale remain valid (a zoom-out then zoom-in is a
        // pure cache hit). A subsequent `request_compile(Zoom)` will re-emit
        // every page with the new key, picking up cached bytes where they
        // exist and rendering only where they don't.
    }

    pub fn set_visible_page(&self, page: usize) {
        *self.visible_page.lock() = page;
    }

    pub fn request_compile(self: &Arc<Self>, reason: CompileReason) {
        // `Release` pairs with the `Acquire` load in `is_stale_request`. The
        // mpsc send below is the real synchronization edge, so `Relaxed` also
        // worked in practice — but matching the load's ordering makes the
        // intent (this bump must be visible to the worker) explicit.
        self.request_counter.fetch_add(1, Ordering::Release);
        // Mark "compiling" synchronously, before the worker thread has a chance
        // to run. `open_folder` calls this while still on the home screen; the
        // preview pane only mounts (and queries `sync_preview`) once the user is
        // on the workspace page. Recording Started here guarantees that query
        // sees an in-flight compile even if it lands before the worker emits its
        // own Started event — so the "Compiling" indicator always shows.
        {
            let mut state = self.last_compile_state.lock();
            state.status = CompileStatus::Started;
            state.reason = reason;
        }
        if let Err(err) = self.compile_tx.send(reason) {
            error!("request_compile: worker queue send failed err=\"{err}\"");
        }
    }

    fn run_compile_worker(self: Arc<Self>, rx: Receiver<CompileReason>) {
        // Carry the next reason between iterations so we can distinguish
        // "already-queued work" (skip the Idle event) from "channel empty"
        // (announce Idle, then block for the next request).
        let mut pending: Option<CompileReason> = None;
        loop {
            let initial = match pending.take() {
                Some(r) => r,
                None => match rx.recv() {
                    Ok(r) => r,
                    Err(_) => return, // channel closed
                },
            };

            // Coalesce piled-up requests, keeping only the most recent reason —
            // *except* never collapse a `MainFile` warm-up into a later edit.
            // That first compile after a workspace opens primes Typst's
            // incremental (comemo) cache and reconciles the preview restored
            // from disk; if it were merged into the user's first `Typing`
            // request, the very first keystroke would pay the full cold-compile
            // cost (~1s). Run the warm-up as its own pass and stash the latest
            // piled-up request so that edit is handled next, against an
            // already-warm cache.
            let reason = if initial == CompileReason::MainFile {
                pending = drain_latest(&rx);
                CompileReason::MainFile
            } else {
                drain_latest_reason(&rx, initial)
            };

            let request_mark = self.request_counter.load(Ordering::Acquire);
            let revision = {
                let mut queue = self.compile_queue.lock();
                queue.next_revision += 1;
                queue.next_revision
            };
            self.emit_compile_state(CompileStatus::Started, revision, reason);
            // An unwind out of this loop would kill the worker for the rest of
            // the session, leaving the preview permanently silent with no error
            // surfaced anywhere. Contain it to the one compile.
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                self.compile_and_emit(revision, reason, request_mark);
            }));
            if outcome.is_err() {
                error!("compile revision={revision} reason={reason:?} panicked; worker continuing");
            }

            match rx.try_recv() {
                Ok(next) => pending = Some(next),
                Err(mpsc::TryRecvError::Empty) => {
                    // `pending` may already hold an edit we deferred past a
                    // MainFile warm-up — only announce Idle when there's
                    // genuinely nothing left to run, else the next iteration
                    // re-emits Started immediately and the UI flickers.
                    if pending.is_none() {
                        self.emit_compile_state(CompileStatus::Idle, revision, reason);
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => return,
            }
        }
    }

    fn emit_compile_state(&self, status: CompileStatus, revision: u64, reason: CompileReason) {
        let payload = CompileStatePayload {
            status,
            revision,
            reason,
            stale: self.last_compile_failed.load(Ordering::Acquire),
        };
        // Remember it so a preview pane that mounts mid-compile can recover the
        // current status via `emit_current_state` (sync_preview).
        *self.last_compile_state.lock() = payload;
        if let Err(err) = self.app_handle.emit("preview:compile-state", payload) {
            error!("emit preview:compile-state failed err=\"{err}\"");
        }
    }

    /// Blank the preview outright. Reserved for "there is nothing to render" —
    /// no main file. A *failed* compile deliberately does not come through
    /// here; see the `None` arm in [`Self::compile_and_emit`].
    fn clear_preview(&self, old_page_count: usize) {
        let _ = self
            .app_handle
            .emit("preview:total-pages", TotalPagesPayload { count: 0 });
        for i in (0..old_page_count).rev() {
            let _ = self
                .app_handle
                .emit("preview:page-removed", PageRemovedPayload { index: i });
        }
        *self.last_emitted.lock() = Vec::new();
        *self.last_document.lock() = None;
        *self.last_fingerprints.lock() = None;
        // Nothing is on screen to be stale.
        self.last_compile_failed.store(false, Ordering::Release);
    }

    fn compile_and_emit(&self, revision: u64, reason: CompileReason, request_mark: u64) {
        let _session = self.world.session_gate.read();
        let t = Instant::now();
        log::debug!("request_compile: starting revision={revision} reason={reason:?}");

        // With no main file set, typst would synthesise "cannot find main file"
        // errors on every cycle. Clear preview + diagnostics and bail.
        if !self.world.has_main() {
            info!("compile revision={revision} reason={reason:?} skipped — no main file");
            let old_count = self.last_emitted.lock().len();
            self.clear_preview(old_count);
            if let Err(err) = self.app_handle.emit(
                "compile:diagnostics",
                DiagnosticsPayload {
                    errors: Vec::new(),
                    warnings: Vec::new(),
                },
            ) {
                error!("failed to emit compile:diagnostics err=\"{err}\"");
            }
            return;
        }

        // Fast path for Zoom: nothing in the source changed, so if we already
        // hold a laid-out document + fingerprints, skip `typst::compile`,
        // diagnostics, and re-fingerprinting completely and jump straight to
        // rendering missing pages at the new scale.
        let cached_zoom_state = if reason == CompileReason::Zoom {
            let doc = self.last_document.lock().clone();
            let fps = self.last_fingerprints.lock().clone();
            doc.zip(fps)
        } else {
            None
        };

        let (doc_arc, new_fps, main_errors, main_warnings) = if let Some((doc, fps)) =
            cached_zoom_state
        {
            (doc, fps, Vec::new(), Vec::new())
        } else {
            // Fonts load lazily (first workspace open). Wait cancellably so a
            // workspace switch never stalls waiting out a cold font scan.
            self.world.ensure_fonts_loading();
            if !self.world.wait_until_fonts_loaded_cancellable() {
                info!("compile revision={revision} reason={reason:?} abandoned while waiting for fonts — session is changing");
                return;
            }
            let font_wait_ms = t.elapsed().as_secs_f64() * 1000.0;
            if font_wait_ms >= 50.0 {
                info!("compile revision={revision} reason={reason:?} waited {font_wait_ms:.1}ms for fonts");
            }

            let CompileOutput {
                document,
                errors: main_errors,
                warnings: main_warnings,
            } = compile_document(&*self.world);

            let compile_ms = t.elapsed().as_secs_f64() * 1000.0;

            if !main_errors.is_empty() {
                warn!(
                    "compile revision={revision} reason={reason:?} finished with {} error(s), {} warning(s) ({compile_ms:.1}ms)",
                    main_errors.len(),
                    main_warnings.len(),
                );
            } else {
                info!(
                    "compile revision={revision} reason={reason:?} ok with {} warning(s) ({compile_ms:.1}ms)",
                    main_warnings.len(),
                );
            }

            // Evict old comemo memoization entries (matching typst-cli's watch
            // loop) so RAM stays bounded across long sessions without hurting
            // incremental hit rates.
            typst::comemo::evict(10);

            if self.world.session_change_pending() {
                info!(
                    "compile revision={revision} reason={reason:?} abandoned — session is changing"
                );
                return;
            }

            if refreshes_workspace_diags(reason) {
                self.workspace_diags_dirty.store(true, Ordering::Release);
            }
            self.emit_diagnostics(&main_errors, &main_warnings);

            let doc = match document {
                Some(doc) => doc,
                None => {
                    self.refresh_workspace_diags(
                        revision,
                        reason,
                        request_mark,
                        &main_errors,
                        &main_warnings,
                    );
                    self.last_compile_failed.store(true, Ordering::Release);
                    info!(
                        "compile revision={revision} reason={reason:?} produced no document, keeping last render ({:.1}ms)",
                        t.elapsed().as_secs_f64() * 1000.0
                    );
                    return;
                }
            };
            self.last_compile_failed.store(false, Ordering::Release);

            if self.is_stale_request(request_mark) {
                info!("compile revision={revision} reason={reason:?} skipped stale render");
                let fps = fingerprint_pages(&doc);
                *self.last_document.lock() = Some(Arc::new(doc));
                *self.last_fingerprints.lock() = Some(fps);
                return;
            }

            let fps = fingerprint_pages(&doc);
            (Arc::new(doc), fps, main_errors, main_warnings)
        };

        // Publish the freshly compiled document and its fingerprints BEFORE
        // emitting any `preview:page-updated` events so immediate SVG requests
        // (`previewimg://.../{fp}.svg` and `get_page_svg`) never 404 against
        // stale previous-compile state.
        *self.last_document.lock() = Some(Arc::clone(&doc_arc));
        *self.last_fingerprints.lock() = Some(new_fps.clone());

        let zoom = *self.zoom.lock();
        let zoom_bucket = zoom_to_bucket(zoom);
        let visible_page = *self.visible_page.lock();

        // Snapshot the previous emit state (per slot). `new_emitted` is the
        // *working copy* we mutate as we successfully emit; it gets committed
        // to `self.last_emitted` exactly once, at the end of this function or
        // at any stale-request exit.
        let prev_emitted: Vec<Option<PageCacheKey>> = self.last_emitted.lock().clone();
        let mut new_emitted: Vec<Option<PageCacheKey>> = Vec::with_capacity(new_fps.len());
        for i in 0..new_fps.len() {
            new_emitted.push(prev_emitted.get(i).copied().unwrap_or(None));
        }
        let removed_count = prev_emitted.len().saturating_sub(new_fps.len());

        log::debug!(
            "emit: revision={revision} reason={reason:?} total_pages={} prev_total={} removed={removed_count} visible={visible_page} zoom_bucket={zoom_bucket}",
            new_fps.len(),
            prev_emitted.len(),
        );

        // Only announce `total-pages` when the page count actually changed (or
        // on initial emit), avoiding redundant IPC + frontend array checks on
        // every keystroke.
        if new_fps.len() != prev_emitted.len() {
            let _ = self.app_handle.emit(
                "preview:total-pages",
                TotalPagesPayload {
                    count: new_fps.len(),
                },
            );
        }

        for i in (new_fps.len()..new_fps.len() + removed_count).rev() {
            log::debug!("emit: page-removed index={i} (revision={revision})");
            let _ = self
                .app_handle
                .emit("preview:page-removed", PageRemovedPayload { index: i });
        }

        let mut cache_hits: Vec<usize> = Vec::new();
        let mut cache_misses: Vec<usize> = Vec::new();
        let disk_dir: Option<PathBuf> = {
            let cache = self.page_cache.lock();
            let mut disk = self.disk_cache.lock();
            for i in 0..new_fps.len() {
                let target: PageCacheKey = (new_fps[i], zoom_bucket);
                let in_lru = cache.peek(target).is_some();
                let on_disk = !in_lru && disk.as_mut().map(|d| d.contains(target)).unwrap_or(false);
                let has_bytes = in_lru || on_disk;
                let already_emitted = prev_emitted.get(i).copied().flatten() == Some(target);
                if already_emitted && has_bytes {
                    continue;
                }
                if has_bytes {
                    cache_hits.push(i);
                } else {
                    cache_misses.push(i);
                }
            }
            disk.as_ref().map(|d| d.dir().to_path_buf())
        };

        log::debug!(
            "emit: revision={revision} reason={reason:?} re_emitted_from_cache={} need_render={} (of {} pages, removed={removed_count})",
            cache_hits.len(),
            cache_misses.len(),
            new_fps.len(),
        );

        // Emit visible window hits first, then outwards.
        cache_hits.sort_by_key(|&idx| idx.abs_diff(visible_page));

        for idx in cache_hits {
            if self.is_stale_request(request_mark) {
                log::debug!("compile revision={revision} reason={reason:?} stopped stale cache emit");
                *self.last_emitted.lock() = new_emitted;
                return;
            }
            let key: PageCacheKey = (new_fps[idx], zoom_bucket);
            let _ = self.app_handle.emit(
                "preview:page-updated",
                PageUpdatedPayload {
                    index: idx,
                    fingerprint: key_to_path(key),
                },
            );
            new_emitted[idx] = Some(key);
        }

        let render_t = Instant::now();
        // Prioritize the visible page AND its immediate neighbors (visible±1)
        // so the entire viewport renders immediately without waiting for a full
        // background batch.
        let (mut priority_misses, mut rest_misses): (Vec<usize>, Vec<usize>) = cache_misses
            .into_iter()
            .partition(|&idx| idx.abs_diff(visible_page) <= 1);
        priority_misses.sort_by_key(|&idx| idx.abs_diff(visible_page));
        rest_misses.sort_by_key(|&idx| idx.abs_diff(visible_page));

        for idx in &priority_misses {
            if self.is_stale_request(request_mark) {
                log::debug!(
                    "compile revision={revision} reason={reason:?} stopped stale priority render"
                );
                *self.last_emitted.lock() = new_emitted;
                return;
            }
            let key: PageCacheKey = (new_fps[*idx], zoom_bucket);
            let page = &doc_arc.pages()[*idx];
            match render_page(page, zoom) {
                Ok(png) => {
                    let bytes: Arc<[u8]> = Arc::from(png);
                    // Insert into RAM cache and emit IMMEDIATELY; persist to
                    // disk asynchronously so disk I/O / AV scanners never add
                    // latency to time-to-first-pixel.
                    self.page_cache.lock().insert(key, Arc::clone(&bytes));
                    let _ = self.app_handle.emit(
                        "preview:page-updated",
                        PageUpdatedPayload {
                            index: *idx,
                            fingerprint: key_to_path(key),
                        },
                    );
                    new_emitted[*idx] = Some(key);
                    if let Some(dir) = &disk_dir {
                        let _ = self.disk_writer_tx.send(DiskWriteTask::Page {
                            dir: dir.clone(),
                            key,
                            bytes,
                        });
                    }
                }
                Err(err) => error!("render error page={idx} err=\"{err}\""),
            }
        }

        for batch in rest_misses.chunks(RENDER_BATCH) {
            if self.is_stale_request(request_mark) {
                log::debug!(
                    "compile revision={revision} reason={reason:?} skipped stale background render"
                );
                *self.last_emitted.lock() = new_emitted;
                return;
            }
            let rendered: Vec<(usize, PageCacheKey, Arc<[u8]>)> = batch
                .par_iter()
                .filter_map(|&idx| {
                    // Abort remaining renders in the batch immediately when a
                    // newer keystroke arrives.
                    if self.is_stale_request(request_mark) {
                        return None;
                    }
                    let key: PageCacheKey = (new_fps[idx], zoom_bucket);
                    let page = &doc_arc.pages()[idx];
                    match render_page(page, zoom) {
                        Ok(png) => Some((idx, key, Arc::from(png))),
                        Err(err) => {
                            error!("render error page={idx} err=\"{err}\"");
                            None
                        }
                    }
                })
                .collect();

            if self.is_stale_request(request_mark) {
                log::debug!("compile revision={revision} reason={reason:?} stopped stale page emit");
                *self.last_emitted.lock() = new_emitted;
                return;
            }

            // Insert all rendered pages under a brief RAM-only lock, then
            // release the lock BEFORE emitting IPC events or queuing disk
            // writes so `previewimg://` requests never stall.
            {
                let mut cache = self.page_cache.lock();
                for &(_, key, ref bytes) in &rendered {
                    cache.insert(key, Arc::clone(bytes));
                }
            }

            for (idx, key, bytes) in rendered {
                if self.is_stale_request(request_mark) {
                    *self.last_emitted.lock() = new_emitted;
                    return;
                }
                let _ = self.app_handle.emit(
                    "preview:page-updated",
                    PageUpdatedPayload {
                        index: idx,
                        fingerprint: key_to_path(key),
                    },
                );
                new_emitted[idx] = Some(key);
                if let Some(dir) = &disk_dir {
                    let _ = self.disk_writer_tx.send(DiskWriteTask::Page {
                        dir: dir.clone(),
                        key,
                        bytes,
                    });
                }
            }
        }

        let render_ms = render_t.elapsed().as_secs_f64() * 1000.0;

        // Persist the page manifest asynchronously, and only when the emitted
        // page sequence actually changed.
        if new_emitted != prev_emitted && new_emitted.iter().any(Option::is_some) {
            if let (Some(root), Some(main_rel)) =
                (self.workspace_root.lock().clone(), self.world.main_rel())
            {
                let _ = self.disk_writer_tx.send(DiskWriteTask::Manifest {
                    root,
                    main_rel,
                    pages: new_emitted.clone(),
                });
            }
        }

        let first_page_fp = new_fps.first().copied();
        *self.last_emitted.lock() = new_emitted;
        *self.last_document.lock() = Some(Arc::clone(&doc_arc));
        *self.last_fingerprints.lock() = Some(new_fps);

        // Generate thumbnail asynchronously when the workspace is opened and
        // the main file finishes compiling.
        if reason == CompileReason::MainFile {
            if let Some(ws) = self.app_handle.try_state::<Arc<WorkspaceState>>() {
                ws.spawn_generate_thumbnail(first_page_fp);
            }
        }

        // Queue a "compile succeeded" restore point on disk-backed compiles
        // only. `Typing` lives purely in memory (shadow buffers) — walking the
        // disk workspace on every keystroke compile only wastes I/O; auto-save
        // / Ctrl+S (`Save`) and external edits (`Watcher`) cover every on-disk
        // state.
        let should_snapshot = matches!(
            reason,
            CompileReason::Save | CompileReason::Watcher | CompileReason::Explicit
        );
        if should_snapshot {
            let policy = self
                .app_handle
                .try_state::<Arc<RwLock<SnapshotPolicy>>>()
                .map(|s| s.read().clone())
                .unwrap_or_default();
            self.vcs.request_auto_snapshot(
                CommitTrigger::Compile,
                "Auto-snapshot after compile",
                &policy,
            );
        }

        // Last, now that the preview is up to date.
        if reason != CompileReason::Zoom {
            self.refresh_workspace_diags(
                revision,
                reason,
                request_mark,
                &main_errors,
                &main_warnings,
            );
        }

        info!(
            "compile revision={revision} reason={reason:?} done ({render_ms:.1}ms render, {:.1}ms total)",
            t.elapsed().as_secs_f64() * 1000.0
        );
    }

    /// Emit `compile:diagnostics`: the main compile's own diagnostics merged
    /// with the cached cross-file ones.
    fn emit_diagnostics(
        &self,
        main_errors: &[SerializedDiagnostic],
        main_warnings: &[SerializedDiagnostic],
    ) {
        let (extra_errors, extra_warnings) = if self.world.is_standalone() {
            (Vec::new(), Vec::new())
        } else {
            self.workspace_diags.lock().clone()
        };
        let mut errors = main_errors.to_vec();
        let mut warnings = main_warnings.to_vec();
        dedup_merge(&mut errors, &mut warnings, extra_errors, extra_warnings);

        if let Err(err) = self.app_handle.emit(
            "compile:diagnostics",
            DiagnosticsPayload { errors, warnings },
        ) {
            error!("failed to emit compile:diagnostics err=\"{err}\"");
        }
    }

    /// Recompute the cross-file diagnostics if a compile marked them due, and
    /// re-emit the merged set. Runs after the pages have been emitted so a
    /// cold workspace-wide recompile never delays the preview.
    ///
    /// Skipped while a newer request is waiting — that compile matters more —
    /// in which case the refresh stays due and the next compile that reaches
    /// this point un-superseded picks it up, whatever its reason.
    fn refresh_workspace_diags(
        &self,
        revision: u64,
        reason: CompileReason,
        request_mark: u64,
        main_errors: &[SerializedDiagnostic],
        main_warnings: &[SerializedDiagnostic],
    ) {
        if !self.workspace_diags_dirty.load(Ordering::Acquire) {
            return;
        }
        if self.world.is_standalone() {
            self.workspace_diags_dirty.store(false, Ordering::Release);
            return;
        }
        if self.is_stale_request(request_mark) {
            return;
        }
        let t = Instant::now();
        info!("compile revision={revision} reason={reason:?} refreshing workspace diagnostics");
        // Checked between files, so a newer keystroke OR a workspace switch
        // stops workspace diagnostics immediately instead of blocking live preview.
        let Some(fresh) = collect_workspace_diagnostics(
            &*self.world,
            &self.workspace_diag_cache,
            &|| self.is_stale_request(request_mark),
        ) else {
            info!("compile revision={revision} reason={reason:?} workspace diagnostics abandoned — superseded");
            return;
        };
        typst::comemo::evict(10);
        *self.workspace_diags.lock() = fresh;
        self.workspace_diags_dirty.store(false, Ordering::Release);
        self.emit_diagnostics(main_errors, main_warnings);
        info!(
            "compile revision={revision} reason={reason:?} workspace diagnostics refreshed ({:.1}ms)",
            t.elapsed().as_secs_f64() * 1000.0
        );
    }

    /// Whether the work in hand has been superseded: a newer compile request
    /// is queued, or the whole session is about to be replaced.
    fn is_stale_request(&self, request_mark: u64) -> bool {
        self.request_counter.load(Ordering::Acquire) != request_mark
            || self.world.session_change_pending()
    }

    pub fn export_pdf(&self, config: PdfExportConfig) -> Result<(), String> {
        let t = Instant::now();
        info!("export_pdf: path={:?}", config.path);

        let path = config.path.clone();
        let bytes = self.export_pdf_bytes(config)?;

        std::fs::write(&path, &bytes).map_err(|e| {
            error!(
                "export_pdf: write failed path={:?} err=\"{e}\" ({:.1}ms)",
                path,
                t.elapsed().as_secs_f64() * 1000.0
            );
            e.to_string()
        })?;

        info!(
            "export_pdf: ok - {} bytes ({:.1}ms)",
            bytes.len(),
            t.elapsed().as_secs_f64() * 1000.0
        );
        Ok(())
    }

    /// Generate the PDF bytes for the last compiled document. The destination
    /// path inside `config` is ignored — callers handle the write themselves.
    pub fn export_pdf_bytes(&self, config: PdfExportConfig) -> Result<Vec<u8>, String> {
        let doc = self
            .last_document
            .lock()
            .as_ref()
            .ok_or_else(|| {
                let e = "No compiled document available";
                error!("export_pdf_bytes: err=\"{e}\"");
                e.to_string()
            })?
            .clone();

        let standards = match &config.pdf_standard {
            Some(s) if !s.trim().is_empty() => parse_pdf_standard(s)?,
            _ => typst_pdf::PdfStandards::default(),
        };

        let custom_title = config
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let custom_author = config
            .author
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let owned_doc = if custom_title.is_some() || custom_author.is_some() {
            let mut cloned = (*doc).clone();
            if let Some(title) = custom_title {
                cloned.info_mut().title = Some(title.into());
            }
            if let Some(author) = custom_author {
                cloned.info_mut().author = vec![author.into()];
            }
            Some(cloned)
        } else {
            None
        };
        let doc_ref: &PagedDocument = owned_doc.as_ref().unwrap_or(&doc);

        let timestamp = if config.include_date.unwrap_or(false) {
            use chrono::{Datelike, Timelike};
            let now = chrono::Utc::now();
            typst::foundations::Datetime::from_ymd_hms(
                now.year(),
                now.month() as u8,
                now.day() as u8,
                now.hour() as u8,
                now.minute() as u8,
                now.second() as u8,
            )
            .map(typst_pdf::Timestamp::new_utc)
        } else {
            None
        };

        let options = typst_pdf::PdfOptions {
            ident: typst::foundations::Smart::Auto,
            // Stamp the producing application into the PDF's `/Creator` metadata.
            creator: typst::foundations::Smart::Custom(Some("Typwriter".into())),
            timestamp,
            page_ranges: None,
            standards,
            // Tagged (accessible) PDF baseline; required for PDF/UA conformance.
            tagged: true,
            pretty: config.pretty.unwrap_or(false),
        };

        typst_pdf::pdf(doc_ref, &options).map_err(|e| {
            let msg = e
                .iter()
                .map(|d| d.message.to_string())
                .collect::<Vec<_>>()
                .join("; ");
            error!("export_pdf_bytes: pdf generation failed err=\"{msg}\"");
            msg
        })
    }

    pub fn export_png(&self, config: PngExportConfig) -> Result<(), String> {
        let t = Instant::now();
        info!(
            "export_png: dir={:?} scale={:?} prefix={:?}",
            config.dir, config.scale, config.prefix
        );

        let dir_path = std::path::Path::new(&config.dir).to_path_buf();
        std::fs::create_dir_all(&dir_path).map_err(|e| {
            error!(
                "export_png: create_dir_all failed dir={:?} err=\"{e}\"",
                config.dir
            );
            e.to_string()
        })?;

        let doc = self
            .last_document
            .lock()
            .as_ref()
            .ok_or_else(|| {
                let e = "No compiled document available";
                error!("export_png: err=\"{e}\"");
                e.to_string()
            })?
            .clone();

        let scale = config.scale.unwrap_or(2.0);
        let prefix = config.prefix.as_deref().unwrap_or("page").to_string();
        let indices: Vec<usize> = match &config.page_range {
            Some(s) if !s.trim().is_empty() => parse_page_indices(s, doc.pages().len())?,
            _ => (0..doc.pages().len()).collect(),
        };

        // Render in parallel batches and write each batch before starting the
        // next so peak RAM stays bounded while saturating all CPU cores.
        let count = indices.len();
        for batch in indices.chunks(RENDER_BATCH) {
            let rendered: Result<Vec<(String, Vec<u8>)>, String> = batch
                .par_iter()
                .map(|&i| {
                    let png = render_page(&doc.pages()[i], scale).map_err(|e| {
                        error!("export_png: render failed page={i} err=\"{e}\"");
                        e
                    })?;
                    Ok((format!("{}-{}.png", prefix, i + 1), png))
                })
                .collect();
            for (filename, bytes) in rendered? {
                std::fs::write(dir_path.join(&filename), &bytes).map_err(|e| {
                    error!("export_png: write failed file={filename:?} err=\"{e}\"");
                    e.to_string()
                })?;
            }
        }

        info!(
            "export_png: ok - {count} page(s) ({:.1}ms)",
            t.elapsed().as_secs_f64() * 1000.0
        );
        Ok(())
    }

    /// Render the selected pages of the last compiled document as PNG bytes.
    /// Returns `(filename, bytes)` pairs. Destination handling is the caller's
    /// responsibility.
    #[allow(dead_code)]
    pub fn export_png_pages(
        &self,
        config: PngExportConfig,
    ) -> Result<Vec<(String, Vec<u8>)>, String> {
        let doc = self
            .last_document
            .lock()
            .as_ref()
            .ok_or_else(|| {
                let e = "No compiled document available";
                error!("export_png_pages: err=\"{e}\"");
                e.to_string()
            })?
            .clone();

        let scale = config.scale.unwrap_or(2.0);
        let prefix = config.prefix.as_deref().unwrap_or("page").to_string();

        let indices: Vec<usize> = match &config.page_range {
            Some(s) if !s.trim().is_empty() => parse_page_indices(s, doc.pages().len())?,
            _ => (0..doc.pages().len()).collect(),
        };

        indices
            .par_iter()
            .map(|&i| {
                let page = &doc.pages()[i];
                let png = render_page(page, scale).map_err(|e| {
                    error!("export_png_pages: render failed page={i} err=\"{e}\"");
                    e
                })?;
                Ok((format!("{}-{}.png", prefix, i + 1), png))
            })
            .collect()
    }

    pub fn export_svg(&self, config: SvgExportConfig) -> Result<(), String> {
        let t = Instant::now();
        info!(
            "export_svg: dir={:?} prefix={:?}",
            config.dir, config.prefix
        );

        let dir_path = std::path::Path::new(&config.dir).to_path_buf();
        std::fs::create_dir_all(&dir_path).map_err(|e| {
            error!(
                "export_svg: create_dir_all failed dir={:?} err=\"{e}\"",
                config.dir
            );
            e.to_string()
        })?;

        let doc = self
            .last_document
            .lock()
            .as_ref()
            .ok_or_else(|| {
                let e = "No compiled document available";
                error!("export_svg: err=\"{e}\"");
                e.to_string()
            })?
            .clone();

        let prefix = config.prefix.as_deref().unwrap_or("page").to_string();
        let indices: Vec<usize> = match &config.page_range {
            Some(s) if !s.trim().is_empty() => parse_page_indices(s, doc.pages().len())?,
            _ => (0..doc.pages().len()).collect(),
        };

        let count = indices.len();
        let svg_opts = typst_svg::SvgOptions::default();
        for batch in indices.chunks(RENDER_BATCH) {
            let rendered: Vec<(String, Vec<u8>)> = batch
                .par_iter()
                .map(|&i| {
                    let svg = typst_svg::svg(&doc.pages()[i], &svg_opts);
                    (format!("{}-{}.svg", prefix, i + 1), svg.into_bytes())
                })
                .collect();
            for (filename, bytes) in rendered {
                std::fs::write(dir_path.join(&filename), &bytes).map_err(|e| {
                    error!("export_svg: write failed file={filename:?} err=\"{e}\"");
                    e.to_string()
                })?;
            }
        }

        info!(
            "export_svg: ok - {count} page(s) ({:.1}ms)",
            t.elapsed().as_secs_f64() * 1000.0
        );
        Ok(())
    }

    /// Render the selected pages of the last compiled document as SVG bytes.
    /// Returns `(filename, bytes)` pairs. Destination handling is the caller's
    /// responsibility.
    #[allow(dead_code)]
    pub fn export_svg_pages(
        &self,
        config: SvgExportConfig,
    ) -> Result<Vec<(String, Vec<u8>)>, String> {
        let doc = self
            .last_document
            .lock()
            .as_ref()
            .ok_or_else(|| {
                let e = "No compiled document available";
                error!("export_svg_pages: err=\"{e}\"");
                e.to_string()
            })?
            .clone();

        let prefix = config.prefix.as_deref().unwrap_or("page").to_string();

        let indices: Vec<usize> = match &config.page_range {
            Some(s) if !s.trim().is_empty() => parse_page_indices(s, doc.pages().len())?,
            _ => (0..doc.pages().len()).collect(),
        };

        let svg_opts = typst_svg::SvgOptions::default();
        Ok(indices
            .par_iter()
            .map(|&i| {
                let page = &doc.pages()[i];
                let svg = typst_svg::svg(page, &svg_opts);
                (format!("{}-{}.svg", prefix, i + 1), svg.into_bytes())
            })
            .collect())
    }

    /// Compile the current main file to a single standalone HTML document.
    ///
    /// HTML export (stabilizing in Typst 0.15) is a *separate* compile pass
    /// from the live preview: the preview targets `PagedDocument`, while this
    /// re-runs the compiler targeting `HtmlDocument`. Math is emitted as MathML
    /// and the output is minified unless `pretty` is set. Diagnostics are joined
    /// into one string, matching the other `export_*_bytes` helpers.
    pub fn export_html_bytes(&self, pretty: bool) -> Result<Vec<u8>, String> {
        let _session = self.world.session_gate.read();
        if !self.world.has_main() {
            let e = "No main file set";
            error!("export_html_bytes: err=\"{e}\"");
            return Err(e.to_string());
        }

        // Inline frames and math still need fonts; block until they're loaded
        // so we never export against the empty fallback book.
        self.world.ensure_fonts_loading();
        self.world.wait_until_fonts_loaded();

        let warned = typst::compile::<typst_html::HtmlDocument>(&*self.world);
        let doc = warned.output.map_err(|diags| {
            let msg = diags
                .iter()
                .map(|d| d.message.to_string())
                .collect::<Vec<_>>()
                .join("; ");
            error!("export_html_bytes: html compile failed err=\"{msg}\"");
            msg
        })?;

        let options = typst_html::HtmlOptions { pretty };
        let html = typst_html::html(&doc, &options).map_err(|diags| {
            let msg = diags
                .iter()
                .map(|d| d.message.to_string())
                .collect::<Vec<_>>()
                .join("; ");
            error!("export_html_bytes: html encode failed err=\"{msg}\"");
            msg
        })?;
        Ok(html.into_bytes())
    }

    pub fn export_html(&self, config: HtmlExportConfig) -> Result<(), String> {
        let t = Instant::now();
        info!("export_html: path={:?}", config.path);

        let bytes = self.export_html_bytes(config.pretty.unwrap_or(false))?;
        std::fs::write(&config.path, &bytes).map_err(|e| {
            error!(
                "export_html: write failed path={:?} err=\"{e}\"",
                config.path
            );
            e.to_string()
        })?;

        info!(
            "export_html: ok - {} bytes ({:.1}ms)",
            bytes.len(),
            t.elapsed().as_secs_f64() * 1000.0
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_page_indices, refreshes_workspace_diags, CompileReason};

    #[test]
    fn workspace_diags_refresh_gate_is_exhaustive_and_correct() {
        // Reasons that can change other files' contents/reachability refresh.
        assert!(refreshes_workspace_diags(CompileReason::Save));
        assert!(refreshes_workspace_diags(CompileReason::Watcher));
        assert!(refreshes_workspace_diags(CompileReason::Explicit));
        assert!(refreshes_workspace_diags(CompileReason::MainFile));
        // Hot-path reasons reuse the cache.
        assert!(!refreshes_workspace_diags(CompileReason::Typing));
        assert!(!refreshes_workspace_diags(CompileReason::Zoom));
    }

    #[test]
    fn coalesce_reason_never_downgrades_compile_or_snapshot_work() {
        use super::coalesce_reason;
        assert_eq!(
            coalesce_reason(CompileReason::Typing, CompileReason::Zoom),
            CompileReason::Typing
        );
        assert_eq!(
            coalesce_reason(CompileReason::Save, CompileReason::Zoom),
            CompileReason::Save
        );
        assert_eq!(
            coalesce_reason(CompileReason::Save, CompileReason::Typing),
            CompileReason::Save
        );
        assert_eq!(
            coalesce_reason(CompileReason::Watcher, CompileReason::Typing),
            CompileReason::Watcher
        );
        assert_eq!(
            coalesce_reason(CompileReason::Zoom, CompileReason::Typing),
            CompileReason::Typing
        );
        assert_eq!(
            coalesce_reason(CompileReason::Zoom, CompileReason::Zoom),
            CompileReason::Zoom
        );
    }

    // ─── parse_page_indices ─────────────────────────────────────────────────
    //
    // Governs "export pages N..M" / "go to page N": 1-based page numbers in the
    // UI map to 0-based indices into `doc.pages()`. An off-by-one or a missed
    // bounds check here exports/targets the wrong page.

    #[test]
    fn single_page_is_one_based_to_zero_based() {
        assert_eq!(parse_page_indices("3", 5), Ok(vec![2]));
        assert_eq!(parse_page_indices("1", 5), Ok(vec![0]));
        assert_eq!(parse_page_indices("5", 5), Ok(vec![4]));
    }

    #[test]
    fn inclusive_range_expands_both_ends() {
        assert_eq!(parse_page_indices("1-3", 5), Ok(vec![0, 1, 2]));
        // Single-element range.
        assert_eq!(parse_page_indices("4-4", 5), Ok(vec![3]));
    }

    #[test]
    fn mixed_list_of_singles_and_ranges() {
        assert_eq!(parse_page_indices("1-3, 5", 5), Ok(vec![0, 1, 2, 4]));
    }

    #[test]
    fn whitespace_is_tolerated() {
        assert_eq!(parse_page_indices("  2 , 4 - 5 ", 5), Ok(vec![1, 3, 4]));
    }

    #[test]
    fn results_are_sorted_and_deduplicated() {
        assert_eq!(parse_page_indices("3, 1, 2, 2", 5), Ok(vec![0, 1, 2]));
        // Overlapping ranges collapse to a contiguous, unique set.
        assert_eq!(parse_page_indices("1-3, 2-4", 5), Ok(vec![0, 1, 2, 3]));
    }

    #[test]
    fn empty_parts_between_commas_are_ignored() {
        assert_eq!(parse_page_indices("1,,3", 5), Ok(vec![0, 2]));
    }

    #[test]
    fn page_zero_is_rejected() {
        assert!(parse_page_indices("0", 5).is_err());
        assert!(parse_page_indices("0-2", 5).is_err());
    }

    #[test]
    fn out_of_bounds_pages_are_rejected() {
        assert!(parse_page_indices("6", 5).is_err());
        assert!(parse_page_indices("4-7", 5).is_err());
    }

    #[test]
    fn reversed_range_is_rejected() {
        assert!(parse_page_indices("3-1", 5).is_err());
    }

    #[test]
    fn non_numeric_input_is_rejected() {
        assert!(parse_page_indices("abc", 5).is_err());
        assert!(parse_page_indices("1-x", 5).is_err());
    }

    #[test]
    fn empty_selection_is_rejected() {
        assert!(parse_page_indices("", 5).is_err());
        assert!(parse_page_indices("   ", 5).is_err());
        assert!(parse_page_indices(",", 5).is_err());
    }
}
