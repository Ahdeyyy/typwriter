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

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use chrono::Datelike;
use parking_lot::Mutex;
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

/// Backing storage for an extension's files.
#[derive(Clone, Debug)]
pub enum ExtensionSource {
    /// Immutable in-memory file bundle (built-in extensions, unit tests, and
    /// hashed workspace extensions that are snapshotted at trust time to
    /// prevent post-trust TOCTOU disk mutation). Caches its evaluated Typst
    /// module lazily across invocations.
    Memory(Arc<MemoryBundle>),
    /// Canonicalized directory on disk (user-installed extensions). Re-read on
    /// each call so edits to user scripts take effect without reloading.
    Directory(PathBuf),
}

/// Immutable in-memory extension bundle with a lazy evaluated-module cache.
///
/// The cached `ExtensionWorld` holds only `files: Arc<HashMap<..>>` (never a
/// back-reference to `MemoryBundle`), so unloading or reloading an extension
/// frees everything with zero reference cycles.
#[derive(Debug)]
pub struct MemoryBundle {
    files: Arc<HashMap<String, Bytes>>,
    cached_module: Mutex<Option<(String, Arc<ExtensionWorld>, Module)>>,
}

impl MemoryBundle {
    pub fn files(&self) -> &Arc<HashMap<String, Bytes>> {
        &self.files
    }

    pub(crate) fn cached_module(&self, entry: &str) -> Option<(Arc<ExtensionWorld>, Module)> {
        let guard = self.cached_module.lock();
        let (cached_entry, world, module) = guard.as_ref()?;
        if cached_entry == entry {
            Some((Arc::clone(world), module.clone()))
        } else {
            None
        }
    }

    pub(crate) fn store_module(&self, entry: String, world: Arc<ExtensionWorld>, module: Module) {
        *self.cached_module.lock() = Some((entry, world, module));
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
}

#[derive(Debug)]
enum WorldStore {
    Memory(Arc<HashMap<String, Bytes>>),
    Directory(PathBuf),
}

#[derive(Debug)]
pub struct ExtensionWorld {
    source_store: WorldStore,
    main_id: FileId,
    sources: Mutex<HashMap<FileId, Source>>,
    files: Mutex<HashMap<FileId, Bytes>>,
}

fn map_io_err(path: PathBuf, err: std::io::Error) -> FileError {
    if err.kind() == std::io::ErrorKind::NotFound {
        FileError::NotFound(path)
    } else {
        FileError::AccessDenied
    }
}

impl ExtensionWorld {
    pub fn new(source_store: ExtensionSource, entry: &str) -> Result<Self, String> {
        let normalized = entry.replace('\\', "/");
        let vpath = VirtualPath::new(&normalized)
            .map_err(|e| format!("invalid extension entry path {entry:?}: {e:?}"))?;
        let main_id = RootedPath::new(VirtualRoot::Project, vpath).intern();

        // Canonicalize directory roots once up front so containment checks
        // below cannot be defeated by symlinks or `..` segments.
        let world_store = match source_store {
            ExtensionSource::Memory(bundle) => WorldStore::Memory(Arc::clone(bundle.files())),
            ExtensionSource::Directory(dir) => {
                let canon = dunce::canonicalize(&dir).map_err(|e| {
                    format!("failed to canonicalize extension dir {dir:?}: {e}")
                })?;
                WorldStore::Directory(canon)
            }
        };

        Ok(Self {
            source_store: world_store,
            main_id,
            sources: Mutex::new(HashMap::new()),
            files: Mutex::new(HashMap::new()),
        })
    }

    pub fn main_source(&self) -> FileResult<Source> {
        self.source(self.main_id)
    }

    fn read_bytes(&self, id: FileId) -> FileResult<Bytes> {
        let rel = id.vpath().get_without_slash();
        match id.root() {
            VirtualRoot::Package(spec) if is_typwriter_sdk(spec) => {
                return match rel {
                    "typst.toml" => Ok(Bytes::from_string(EXT_SDK_TOML)),
                    "lib.typ" => Ok(Bytes::from_string(EXT_SDK_LIB)),
                    _ => Err(FileError::NotFound(PathBuf::from(rel))),
                };
            }
            VirtualRoot::Project => {}
            _ => return Err(FileError::AccessDenied),
        }

        // Reject `.wasm` paths up front (defense-in-depth alongside magic check
        // and stripped `plugin` symbol).
        if Path::new(rel)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("wasm"))
        {
            return Err(FileError::AccessDenied);
        }

        let bytes = match &self.source_store {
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
                let raw = std::fs::read(&canon).map_err(|e| map_io_err(canon, e))?;
                Bytes::new(raw)
            }
        };

        if bytes.len() > MAX_EXTENSION_FILE_BYTES || bytes.as_slice().starts_with(WASM_MAGIC) {
            return Err(FileError::AccessDenied);
        }

        Ok(bytes)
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
}
