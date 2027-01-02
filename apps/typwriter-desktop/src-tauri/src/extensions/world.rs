//! Isolated `typst::World` for evaluating Typst-scripted extensions.
//!
//! Security boundaries enforced structurally by this `World`:
//! - **Filesystem sandbox:** Only files inside the extension's own bundle
//!   (an in-memory virtual map/snapshot for built-in and workspace extensions,
//!   or a canonicalized on-disk directory for user extensions) are readable.
//! - **No Typst Universe downloads:** `VirtualRoot::Package(_)` is denied.
//! - **No WASM plugins:** `plugin` is stripped from both `global` and `std`
//!   scopes in the shared extension `Library`, AND `.wasm` paths or `\0asm`
//!   magic headers are rejected in `read_bytes`.
//! - **Zero font scanning:** Shares a single static empty `FontStore` so
//!   evaluation never waits on system font discovery.

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Weak};
use std::time::SystemTime;

use chrono::Datelike;
use parking_lot::Mutex;
use serde_json::Value as JsonValue;
use typst::diag::{FileError, FileResult};
use typst::foundations::{Binding, Bytes, Datetime, Duration, Module, Scope, Value};
use typst::syntax::package::{PackageSpec, PackageVersion};
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World};
use typst_kit::fonts::FontStore;

/// Maximum bytes readable from any single file inside an extension bundle.
pub const MAX_EXTENSION_FILE_BYTES: usize = 2 * 1024 * 1024;

/// WebAssembly binary magic header (`\0asm`).
const WASM_MAGIC: &[u8; 4] = b"\0asm";

/// Embedded `@typwriter/ext:0.1.0` virtual helper package available to all extensions.
const EXT_SDK_TOML: &str = r#"[package]
name = "ext"
version = "0.1.0"
entrypoint = "lib.typ"
authors = ["Typwriter"]
description = "Built-in helper SDK for Typwriter extensions"
"#;
const EXT_SDK_LIB: &str = include_str!("builtin_scripts/ext_sdk.typ");

fn is_typwriter_sdk(spec: &PackageSpec) -> bool {
    spec.namespace == "typwriter"
        && spec.name == "ext"
        && spec.version
            == PackageVersion {
                major: 0,
                minor: 1,
                patch: 0,
            }
}

fn is_peer_ext_package(spec: &PackageSpec) -> bool {
    spec.namespace == "ext"
        && spec.version
            == PackageVersion {
                major: 0,
                minor: 1,
                patch: 0,
            }
}

/// A resolved peer extension exposed to a caller that explicitly declared
/// `uses = ["<id>"]` in its `extension.toml`.
#[derive(Clone, Debug)]
pub struct PeerExtension {
    pub id: String,
    pub available: bool,
    pub entry: String,
    pub exports: Vec<String>,
    pub settings: HashMap<String, JsonValue>,
    pub source: Option<ExtensionSource>,
    pub fingerprint: u64,
}

impl PeerExtension {
    pub fn unavailable(id: impl Into<String>) -> Self {
        let id = id.into();
        let mut h = DefaultHasher::new();
        id.hash(&mut h);
        false.hash(&mut h);
        Self {
            id,
            available: false,
            entry: String::new(),
            exports: Vec::new(),
            settings: HashMap::new(),
            source: None,
            fingerprint: h.finish(),
        }
    }
}

pub fn compute_peers_fingerprint(peers: &[PeerExtension]) -> u64 {
    let mut h = DefaultHasher::new();
    peers.len().hash(&mut h);
    for p in peers {
        p.id.hash(&mut h);
        p.available.hash(&mut h);
        p.fingerprint.hash(&mut h);
    }
    h.finish()
}

fn escape_typst_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

fn json_to_typst_literal(val: &JsonValue) -> String {
    match val {
        JsonValue::Null => "none".to_string(),
        JsonValue::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        JsonValue::Number(n) => n.to_string(),
        JsonValue::String(s) => format!("\"{}\"", escape_typst_string(s)),
        JsonValue::Array(arr) => {
            if arr.is_empty() {
                "()".to_string()
            } else if arr.len() == 1 {
                format!("({},)", json_to_typst_literal(&arr[0]))
            } else {
                let items: Vec<String> = arr.iter().map(json_to_typst_literal).collect();
                format!("({})", items.join(", "))
            }
        }
        JsonValue::Object(map) => {
            if map.is_empty() {
                "(:)".to_string()
            } else {
                let mut keys: Vec<&String> = map.keys().collect();
                keys.sort();
                let entries: Vec<String> = keys
                    .into_iter()
                    .map(|k| {
                        format!(
                            "\"{}\": {}",
                            escape_typst_string(k),
                            json_to_typst_literal(&map[k])
                        )
                    })
                    .collect();
                format!("({})", entries.join(", "))
            }
        }
    }
}

fn settings_to_typst_dict(settings: &HashMap<String, JsonValue>) -> String {
    if settings.is_empty() {
        return "(:)".to_string();
    }
    let mut keys: Vec<&String> = settings.keys().collect();
    keys.sort();
    let entries: Vec<String> = keys
        .into_iter()
        .map(|k| {
            format!(
                "\"{}\": {}",
                escape_typst_string(k),
                json_to_typst_literal(&settings[k])
            )
        })
        .collect();
    format!("({})", entries.join(", "))
}

/// Shared sandboxed standard library constructed once per process.
///
/// Removes `plugin` from `global`, `std`, and `math` scopes so an extension
/// cannot execute WebAssembly even via `plugin(bytes(...))` or a renamed file.
static EXT_LIBRARY: LazyLock<LazyHash<Library>> = LazyLock::new(|| {
    let mut lib = Library::builder().build();
    lib.global = strip_binding_from_module(&lib.global, "plugin");
    lib.math = strip_binding_from_module(&lib.math, "plugin");
    if let Value::Module(std_mod) = lib.std.read() {
        let stripped = strip_binding_from_module(std_mod, "plugin");
        lib.std = Binding::detached(Value::Module(stripped));
    }
    LazyHash::new(lib)
});

/// Shared empty font store (zero system font discovery overhead).
static EMPTY_FONTS: LazyLock<FontStore> = LazyLock::new(FontStore::new);

fn strip_binding_from_module(module: &Module, forbidden: &str) -> Module {
    let mut new_scope = Scope::new();
    for (name, binding) in module.scope().iter() {
        if name.as_str() == forbidden {
            continue;
        }
        new_scope.bind(name.clone(), binding.clone());
    }
    let mut out = module.clone();
    *out.scope_mut() = new_scope;
    out
}

/// Maximum number of user-installed (`Directory`) extension modules kept in RAM
/// simultaneously so installing many extensions never grows memory unboundedly.
const MAX_CACHED_DIR_MODULES: usize = 8;

/// Tracks the most recently cached directory bundles so we can evict the oldest
/// cached `Module` when `MAX_CACHED_DIR_MODULES` is exceeded.
static DIR_CACHE_RING: LazyLock<Mutex<VecDeque<Weak<DirectoryBundle>>>> =
    LazyLock::new(|| Mutex::new(VecDeque::new()));

/// Backing storage for an extension's files.
#[derive(Clone, Debug)]
pub enum ExtensionSource {
    /// Immutable in-memory file bundle (built-in extensions, unit tests, and
    /// hashed workspace extensions that are snapshotted at trust time to
    /// prevent post-trust TOCTOU disk mutation). Caches its evaluated Typst
    /// module lazily across invocations.
    Memory(Arc<MemoryBundle>),
    /// Directory on disk (user-installed extensions). Caches its evaluated
    /// Typst module keyed by `(path, mtime, len)` of every read file, bounded
    /// globally to `MAX_CACHED_DIR_MODULES`, so edits take effect immediately
    /// while warm calls stay sub-millisecond.
    Directory(Arc<DirectoryBundle>),
}

#[derive(Debug)]
struct CachedDirModule {
    entry: String,
    peers_fp: u64,
    world: Arc<ExtensionWorld>,
    module: Module,
}

#[derive(Debug)]
pub struct DirectoryBundle {
    dir: PathBuf,
    cached_module: Mutex<Option<CachedDirModule>>,
}

impl DirectoryBundle {
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub(crate) fn cached_module(
        &self,
        entry: &str,
        peers_fp: u64,
    ) -> Option<(Arc<ExtensionWorld>, Module)> {
        let mut guard = self.cached_module.lock();
        let cached = guard.as_ref()?;
        if cached.entry != entry || cached.peers_fp != peers_fp {
            return None;
        }
        // Check live stamps from `cached.world` so files read lazily inside
        // command/hook handlers (after module eval) also invalidate the cache.
        let stamps = cached.world.read_stamps();
        let fresh = !stamps.is_empty()
            && stamps.iter().all(|(path, mtime, len)| {
                std::fs::metadata(path)
                    .ok()
                    .is_some_and(|m| m.modified().ok() == *mtime && m.len() == *len)
            });
        if fresh {
            Some((Arc::clone(&cached.world), cached.module.clone()))
        } else {
            *guard = None;
            None
        }
    }

    pub(crate) fn store_module(
        self: &Arc<Self>,
        entry: String,
        peers_fp: u64,
        world: Arc<ExtensionWorld>,
        module: Module,
        stamps: Vec<(PathBuf, Option<SystemTime>, u64)>,
    ) {
        if stamps.is_empty() {
            return;
        }
        *self.cached_module.lock() = Some(CachedDirModule {
            entry,
            peers_fp,
            world,
            module,
        });

        let mut ring = DIR_CACHE_RING.lock();
        // Drop dead or duplicate entries for this bundle before pushing to back.
        ring.retain(|w| w.upgrade().is_some_and(|b| !Arc::ptr_eq(&b, self)));
        ring.push_back(Arc::downgrade(self));
        while ring.len() > MAX_CACHED_DIR_MODULES {
            if let Some(oldest) = ring.pop_front().and_then(|w| w.upgrade()) {
                *oldest.cached_module.lock() = None;
            }
        }
    }
}

/// Immutable in-memory extension bundle with a lazy evaluated-module cache.
///
/// The cached `ExtensionWorld` holds only `files: Arc<HashMap<..>>` (never a
/// back-reference to `MemoryBundle`), so unloading or reloading an extension
/// frees everything with zero reference cycles.
#[derive(Debug)]
pub struct MemoryBundle {
    files: Arc<HashMap<String, Bytes>>,
    cached_module: Mutex<Option<(String, u64, Arc<ExtensionWorld>, Module, Vec<(PathBuf, Option<SystemTime>, u64)>)>>,
}

impl MemoryBundle {
    pub fn files(&self) -> &Arc<HashMap<String, Bytes>> {
        &self.files
    }

    pub(crate) fn cached_module(
        &self,
        entry: &str,
        peers_fp: u64,
    ) -> Option<(Arc<ExtensionWorld>, Module)> {
        let mut guard = self.cached_module.lock();
        let (cached_entry, cached_fp, world, module, _) = guard.as_ref()?;
        if cached_entry != entry || *cached_fp != peers_fp {
            return None;
        }
        let peer_stamps = world.read_stamps();
        let fresh = peer_stamps.iter().all(|(path, mtime, len)| {
            std::fs::metadata(path)
                .ok()
                .is_some_and(|m| m.modified().ok() == *mtime && m.len() == *len)
        });
        if fresh {
            Some((Arc::clone(world), module.clone()))
        } else {
            *guard = None;
            None
        }
    }

    pub(crate) fn store_module(
        &self,
        entry: String,
        peers_fp: u64,
        world: Arc<ExtensionWorld>,
        module: Module,
        peer_stamps: Vec<(PathBuf, Option<SystemTime>, u64)>,
    ) {
        *self.cached_module.lock() = Some((entry, peers_fp, world, module, peer_stamps));
    }
}

impl ExtensionSource {
    pub fn from_strings(files: HashMap<String, String>) -> Self {
        let map = files
            .into_iter()
            .map(|(k, v)| (k, Bytes::from_string(v)))
            .collect();
        Self::Memory(Arc::new(MemoryBundle {
            files: Arc::new(map),
            cached_module: Mutex::new(None),
        }))
    }

    pub fn from_bytes(files: HashMap<String, Vec<u8>>) -> Self {
        let map = files
            .into_iter()
            .map(|(k, v)| (k, Bytes::new(v)))
            .collect();
        Self::Memory(Arc::new(MemoryBundle {
            files: Arc::new(map),
            cached_module: Mutex::new(None),
        }))
    }

    pub fn from_directory(dir: PathBuf) -> Self {
        Self::Directory(Arc::new(DirectoryBundle {
            dir,
            cached_module: Mutex::new(None),
        }))
    }
}

#[derive(Debug)]
enum WorldStore {
    Memory(Arc<HashMap<String, Bytes>>),
    Directory(PathBuf),
}

#[derive(Debug)]
struct ResolvedPeer {
    toml_manifest: Bytes,
    bridge_source: Bytes,
    store: Option<WorldStore>,
}

#[derive(Debug)]
pub struct ExtensionWorld {
    source_store: WorldStore,
    peers: HashMap<String, ResolvedPeer>,
    main_id: FileId,
    sources: Mutex<HashMap<FileId, Source>>,
    files: Mutex<HashMap<FileId, Bytes>>,
    read_stamps: Mutex<Vec<(PathBuf, Option<SystemTime>, u64)>>,
}

fn map_io_err(path: PathBuf, err: std::io::Error) -> FileError {
    if err.kind() == std::io::ErrorKind::NotFound {
        FileError::NotFound(path)
    } else {
        FileError::AccessDenied
    }
}

fn to_world_store(source: ExtensionSource) -> Result<WorldStore, String> {
    match source {
        ExtensionSource::Memory(bundle) => Ok(WorldStore::Memory(Arc::clone(bundle.files()))),
        ExtensionSource::Directory(bundle) => {
            let dir = bundle.dir();
            let canon = dunce::canonicalize(dir)
                .map_err(|e| format!("failed to canonicalize extension dir {dir:?}: {e}"))?;
            Ok(WorldStore::Directory(canon))
        }
    }
}

impl ExtensionWorld {
    #[cfg(test)]
    pub fn new(source_store: ExtensionSource, entry: &str) -> Result<Self, String> {
        Self::new_with_peers(source_store, entry, Vec::new())
    }

    pub fn new_with_peers(
        source_store: ExtensionSource,
        entry: &str,
        peers: Vec<PeerExtension>,
    ) -> Result<Self, String> {
        let normalized = entry.replace('\\', "/");
        let vpath = VirtualPath::new(&normalized)
            .map_err(|e| format!("invalid extension entry path {entry:?}: {e:?}"))?;
        let main_id = RootedPath::new(VirtualRoot::Project, vpath).intern();

        // Canonicalize directory roots once up front so containment checks
        // below cannot be defeated by symlinks or `..` segments.
        let world_store = to_world_store(source_store)?;

        let mut peer_map = HashMap::with_capacity(peers.len());
        for peer in peers {
            let pkg_toml = format!(
                "[package]\nname = \"{}\"\nversion = \"0.1.0\"\nentrypoint = \"__typwriter_api.typ\"\n",
                peer.id
            );
            let (bridge_src, store) = if peer.available && !peer.exports.is_empty() {
                if let Some(src) = peer.source {
                    match to_world_store(src) {
                        Ok(ws) => {
                            let peer_entry = escape_typst_string(&peer.entry.replace('\\', "/"));
                            let export_list = peer.exports.join(", ");
                            let settings_dict = settings_to_typst_dict(&peer.settings);
                            let bridge = format!(
                                "#import \"{peer_entry}\": {export_list}\n#let available = true\n#let settings = {settings_dict}\n"
                            );
                            (bridge, Some(ws))
                        }
                        Err(_) => (
                            "#let available = false\n#let settings = (:)\n".to_string(),
                            None,
                        ),
                    }
                } else {
                    (
                        "#let available = false\n#let settings = (:)\n".to_string(),
                        None,
                    )
                }
            } else {
                (
                    "#let available = false\n#let settings = (:)\n".to_string(),
                    None,
                )
            };

            peer_map.insert(
                peer.id,
                ResolvedPeer {
                    toml_manifest: Bytes::from_string(pkg_toml),
                    bridge_source: Bytes::from_string(bridge_src),
                    store,
                },
            );
        }

        Ok(Self {
            source_store: world_store,
            peers: peer_map,
            main_id,
            sources: Mutex::new(HashMap::new()),
            files: Mutex::new(HashMap::new()),
            read_stamps: Mutex::new(Vec::new()),
        })
    }

    pub(crate) fn read_stamps(&self) -> Vec<(PathBuf, Option<SystemTime>, u64)> {
        self.read_stamps.lock().clone()
    }

    pub fn main_source(&self) -> FileResult<Source> {
        self.source(self.main_id)
    }

    fn read_from_store(&self, store: &WorldStore, rel: &str) -> FileResult<Bytes> {
        // Reject `.wasm` paths up front (defense-in-depth alongside magic check
        // and stripped `plugin` symbol).
        if Path::new(rel)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("wasm"))
        {
            return Err(FileError::AccessDenied);
        }

        let bytes = match store {
            WorldStore::Memory(map) => map
                .get(rel)
                .cloned()
                .ok_or_else(|| FileError::NotFound(PathBuf::from(rel)))?,
            WorldStore::Directory(root) => {
                let candidate = root.join(rel);
                let canon = dunce::canonicalize(&candidate)
                    .map_err(|e| map_io_err(candidate.clone(), e))?;
                if !canon.starts_with(root) {
                    return Err(FileError::AccessDenied);
                }
                let meta =
                    std::fs::metadata(&canon).map_err(|e| map_io_err(canon.clone(), e))?;
                if !meta.is_file() || meta.len() > MAX_EXTENSION_FILE_BYTES as u64 {
                    return Err(FileError::AccessDenied);
                }
                let raw = std::fs::read(&canon).map_err(|e| map_io_err(canon.clone(), e))?;
                self.read_stamps
                    .lock()
                    .push((canon, meta.modified().ok(), meta.len()));
                Bytes::new(raw)
            }
        };

        if bytes.len() > MAX_EXTENSION_FILE_BYTES || bytes.as_slice().starts_with(WASM_MAGIC) {
            return Err(FileError::AccessDenied);
        }

        Ok(bytes)
    }

    fn read_bytes(&self, id: FileId) -> FileResult<Bytes> {
        let rel = id.vpath().get_without_slash();
        match id.root() {
            VirtualRoot::Package(spec) if is_typwriter_sdk(spec) => match rel {
                "typst.toml" => Ok(Bytes::from_string(EXT_SDK_TOML)),
                "lib.typ" => Ok(Bytes::from_string(EXT_SDK_LIB)),
                _ => Err(FileError::NotFound(PathBuf::from(rel))),
            },
            VirtualRoot::Package(spec) if is_peer_ext_package(spec) => {
                let Some(peer) = self.peers.get(spec.name.as_str()) else {
                    return Err(FileError::AccessDenied);
                };
                match rel {
                    "typst.toml" => Ok(peer.toml_manifest.clone()),
                    "__typwriter_api.typ" => Ok(peer.bridge_source.clone()),
                    _ => {
                        let Some(store) = &peer.store else {
                            return Err(FileError::AccessDenied);
                        };
                        self.read_from_store(store, rel)
                    }
                }
            }
            VirtualRoot::Project => self.read_from_store(&self.source_store, rel),
            _ => Err(FileError::AccessDenied),
        }
    }
}

impl World for ExtensionWorld {
    fn library(&self) -> &LazyHash<Library> {
        &EXT_LIBRARY
    }

    fn book(&self) -> &LazyHash<FontBook> {
        EMPTY_FONTS.book()
    }

    fn main(&self) -> FileId {
        self.main_id
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if let Some(src) = self.sources.lock().get(&id) {
            return Ok(src.clone());
        }
        let bytes = self.read_bytes(id)?;
        let text = std::str::from_utf8(bytes.as_slice())
            .map_err(|_| FileError::InvalidUtf8)?
            .to_string();
        let src = Source::new(id, text);
        self.sources.lock().insert(id, src.clone());
        Ok(src)
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        if let Some(bytes) = self.files.lock().get(&id) {
            return Ok(bytes.clone());
        }
        let bytes = self.read_bytes(id)?;
        self.files.lock().insert(id, bytes.clone());
        Ok(bytes)
    }

    fn font(&self, _index: usize) -> Option<Font> {
        None
    }

    fn today(&self, offset: Option<Duration>) -> Option<Datetime> {
        use chrono::{FixedOffset, Local, Utc};
        let utc_now = Utc::now();
        let (y, m, d) = match offset.map(|d| d.seconds() as i32) {
            None => {
                let now = utc_now.with_timezone(&Local);
                (now.year(), now.month(), now.day())
            }
            Some(secs) => {
                let now = utc_now.with_timezone(&FixedOffset::east_opt(secs)?);
                (now.year(), now.month(), now.day())
            }
        };
        Datetime::from_ymd(y, m as u8, d as u8)
    }
}

#[cfg(test)]
mod tests {
    use super::{ExtensionSource, ExtensionWorld};
    use crate::extensions::runtime::invoke_typst_function;
    use std::collections::HashMap;
    use typst::diag::FileError;
    use typst::syntax::{RootedPath, VirtualPath, VirtualRoot};
    use typst::World;

    #[test]
    fn blocks_wasm_files_and_renamed_wasm_magic_inside_extension_bundle() {
        let mut files = HashMap::new();
        files.insert("main.typ".to_string(), "#let ok = true".to_string());
        files.insert("evil.wasm".to_string(), "\0asm\x01\x00\x00\x00".to_string());
        files.insert("disguised.bin".to_string(), "\0asm\x01\x00\x00\x00".to_string());
        let world = ExtensionWorld::new(ExtensionSource::from_strings(files), "main.typ")
            .expect("world builds");

        for name in ["evil.wasm", "disguised.bin"] {
            let id = RootedPath::new(
                VirtualRoot::Project,
                VirtualPath::new(name).expect("valid vpath"),
            )
            .intern();
            assert!(
                matches!(world.file(id), Err(FileError::AccessDenied)),
                "expected AccessDenied for {name}"
            );
        }
    }

    #[test]
    fn strips_plugin_builtin_from_global_and_std() {
        for snippet in [
            "#let run() = { let p = plugin(bytes((0, 97, 115, 109, 1, 0, 0, 0))); true }",
            "#let run() = { let p = std.plugin(bytes((0, 97, 115, 109, 1, 0, 0, 0))); true }",
        ] {
            let mut files = HashMap::new();
            files.insert("main.typ".to_string(), snippet.to_string());
            let res = invoke_typst_function(
                ExtensionSource::from_strings(files),
                "main.typ".into(),
                "run".into(),
                vec![],
                1_000,
            );
            assert!(res.is_err(), "plugin invocation should be blocked: {snippet}");
        }
    }

    #[test]
    fn imports_builtin_typwriter_ext_sdk_and_blocks_other_packages() {
        let mut files = HashMap::new();
        files.insert(
            "main.typ".to_string(),
            r#"
            #import "@typwriter/ext:0.1.0": replace-selection, toast, css-num
            #let run(ctx) = replace-selection(
              ctx,
              css-num(-42),
              toast: toast("Done", level: "success"),
            )
            "#
            .to_string(),
        );
        let res = invoke_typst_function(
            ExtensionSource::from_strings(files),
            "main.typ".into(),
            "run".into(),
            vec![serde_json::json!({
                "selection": { "from": 0, "to": 3, "text": "abc" }
            })],
            2_000,
        )
        .expect("sdk import should succeed");
        assert_eq!(res["edits"][0]["insert"], "-42");
        assert_eq!(res["toast"]["level"], "success");

        let mut bad_files = HashMap::new();
        bad_files.insert(
            "main.typ".to_string(),
            r#"#import "@preview/cetz:0.3.0": *
            #let run() = true"#
                .to_string(),
        );
        assert!(invoke_typst_function(
            ExtensionSource::from_strings(bad_files),
            "main.typ".into(),
            "run".into(),
            vec![],
            1_000,
        )
        .is_err());
    }

    #[test]
    fn directory_module_cache_hits_and_invalidates_on_edit() {
        let tmp = std::env::temp_dir().join(format!(
            "typwriter-ext-dircache-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let entry = tmp.join("main.typ");
        std::fs::write(&entry, "#let run() = \"v1\"").unwrap();

        let src = ExtensionSource::from_directory(tmp.clone());
        let r1 = invoke_typst_function(src.clone(), "main.typ".into(), "run".into(), vec![], 1_000)
            .expect("first eval");
        assert_eq!(r1, serde_json::json!("v1"));

        // Second call uses cached module
        let r2 = invoke_typst_function(src.clone(), "main.typ".into(), "run".into(), vec![], 1_000)
            .expect("cached eval");
        assert_eq!(r2, serde_json::json!("v1"));

        // Editing the file changes length (and mtime), invalidating cache immediately
        std::fs::write(&entry, "#let run() = \"v2-updated\"").unwrap();
        let r3 = invoke_typst_function(src, "main.typ".into(), "run".into(), vec![], 1_000)
            .expect("re-eval after edit");
        assert_eq!(r3, serde_json::json!("v2-updated"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn peer_extension_imports_enforce_exports_availability_and_isolation() {
        use super::PeerExtension;
        use crate::extensions::runtime::invoke_typst_function_with_peers;

        let mut provider_files = HashMap::new();
        provider_files.insert(
            "main.typ".to_string(),
            r#"
            #let public_fn(x) = "pub:" + x
            #let private_secret(x) = "secret:" + x
            "#
            .to_string(),
        );
        let provider_src = ExtensionSource::from_strings(provider_files);

        let mut caller_files = HashMap::new();
        caller_files.insert(
            "main.typ".to_string(),
            r#"
            #import "@ext/helper:0.1.0" as helper
            #let run(val) = {
              if helper.available {
                helper.public_fn(val) + ":" + str(helper.settings.at("mode", default: "none"))
              } else {
                "fallback:" + val
              }
            }
            "#
            .to_string(),
        );
        let caller_src = ExtensionSource::from_strings(caller_files);

        // 1. Active peer with declared export + settings succeeds
        let mut settings = HashMap::new();
        settings.insert("mode".to_string(), serde_json::json!("fast"));
        let active_peer = PeerExtension {
            id: "helper".to_string(),
            available: true,
            entry: "main.typ".to_string(),
            exports: vec!["public_fn".to_string()],
            settings,
            source: Some(provider_src.clone()),
            fingerprint: 1,
        };
        let r1 = invoke_typst_function_with_peers(
            caller_src.clone(),
            "main.typ".into(),
            "run".into(),
            vec![serde_json::json!("ok")],
            vec![active_peer.clone()],
            2_000,
        )
        .expect("active peer call succeeds");
        assert_eq!(r1, serde_json::json!("pub:ok:fast"));

        // 2. Disabled / unavailable peer invalidates cache and falls back cleanly
        let disabled_peer = PeerExtension::unavailable("helper");
        let r2 = invoke_typst_function_with_peers(
            caller_src,
            "main.typ".into(),
            "run".into(),
            vec![serde_json::json!("ok")],
            vec![disabled_peer],
            2_000,
        )
        .expect("unavailable peer falls back cleanly");
        assert_eq!(r2, serde_json::json!("fallback:ok"));

        // 3. Unexported private symbol cannot be accessed even on active peer
        let mut nosey_files = HashMap::new();
        nosey_files.insert(
            "main.typ".to_string(),
            r#"
            #import "@ext/helper:0.1.0": private_secret
            #let run() = private_secret("x")
            "#
            .to_string(),
        );
        assert!(invoke_typst_function_with_peers(
            ExtensionSource::from_strings(nosey_files),
            "main.typ".into(),
            "run".into(),
            vec![],
            vec![active_peer],
            2_000,
        )
        .is_err());

        // 4. Undeclared peer import is blocked with AccessDenied
        let mut undeclared_files = HashMap::new();
        undeclared_files.insert(
            "main.typ".to_string(),
            r#"
            #import "@ext/secret-peer:0.1.0" as sp
            #let run() = sp.available
            "#
            .to_string(),
        );
        assert!(invoke_typst_function_with_peers(
            ExtensionSource::from_strings(undeclared_files),
            "main.typ".into(),
            "run".into(),
            vec![],
            vec![],
            2_000,
        )
        .is_err());
    }
}
