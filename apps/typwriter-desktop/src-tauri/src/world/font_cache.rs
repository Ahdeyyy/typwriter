//! Persistent, directory-mtime-validated cache of scanned font metadata.
//!
//! Cold-starting `typst_kit::fonts::system()` opens and parses every font file
//! on the machine single-threaded via `fontdb`, costing 1–4+ seconds on every
//! launch before the first compile or IDE query can run. `FontInfo` is small
//! and serde-serializable, and `FontStore` loads font bytes lazily via
//! `FontPath`, so caching `(FontPath, FontInfo)` keyed by watched font
//! directories' modification times turns warm-cache startup from seconds into
//! ~10–25 ms.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Instant, UNIX_EPOCH};

use log::{info, warn};
use serde::{Deserialize, Serialize};
use typst::text::FontInfo;
use typst_kit::fonts::{self, FontPath, FontStore};

const CACHE_VERSION: u32 = 1;
const CACHE_FILENAME: &str = "font-index-v1.json.zst";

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
struct FontCacheFile {
    version: u32,
    app_version: String,
    include_system: bool,
    extra_dirs: Vec<PathBuf>,
    dir_stamps: Vec<DirStamp>,
    faces: Vec<CachedFace>,
}

fn stamp_dir(path: &Path) -> DirStamp {
    match fs::metadata(path) {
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

fn standard_system_font_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    #[cfg(target_os = "windows")]
    {
        if let Ok(windir) = std::env::var("WINDIR") {
            dirs.push(PathBuf::from(windir).join("Fonts"));
        } else {
            dirs.push(PathBuf::from(r"C:\Windows\Fonts"));
        }
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            dirs.push(PathBuf::from(local).join("Microsoft").join("Windows").join("Fonts"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        dirs.push(PathBuf::from("/System/Library/Fonts"));
        dirs.push(PathBuf::from("/Library/Fonts"));
        if let Ok(home) = std::env::var("HOME") {
            dirs.push(PathBuf::from(home).join("Library").join("Fonts"));
        }
    }
    #[cfg(target_os = "linux")]
    {
        dirs.push(PathBuf::from("/usr/share/fonts"));
        dirs.push(PathBuf::from("/usr/local/share/fonts"));
        if let Ok(home) = std::env::var("HOME") {
            dirs.push(PathBuf::from(&home).join(".local/share/fonts"));
            dirs.push(PathBuf::from(home).join(".fonts"));
        }
    }
    dirs
}

fn cache_path(cache_dir: &Path) -> PathBuf {
    cache_dir.join(CACHE_FILENAME)
}

fn try_load_cached(
    cache_dir: &Path,
    extra_dirs: &[PathBuf],
    include_system: bool,
) -> Option<FontStore> {
    let path = cache_path(cache_dir);
    let compressed = fs::read(&path).ok()?;
    let json = zstd::decode_all(&compressed[..]).ok()?;
    let cached: FontCacheFile = serde_json::from_slice(&json).ok()?;

    if cached.version != CACHE_VERSION
        || cached.app_version != env!("CARGO_PKG_VERSION")
        || cached.include_system != include_system
        || cached.extra_dirs != extra_dirs
    {
        return None;
    }

    // Validate every tracked font directory's existence + mtime. Any added,
    // removed, or replaced font file bumps its parent directory's mtime.
    for stamp in &cached.dir_stamps {
        if stamp_dir(&stamp.path) != *stamp {
            return None;
        }
    }

    let mut store = FontStore::new();
    store.extend(fonts::embedded());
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

fn save_cache_async(cache_dir: PathBuf, file: FontCacheFile) {
    let _ = std::thread::Builder::new()
        .name("font-cache-save".into())
        .spawn(move || {
            let path = cache_path(&cache_dir);
            if let Some(parent) = path.parent() {
                if let Err(err) = fs::create_dir_all(parent) {
                    warn!("font_cache: create_dir_all failed err=\"{err}\"");
                    return;
                }
            }
            let Ok(json) = serde_json::to_vec(&file) else {
                return;
            };
            let Ok(compressed) = zstd::encode_all(&json[..], 1) else {
                return;
            };
            let tmp = path.with_extension("zst.tmp");
            if let Err(err) = fs::write(&tmp, &compressed) {
                warn!("font_cache: write failed err=\"{err}\"");
                return;
            }
            if let Err(err) = fs::rename(&tmp, &path) {
                let _ = fs::remove_file(&tmp);
                warn!("font_cache: rename failed err=\"{err}\"");
            }
        });
}

/// Build a [`FontStore`], loading from the on-disk metadata cache when all
/// tracked font directories are unchanged, and persisting the fresh index
/// asynchronously on a cache miss.
pub fn load_or_scan_font_store(
    cache_dir: Option<&Path>,
    extra_dirs: &[PathBuf],
    include_system: bool,
) -> FontStore {
    let t = Instant::now();
    if let Some(dir) = cache_dir {
        if let Some(store) = try_load_cached(dir, extra_dirs, include_system) {
            info!(
                "font_cache: cache hit ({:.1}ms)",
                t.elapsed().as_secs_f64() * 1000.0
            );
            return store;
        }
    }

    let mut store = FontStore::new();
    store.extend(fonts::embedded());

    let mut cached_faces: Vec<CachedFace> = Vec::new();
    let mut watched_dirs: BTreeSet<PathBuf> = BTreeSet::new();

    if include_system {
        for d in standard_system_font_dirs() {
            watched_dirs.insert(d);
        }
        for (fp, info) in fonts::system() {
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

    for dir in extra_dirs {
        watched_dirs.insert(dir.clone());
        for (fp, info) in fonts::scan(dir) {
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

    info!(
        "font_cache: cold scan completed ({} faces, {:.1}ms)",
        cached_faces.len(),
        t.elapsed().as_secs_f64() * 1000.0
    );

    if let Some(dir) = cache_dir {
        let dir_stamps = watched_dirs.iter().map(|d| stamp_dir(d)).collect();
        let file = FontCacheFile {
            version: CACHE_VERSION,
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            include_system,
            extra_dirs: extra_dirs.to_vec(),
            dir_stamps,
            faces: cached_faces,
        };
        save_cache_async(dir.to_path_buf(), file);
    }

    store
}
