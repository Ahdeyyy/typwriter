// App-wide font source: a user-chosen folder whose fonts are loaded into the
// compiler. On Android a plain filesystem path is not reachable (scoped
// storage), so a folder picked via the SAF directory picker is stored as a
// persisted content-tree URI and its fonts are read through
// `tauri-plugin-android-fs`. On desktop (the dev loop) a normal path is used.
//
// The chosen source is persisted to `<app_data>/fonts_source.json`. Fonts are
// loaded on a background thread — at startup (`load_in_background` from the
// setup hook) and again right after the user picks/clears a folder — and
// swapped into the world via `MobileWorld::install_fonts`. Nothing here may
// run on the main thread: SAF reads are blocking plugin calls.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Instant, UNIX_EPOCH},
};

use log::{error, info, warn};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};
use tauri_plugin_android_fs::FsUri;
use typst::text::FontInfo;
use typst_kit::fonts::{self as kit_fonts, FontPath, FontStore};

use crate::world::MobileWorld;

const FONT_CACHE_VERSION: u32 = 1;
const FONT_INDEX_FILENAME: &str = "font-index-v1.json";

#[derive(Serialize, Deserialize, PartialEq, Eq)]
struct DirStamp {
    path: PathBuf,
    exists: bool,
    mtime_secs: u64,
    mtime_nanos: u32,
}

#[derive(Serialize, Deserialize)]
struct CachedFace {
    path: PathBuf,
    index: u32,
    info: FontInfo,
}

#[derive(Serialize, Deserialize)]
struct FontIndexFile {
    version: u32,
    app_version: String,
    dirs: Vec<PathBuf>,
    dir_stamps: Vec<DirStamp>,
    faces: Vec<CachedFace>,
}

fn stamp_dir(path: &Path) -> DirStamp {
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_dir() => {
            let (mtime_secs, mtime_nanos) = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| (d.as_secs(), d.subsec_nanos()))
                .unwrap_or((0, 0));
            DirStamp {
                path: path.to_path_buf(),
                exists: true,
                mtime_secs,
                mtime_nanos,
            }
        }
        _ => DirStamp {
            path: path.to_path_buf(),
            exists: false,
            mtime_secs: 0,
            mtime_nanos: 0,
        },
    }
}

fn try_load_cached_dirs(cache_dir: &Path, dirs: &[PathBuf]) -> Option<FontStore> {
    let raw = std::fs::read(cache_dir.join(FONT_INDEX_FILENAME)).ok()?;
    let cached: FontIndexFile = serde_json::from_slice(&raw).ok()?;
    if cached.version != FONT_CACHE_VERSION
        || cached.app_version != env!("CARGO_PKG_VERSION")
        || cached.dirs != dirs
    {
        return None;
    }
    for stamp in &cached.dir_stamps {
        if stamp_dir(&stamp.path) != *stamp {
            return None;
        }
    }
    let mut store = FontStore::new();
    store.extend(kit_fonts::embedded());
    for face in cached.faces {
        store.push((
            FontPath {
                path: face.path,
                index: face.index,
            },
            face.info,
        ));
    }
    Some(store)
}

fn save_font_index_async(cache_dir: PathBuf, index: FontIndexFile) {
    use std::sync::atomic::{AtomicU64, Ordering};
    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let _ = std::thread::Builder::new()
        .name("font-index-save".into())
        .spawn(move || {
            let path = cache_dir.join(FONT_INDEX_FILENAME);
            if let Some(parent) = path.parent() {
                if std::fs::create_dir_all(parent).is_err() {
                    return;
                }
            }
            let Ok(json) = serde_json::to_vec(&index) else {
                return;
            };
            let tmp = cache_dir.join(format!(
                "{FONT_INDEX_FILENAME}.{}.{seq}.tmp",
                std::process::id()
            ));
            if std::fs::write(&tmp, &json).is_err() {
                return;
            }
            if std::fs::rename(&tmp, &path).is_err() {
                let _ = std::fs::remove_file(&tmp);
            }
        });
}

/// A `FontStore` holding only the embedded fonts — the synchronous fallback
/// installed at construction, before the background load finishes.
pub fn embedded_store() -> FontStore {
    let mut store = FontStore::new();
    store.extend(kit_fonts::embedded());
    store
}

/// Build the full font set: embedded fonts, fonts scanned from regular
/// directories (accelerated by a directory-mtime-validated on-disk metadata
/// cache), and fonts parsed out of raw buffers (SAF entries lacking metadata).
pub fn build_font_store(
    cache_dir: Option<&Path>,
    dirs: &[PathBuf],
    buffers: Vec<Vec<u8>>,
) -> FontStore {
    let t = Instant::now();
    let extra_buffers = buffers.len();
    let mut store = if let Some(cache) = cache_dir.filter(|_| !dirs.is_empty()) {
        if let Some(hit) = try_load_cached_dirs(cache, dirs) {
            info!(
                "fonts: index cache hit ({:.1}ms)",
                t.elapsed().as_secs_f64() * 1000.0
            );
            hit
        } else {
            scan_dirs_and_save_index(Some(cache), dirs)
        }
    } else {
        scan_dirs_and_save_index(None, dirs)
    };

    for buffer in buffers {
        let len = buffer.len();
        let bytes = typst::foundations::Bytes::new(buffer);
        let mut faces = 0;
        for font in typst::text::Font::iter(bytes) {
            let info = font.info().clone();
            store.push((font, info));
            faces += 1;
        }
        if faces == 0 {
            // A file that looked like a font but typst couldn't parse — most
            // often a partial download or a format typst doesn't read.
            warn!("fonts: a {len}-byte font buffer yielded no faces");
        }
    }

    // Families, not faces: this is the number the user recognises from the
    // font picker, and the one worth having in a bug report.
    let total = store.book().families().count();
    info!(
        "fonts: {total} families ({} scanned dirs, {extra_buffers} extra buffers, {:.1}ms)",
        dirs.len(),
        t.elapsed().as_secs_f64() * 1000.0
    );
    store
}

fn scan_dirs_and_save_index(cache_dir: Option<&Path>, dirs: &[PathBuf]) -> FontStore {
    let mut store = FontStore::new();
    store.extend(kit_fonts::embedded());
    let mut cached_faces: Vec<CachedFace> = Vec::new();
    let mut watched_dirs: BTreeSet<PathBuf> = BTreeSet::new();

    for dir in dirs {
        watched_dirs.insert(dir.clone());
        for (fp, info) in kit_fonts::scan(dir) {
            if let Some(parent) = fp.path.parent() {
                watched_dirs.insert(parent.to_path_buf());
            }
            if cache_dir.is_some() {
                cached_faces.push(CachedFace {
                    path: fp.path.clone(),
                    index: fp.index,
                    info: info.clone(),
                });
            }
            store.push((fp, info));
        }
    }

    if let Some(cache) = cache_dir {
        let dir_stamps = watched_dirs.iter().map(|d| stamp_dir(d)).collect();
        let file = FontIndexFile {
            version: FONT_CACHE_VERSION,
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            dirs: dirs.to_vec(),
            dir_stamps,
            faces: cached_faces,
        };
        save_font_index_async(cache.to_path_buf(), file);
    }
    store
}

/// Load the user's extra fonts on a background thread and install the result
/// into the world. Called from the setup hook and after every pick/clear so
/// font changes apply without an app restart. A corrupt font file or a hung
/// SAF read must never take the app down: panics fall back to embedded-only.
pub fn load_in_background(app: AppHandle, world: Arc<MobileWorld>) {
    use std::sync::atomic::{AtomicU64, Ordering};
    static FONT_LOAD_GEN: AtomicU64 = AtomicU64::new(0);
    let gen = FONT_LOAD_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    // Marked before the thread starts, so a `get_fonts_status` issued straight
    // after a pick can't catch the gap and report the pre-load count as final.
    world.begin_font_load();
    std::thread::spawn(move || {
        let store = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let cache_dir = app.path().app_cache_dir().ok();
            let (dirs, buffers) = load_extra_fonts(&app, cache_dir.as_deref());
            build_font_store(cache_dir.as_deref(), &dirs, buffers)
        }))
        .unwrap_or_else(|_| {
            error!("fonts: background load panicked; falling back to embedded fonts");
            embedded_store()
        });
        // Only install if no newer font reload superseded this one while our
        // scan was in flight.
        if FONT_LOAD_GEN.load(Ordering::SeqCst) == gen {
            world.install_fonts(store);
        }
        world.end_font_load();
    });
}

/// Where the app-wide fonts come from.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FontsSource {
    /// A regular filesystem directory (desktop dev loop, or a path that
    /// `std::fs` can reach).
    Path { path: String },
    /// A SAF content-tree URI picked on Android, with a display name.
    Saf { uri: FsUri, name: String },
}

impl FontsSource {
    /// A short human-readable label for the settings UI.
    pub fn display_name(&self) -> String {
        match self {
            FontsSource::Path { path } => PathBuf::from(path)
                .file_name()
                .and_then(|n| n.to_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| path.clone()),
            FontsSource::Saf { name, .. } => name.clone(),
        }
    }
}

/// What the settings sheet shows for the app-wide fonts folder.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FontsStatus {
    /// Display name of the chosen folder, or `None` when none is set.
    pub folder: Option<String>,
    /// Font families the compiler can use right now — embedded plus whatever
    /// the folder contributed. A folder that is set while this stays at the
    /// embedded baseline is the visible symptom of fonts failing to load.
    pub family_count: usize,
    /// Whether a background load is still running. `family_count` only means
    /// "that's all there was" once this is `false`; reported earlier it is just
    /// the pre-load figure, which reads as a folder that yielded nothing.
    pub loading: bool,
}

fn source_file(app: &AppHandle) -> Result<PathBuf, String> {
    let app_data = app.path().app_data_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&app_data).map_err(|e| e.to_string())?;
    Ok(app_data.join("fonts_source.json"))
}

/// Display name of the persisted fonts source, if any — the settings UI reads
/// this on open so the backend stays the single source of truth.
pub fn source_display_name(app: &AppHandle) -> Option<String> {
    read_source(app).map(|s| s.display_name())
}

/// Read the persisted fonts source, if any.
pub fn read_source(app: &AppHandle) -> Option<FontsSource> {
    let file = source_file(app).ok()?;
    let data = std::fs::read_to_string(file).ok()?;
    serde_json::from_str(&data).ok()
}

fn write_source(app: &AppHandle, source: &FontsSource) -> Result<(), String> {
    let file = source_file(app)?;
    let data = serde_json::to_string(source).map_err(|e| e.to_string())?;
    std::fs::write(file, data).map_err(|e| e.to_string())
}

/// Clear the persisted fonts source, releasing any SAF permission.
pub fn clear_source(app: &AppHandle) -> Result<(), String> {
    if let Some(FontsSource::Saf { uri, .. }) = read_source(app) {
        #[cfg(target_os = "android")]
        {
            use tauri_plugin_android_fs::AndroidFsExt;
            let _ = app
                .android_fs()
                .picker()
                .release_persisted_uri_permission(&uri);
        }
        let _ = &uri; // only used on android
    }
    if let Ok(file) = source_file(app) {
        let _ = std::fs::remove_file(file);
    }
    Ok(())
}

/// Open the platform directory picker, persist the chosen folder as the fonts
/// source, and return its display name. Returns `None` if the user cancels.
pub fn pick(app: &AppHandle) -> Result<Option<String>, String> {
    #[cfg(target_os = "android")]
    {
        use tauri_plugin_android_fs::AndroidFsExt;
        let api = app.android_fs();
        let Some(uri) = api
            .picker()
            .pick_dir(None, false)
            .map_err(|e| e.to_string())?
        else {
            return Ok(None);
        };
        // Persist so the folder is still readable after a restart.
        api.picker()
            .persist_uri_permission(&uri)
            .map_err(|e| e.to_string())?;
        let name = api
            .get_name(&uri)
            .unwrap_or_else(|_| "Selected folder".to_string());
        let source = FontsSource::Saf {
            uri,
            name: name.clone(),
        };
        write_source(app, &source)?;
        Ok(Some(name))
    }

    #[cfg(not(target_os = "android"))]
    {
        use tauri_plugin_dialog::DialogExt;
        let Some(picked) = app.dialog().file().blocking_pick_folder() else {
            return Ok(None);
        };
        let path = picked.into_path().map_err(|e| e.to_string())?;
        let source = FontsSource::Path {
            path: path.to_string_lossy().into_owned(),
        };
        let name = source.display_name();
        write_source(app, &source)?;
        Ok(Some(name))
    }
}

/// The font directories and raw font buffers to load at startup. Directories go
/// through `typst_kit::fonts::scan` (std::fs, accelerated by `font-index-v1.json`);
/// SAF trees mirror stamped font files into `<app_cache_dir>/saf-fonts/` so warm
/// starts skip SAF reads and keep font bytes lazy on disk, falling back to raw
/// buffers only when a provider omits size/mtime metadata.
pub fn load_extra_fonts(
    app: &AppHandle,
    cache_dir: Option<&Path>,
) -> (Vec<PathBuf>, Vec<Vec<u8>>) {
    let mut dirs = Vec::new();
    let mut buffers = Vec::new();

    // The conventional folder is always reachable via std::fs.
    if let Ok(docs) = app.path().document_dir() {
        let conventional = docs.join("Typwriter").join("Fonts");
        if conventional.is_dir() {
            dirs.push(conventional);
        }
    }

    match read_source(app) {
        Some(FontsSource::Path { path }) => {
            let p = PathBuf::from(&path);
            if !p.is_dir() {
                error!("fonts: configured folder is not readable: {path}");
            } else if !dirs.contains(&p) {
                dirs.push(p);
            }
        }
        // A picker can hand back a plain `file://` URI (some providers do, and
        // so does a desktop-picked folder that was later opened on Android).
        // Those are reachable with `std::fs`, so scan them like any directory
        // instead of paying for a SAF read per file.
        Some(FontsSource::Saf { uri, name }) => match uri.to_path().filter(|p| p.is_dir()) {
            Some(p) if !dirs.contains(&p) => dirs.push(p),
            Some(_) => {}
            None => {
                let cached_dir = collect_saf_fonts(app, &uri, cache_dir, &mut buffers);
                let has_cached = cached_dir.is_some();
                if let Some(dir) = cached_dir {
                    if !dirs.contains(&dir) {
                        dirs.push(dir);
                    }
                }
                if !has_cached && buffers.is_empty() {
                    error!(
                        "fonts: no font files found under the chosen folder {name:?} ({}) — \
                         the permission may have been revoked, or it holds no .ttf/.otf files",
                        uri.uri
                    );
                }
            }
        },
        None => info!("fonts: no fonts folder chosen"),
    }

    info!(
        "fonts: {} dir(s) to scan, {} uncached file(s) read over SAF",
        dirs.len(),
        buffers.len()
    );
    (dirs, buffers)
}

/// File extensions `typst::text::Font::iter` can parse: TrueType, OpenType, and
/// their collections.
const FONT_EXTENSIONS: [&str; 4] = [".ttf", ".otf", ".ttc", ".otc"];

/// MIME types that carry one of [`FONT_EXTENSIONS`]' formats.
///
/// Deliberately an allowlist rather than "contains `font`": `font/woff`,
/// `font/woff2` and `application/vnd.ms-fontobject` are font MIME types that
/// typst yields no faces for, and matching them means reading the whole file
/// over SAF only to throw it away.
const FONT_MIME_TYPES: [&str; 9] = [
    "font/ttf",
    "font/otf",
    "font/sfnt",
    "font/collection",
    "application/font-sfnt",
    "application/x-font-ttf",
    "application/x-font-otf",
    "application/x-font-truetype",
    "application/x-font-opentype",
];

/// Whether a directory entry looks like a font typst can read.
///
/// Either signal is enough. The display name is the usual one, but SAF providers
/// hand back names with the extension stripped — and a family name can carry
/// dots of its own ("Noto.Sans.Regular"), so "has a dot" says nothing about what
/// the file is. A provider that reports one of the exact types above has told us
/// more than the name can, so it wins on its own.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn is_font_entry(name: Option<&str>, mime_type: Option<&str>) -> bool {
    let by_name = name.is_some_and(|name| {
        let lower = name.to_ascii_lowercase();
        FONT_EXTENSIONS.iter().any(|ext| lower.ends_with(ext))
    });
    by_name
        || mime_type.is_some_and(|m| {
            // Providers may append parameters: `font/ttf; charset=binary`.
            let base = m.split(';').next().unwrap_or(m).trim().to_ascii_lowercase();
            FONT_MIME_TYPES.contains(&base.as_str())
        })
}

#[cfg(target_os = "android")]
fn font_cache_ext(name: Option<&str>, mime_type: Option<&str>) -> &'static str {
    if let Some(name) = name {
        let lower = name.to_ascii_lowercase();
        for ext in FONT_EXTENSIONS {
            if lower.ends_with(ext) {
                return ext;
            }
        }
    }
    if let Some(m) = mime_type {
        let base = m.split(';').next().unwrap_or(m).trim().to_ascii_lowercase();
        if base.contains("otf") || base.contains("opentype") {
            return ".otf";
        }
        if base.contains("collection") {
            return ".ttc";
        }
    }
    ".ttf"
}

#[cfg(target_os = "android")]
fn stable_hash64(s: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

/// Recursively collect font files from a SAF content-tree.
///
/// Entries that report size + modification time are mirrored into
/// `<app_cache_dir>/saf-fonts/<tree_hash>/` so subsequent launches skip SAF
/// reads completely and let `FontStore` load font bytes lazily from disk.
/// Enumeration remains lenient via `read_dir_with_options` (`OptionalEntry`),
/// and any entry missing size/mtime falls back to reading straight into `out`.
#[cfg(target_os = "android")]
fn collect_saf_fonts(
    app: &AppHandle,
    root: &FsUri,
    cache_dir: Option<&Path>,
    out: &mut Vec<Vec<u8>>,
) -> Option<PathBuf> {
    use std::collections::HashMap;
    use tauri_plugin_android_fs::{AndroidFsExt, EntryOptions, OptionalEntry};

    /// Directories to walk before giving up (a picked tree should be small;
    /// this only guards against someone choosing their whole SD card).
    const MAX_DIRS: u32 = 64;
    const SAF_MANIFEST: &str = ".saf-manifest.json";

    let mirror_dir = cache_dir.and_then(|base| {
        let dir = base
            .join("saf-fonts")
            .join(format!("{:016x}", stable_hash64(&root.uri)));
        std::fs::create_dir_all(&dir).ok()?;
        Some(dir)
    });
    let manifest: HashMap<String, (u64, u64, u32)> = mirror_dir
        .as_ref()
        .and_then(|dir| std::fs::read(dir.join(SAF_MANIFEST)).ok())
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .unwrap_or_default();
    let mut next_manifest: HashMap<String, (u64, u64, u32)> = HashMap::new();
    let mut mirror_has_files = false;
    let mut manifest_dirty = false;

    let api = app.android_fs();
    let options = EntryOptions {
        uri: true,
        name: true,
        mime_type: true,
        last_modified: true,
        len: true,
    };
    let mut stack = vec![root.clone()];
    let mut visited = 0u32;
    while let Some(dir) = stack.pop() {
        visited += 1;
        if visited > MAX_DIRS {
            warn!("fonts: stopped after {MAX_DIRS} folders; pick a smaller fonts folder");
            break;
        }
        let entries = match api.read_dir_with_options(&dir, options) {
            Ok(entries) => entries,
            Err(e) => {
                warn!("fonts: read_dir failed for {}: {e}", dir.uri);
                continue;
            }
        };
        log::debug!("fonts: {} entries under {}", entries.len(), dir.uri);
        for entry in entries {
            match entry {
                OptionalEntry::Dir { uri, .. } => {
                    if let Some(uri) = uri {
                        stack.push(uri);
                    }
                }
                OptionalEntry::File {
                    uri,
                    name,
                    mime_type,
                    last_modified,
                    len,
                    ..
                } => {
                    if !is_font_entry(name.as_deref(), mime_type.as_deref()) {
                        continue;
                    }
                    let Some(uri) = uri else { continue };
                    let label = name.as_deref().unwrap_or(uri.uri.as_str());

                    let stamp = len.zip(last_modified).and_then(|(l, m)| {
                        let d = m.duration_since(UNIX_EPOCH).ok()?;
                        Some((l, d.as_secs(), d.subsec_nanos()))
                    });

                    if let (Some(dir), Some(stamp)) = (&mirror_dir, stamp) {
                        let ext = font_cache_ext(name.as_deref(), mime_type.as_deref());
                        let file_name = format!("{:016x}{ext}", stable_hash64(&uri.uri));
                        let cached_path = dir.join(&file_name);
                        if manifest.get(&file_name) == Some(&stamp) && cached_path.is_file() {
                            next_manifest.insert(file_name, stamp);
                            mirror_has_files = true;
                            continue;
                        }
                        match api.read(&uri) {
                            Ok(bytes) => {
                                info!("fonts: cached \"{label}\" ({} bytes)", bytes.len());
                                let tmp = dir.join(format!("{file_name}.tmp"));
                                if std::fs::write(&tmp, &bytes).is_ok()
                                    && std::fs::rename(&tmp, &cached_path).is_ok()
                                {
                                    next_manifest.insert(file_name, stamp);
                                    mirror_has_files = true;
                                    manifest_dirty = true;
                                } else {
                                    let _ = std::fs::remove_file(&tmp);
                                    out.push(bytes);
                                }
                            }
                            Err(e) => warn!("fonts: read \"{label}\" failed: {e}"),
                        }
                    } else {
                        match api.read(&uri) {
                            Ok(bytes) => {
                                info!("fonts: read \"{label}\" ({} bytes)", bytes.len());
                                out.push(bytes);
                            }
                            Err(e) => warn!("fonts: read \"{label}\" failed: {e}"),
                        }
                    }
                }
            }
        }
    }

    if let Some(dir) = mirror_dir {
        // Prune removed fonts from the mirror so deleted fonts stop loading.
        for old_name in manifest.keys() {
            if !next_manifest.contains_key(old_name) {
                let _ = std::fs::remove_file(dir.join(old_name));
                manifest_dirty = true;
            }
        }
        if manifest_dirty {
            if let Ok(json) = serde_json::to_vec(&next_manifest) {
                let _ = std::fs::write(dir.join(SAF_MANIFEST), json);
            }
        }
        if mirror_has_files {
            return Some(dir);
        }
    }
    None
}

#[cfg(not(target_os = "android"))]
fn collect_saf_fonts(
    _app: &AppHandle,
    _root: &FsUri,
    _cache_dir: Option<&Path>,
    _out: &mut Vec<Vec<u8>>,
) -> Option<PathBuf> {
    // SAF is Android-only; on desktop the picker always yields a `Path`.
    None
}

#[cfg(test)]
mod tests {
    use super::is_font_entry;

    #[test]
    fn accepts_font_extensions_regardless_of_case_or_mime() {
        assert!(is_font_entry(Some("Inter-Regular.ttf"), None));
        assert!(is_font_entry(
            Some("Inter-Regular.OTF"),
            Some("application/octet-stream")
        ));
        assert!(is_font_entry(Some("Fonts.ttc"), None));
    }

    #[test]
    fn rejects_other_file_types() {
        assert!(!is_font_entry(Some("readme.txt"), None));
        assert!(!is_font_entry(Some("cover.png"), Some("image/png")));
        assert!(!is_font_entry(Some("licence.txt"), Some("text/plain")));
    }

    #[test]
    fn rejects_font_formats_typst_cannot_parse() {
        // Font MIME types all — and all useless to us. Matching them would mean
        // reading the whole file over SAF only to get no faces out of it.
        assert!(!is_font_entry(Some("Inter"), Some("font/woff")));
        assert!(!is_font_entry(Some("Inter"), Some("font/woff2")));
        assert!(!is_font_entry(
            Some("Inter"),
            Some("application/vnd.ms-fontobject")
        ));
        assert!(!is_font_entry(Some("Inter-Regular.woff2"), None));
    }

    #[test]
    fn falls_back_to_mime_when_the_name_carries_no_usable_extension() {
        // Some SAF providers hand back a display name with the extension
        // stripped; the MIME type is the only signal left.
        assert!(is_font_entry(Some("Inter Regular"), Some("font/ttf")));
        assert!(is_font_entry(
            Some("Inter Regular"),
            Some("application/x-font-ttf")
        ));
        // Parameters after the type must not defeat the match.
        assert!(is_font_entry(
            Some("Inter Regular"),
            Some("font/ttf; charset=binary")
        ));
        // A family name can carry dots without any of them being an extension.
        assert!(is_font_entry(Some("Noto.Sans.Regular"), Some("font/ttf")));
        assert!(!is_font_entry(Some("Inter Regular"), Some("text/plain")));
        assert!(!is_font_entry(Some("Inter Regular"), None));
        assert!(!is_font_entry(None, None));
    }
}
