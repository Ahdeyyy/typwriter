// Editor-facing commands: read_file, save_file, get_completions. Plus the
// UTF-16 ↔ UTF-8 offset helpers that bridge CodeMirror (UTF-16 code units) and
// Typst (UTF-8 byte offsets). Every offset crossing IPC is in UTF-16 units.

use std::{sync::Arc, time::Instant};

use base64::Engine;
use ecow::EcoString;
use log::info;
use serde::Serialize;
use tauri::{AppHandle, State};
use typst::{
    foundations::Bytes,
    syntax::{package::PackageSpec, FileId, Source},
    text::{Font, FontBook},
    utils::LazyHash,
    Library, World,
};
use typst_ide::IdeWorld;
use typst_layout::PagedDocument;

use crate::{
    compiler::CompileState,
    watcher::WatcherState,
    workspace::{resolve_in_root, WorkspaceState},
    world::MobileWorld,
};

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FileContent {
    Text { content: String },
    Image { mime: String, data: String },
    Unsupported,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionItem {
    pub kind: String,
    pub label: String,
    pub apply: Option<String>,
    pub detail: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionsResponse {
    /// UTF-16 offset where the completion replaces text.
    pub from: usize,
    pub completions: Vec<CompletionItem>,
}

/// Completion queries own their unsaved source. The shared world continues
/// reading saved files, even while requests and compiles overlap.
struct CompletionWorld<'a> {
    inner: &'a dyn IdeWorld,
    source: Source,
}

impl World for CompletionWorld<'_> {
    fn library(&self) -> &LazyHash<Library> {
        self.inner.library()
    }
    fn book(&self) -> &LazyHash<FontBook> {
        self.inner.book()
    }
    fn main(&self) -> FileId {
        self.inner.main()
    }
    fn source(&self, id: FileId) -> typst::diag::FileResult<Source> {
        if id == self.source.id() {
            return Ok(self.source.clone());
        }
        self.inner.source(id)
    }
    fn file(&self, id: FileId) -> typst::diag::FileResult<Bytes> {
        if id == self.source.id() {
            return Ok(Bytes::from_string(self.source.text().to_owned()));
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

impl IdeWorld for CompletionWorld<'_> {
    fn upcast(&self) -> &dyn World {
        self
    }
    fn packages(&self) -> &[(PackageSpec, Option<EcoString>)] {
        self.inner.packages()
    }
    fn files(&self) -> Vec<FileId> {
        let mut ids = self.inner.files();
        if !ids.contains(&self.source.id()) {
            ids.push(self.source.id());
        }
        ids
    }
}

fn workspace_root(world: &MobileWorld) -> Result<std::path::PathBuf, String> {
    world.root().ok_or_else(|| "No workspace open".to_string())
}

#[tauri::command]
pub async fn read_file(
    rel_path: String,
    app: AppHandle,
    workspace: State<'_, Arc<WorkspaceState>>,
    world: State<'_, Arc<MobileWorld>>,
) -> Result<FileContent, String> {
    let workspace = workspace.inner().clone();
    let world = world.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        // Shared read lock: reading a file never replaces the session root and
        // should not stall behind an in-flight compile.
        let _gate = world.session_gate.read();
        if let Some(content) = crate::document::read_and_clear_conflict(&app, &workspace, &rel_path)? {
            return Ok(FileContent::Text { content });
        }
        // The file now on screen is the one worth checking every second.
        if let Some(sync) = workspace.sync() {
            sync.set_hot(Some(rel_path.clone()));
        }
        read_file_inner(rel_path, &world)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn read_file_inner(rel_path: String, world: &MobileWorld) -> Result<FileContent, String> {
    let t = Instant::now();
    let root = workspace_root(&world)?;
    let abs = resolve_in_root(&root, &rel_path)?;

    let ext = abs
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let image_mime = match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "svg" => Some("image/svg+xml"),
        "bmp" => Some("image/bmp"),
        "avif" => Some("image/avif"),
        _ => None,
    };

    if let Some(mime) = image_mime {
        let bytes = std::fs::read(&abs).map_err(|e| e.to_string())?;
        let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
        info!(
            "read_file: ok image {rel_path:?} bytes={} ({:.1}ms)",
            bytes.len(),
            t.elapsed().as_secs_f64() * 1000.0
        );
        return Ok(FileContent::Image {
            mime: mime.to_string(),
            data: format!("data:{mime};base64,{encoded}"),
        });
    }

    let is_text = matches!(
        ext.as_str(),
        "typ" | "txt" | "md" | "json" | "toml" | "yaml" | "yml" | "csv" | "bib" | "xml"
    );
    if is_text {
        let content = std::fs::read_to_string(&abs).map_err(|e| e.to_string())?;
        info!(
            "read_file: ok text {rel_path:?} bytes={} ({:.1}ms)",
            content.len(),
            t.elapsed().as_secs_f64() * 1000.0
        );
        return Ok(FileContent::Text { content });
    }

    info!("read_file: unsupported {rel_path:?} ext={ext:?}");
    Ok(FileContent::Unsupported)
}

#[tauri::command]
pub async fn save_file(
    rel_path: String,
    content: String,
    overwrite: Option<bool>,
    app: AppHandle,
    workspace: State<'_, Arc<WorkspaceState>>,
    world: State<'_, Arc<MobileWorld>>,
    watcher: State<'_, Arc<WatcherState>>,
) -> Result<(), String> {
    let workspace = workspace.inner().clone();
    let world = world.inner().clone();
    let watcher = watcher.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        // Shared read lock: saving a file mutates its own sync/document/slot
        // locks and should not stall behind an in-flight compile. Serialize
        // overlapping saves so disk write + `apply_saved_source` always commit
        // in the same order.
        let _gate = world.session_gate.read();
        let _save = workspace.save_lock.lock();
        if crate::document::save(
            &app,
            &workspace,
            &rel_path,
            &content,
            overwrite.unwrap_or(false),
        )? {
            if let Ok(id) = world.rel_to_id(&rel_path) {
                world.apply_saved_source(id, &content);
            }
            return Ok(());
        }
        save_file_inner(
            rel_path,
            content,
            overwrite.unwrap_or(false),
            &workspace,
            &world,
            &watcher,
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

fn save_file_inner(
    rel_path: String,
    content: String,
    overwrite: bool,
    workspace: &WorkspaceState,
    world: &MobileWorld,
    watcher: &WatcherState,
) -> Result<(), String> {
    let t = Instant::now();
    let root = workspace_root(&world)?;
    let abs = resolve_in_root(&root, &rel_path)?;
    // A folder workspace writes to the folder first: a failed write there
    // must not be acknowledged by a save that only reached the mirror. It
    // also refuses (with the usual "File changed on disk" conflict) to write
    // over a version another device synced in since the last poll.
    workspace.mutate(
        |folder| folder.save(&rel_path, content.as_bytes(), overwrite),
        || {
            let tmp = write_atomic(&abs, &content)?;
            // Claimed after the rename lands, so the stamp describes the
            // finished file. Without this every autosave polls back as an
            // external change and the buffer the user is typing into gets
            // reconciled against its own bytes.
            watcher.self_writes.note_write(&abs);
            // The temp file exists for microseconds, but a poll that lands
            // inside that window would report it as a stray file appearing
            // and vanishing.
            watcher.self_writes.note_removal(&tmp);
            Ok(())
        },
    )?;
    // Fold the bytes we just wrote straight into the cached tree. Without this
    // the write changes the file's stamp, and the compile that follows would
    // re-read from disk the content we are already holding. Best-effort: an
    // unresolvable path simply leaves the slot for `revalidate` to refresh.
    if let Ok(id) = world.rel_to_id(&rel_path) {
        world.apply_saved_source(id, &content);
    }
    info!(
        "save_file: ok {rel_path:?} bytes={} ({:.1}ms)",
        content.len(),
        t.elapsed().as_secs_f64() * 1000.0
    );
    Ok(())
}

/// Write through a unique temp file in the same directory, then rename over the
/// target. Returns the temp path so the caller can claim it.
fn write_atomic(abs: &std::path::Path, content: &str) -> Result<std::path::PathBuf, String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);
    if let Some(parent) = abs.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let file_name = abs
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let tmp = abs.with_file_name(format!(".{file_name}.{}.{seq}.tmp", std::process::id()));
    std::fs::write(&tmp, content.as_bytes()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, abs).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })?;
    Ok(tmp)
}

#[tauri::command]
pub async fn get_completions(
    rel_path: String,
    text: String,
    cursor: usize,
    explicit: bool,
    world: State<'_, Arc<MobileWorld>>,
    compile: State<'_, Arc<CompileState>>,
) -> Result<CompletionsResponse, String> {
    let world = world.inner().clone();
    let compile = compile.inner().clone();
    // The IDE traversal can take 100ms+ on a big document — keep it off the
    // runtime worker threads.
    tauri::async_runtime::spawn_blocking(move || {
        let _gate = world.session_gate.read();
        let t = Instant::now();
        let id = world.rel_to_id(&rel_path)?;
        let byte_cursor = utf16_to_byte(&text, cursor);

        // Snapshot the last compiled document for richer (doc-aware) completions.
        let doc = compile.doc();
        let doc_ref: Option<&PagedDocument> = doc.as_deref();

        // Reuse the cached parsed Source and apply `replace(&text)` incrementally
        // so untouched syntax nodes & span IDs stay intact for comemo memoization.
        let source = match world.source(id) {
            Ok(mut cached) => {
                if cached.text() != text {
                    cached.replace(&text);
                }
                cached
            }
            Err(_) => Source::new(id, text),
        };
        let query_world = CompletionWorld {
            inner: &*world,
            source: source.clone(),
        };
        let response =
            match typst_ide::autocomplete(&query_world, doc_ref, &source, byte_cursor, explicit) {
                Some((from, items)) => CompletionsResponse {
                    from: byte_to_utf16(source.text(), from),
                    completions: items
                        .into_iter()
                        .map(|c| CompletionItem {
                            kind: format!("{:?}", c.kind),
                            label: c.label.to_string(),
                            apply: c.apply.map(|a| a.to_string()),
                            detail: c.detail.map(|d| d.to_string()),
                        })
                        .collect(),
                },
                None => CompletionsResponse {
                    from: cursor,
                    completions: vec![],
                },
            };

        info!(
            "get_completions: {rel_path:?} {} items explicit={explicit} ({:.1}ms)",
            response.completions.len(),
            t.elapsed().as_secs_f64() * 1000.0
        );
        Ok(response)
    })
    .await
    .map_err(|e| format!("completions task panicked: {e}"))?
}

// ─── Offset conversion ───────────────────────────────────────────────────────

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

#[cfg(test)]
mod tests {
    use super::*;
    use typst::LibraryExt;

    struct SavedWorld {
        source: Source,
        library: LazyHash<Library>,
        book: LazyHash<FontBook>,
    }

    impl SavedWorld {
        fn new() -> Self {
            Self {
                source: Source::detached("#let saved = 1\n#sa"),
                library: LazyHash::new(Library::default()),
                book: LazyHash::new(FontBook::new()),
            }
        }
    }

    impl World for SavedWorld {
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

    impl IdeWorld for SavedWorld {
        fn upcast(&self) -> &dyn World {
            self
        }
    }

    #[test]
    fn overlapping_completion_queries_do_not_share_unsaved_sources() {
        let saved = SavedWorld::new();
        let left = CompletionWorld {
            inner: &saved,
            source: Source::new(saved.main(), "#let left_local_only = 1\n#le".into()),
        };
        let right = CompletionWorld {
            inner: &saved,
            source: Source::new(saved.main(), "#let right_local_only = 1\n#ri".into()),
        };
        for (query, expected, unexpected) in [
            (&left, "left_local_only", "right_local_only"),
            (&right, "right_local_only", "left_local_only"),
        ] {
            let source = query.source(saved.main()).expect("request-local source");
            assert_eq!(
                query
                    .file(saved.main())
                    .expect("request-local bytes")
                    .as_slice(),
                source.text().as_bytes()
            );
            let (_, items) = typst_ide::autocomplete(
                query,
                None::<&PagedDocument>,
                &source,
                source.text().len(),
                false,
            )
            .expect("binding completions");
            assert!(items.iter().any(|item| item.label == expected));
            assert!(!items.iter().any(|item| item.label == unexpected));
        }
        assert_eq!(
            saved.source(saved.main()).expect("saved source").text(),
            "#let saved = 1\n#sa"
        );
        assert_eq!(
            saved.file(saved.main()).expect("saved bytes").as_slice(),
            b"#let saved = 1\n#sa"
        );
    }

    #[test]
    fn completion_values_follow_the_argument_in_the_unsaved_buffer() {
        let saved = SavedWorld::new();
        for (text, expected) in [
            ("#set par(justify: )", "true"),
            ("#set text(weight: )", "\"bold\""),
            ("#set text(style: )", "\"italic\""),
        ] {
            let query = CompletionWorld {
                inner: &saved,
                source: Source::new(saved.main(), text.into()),
            };
            let (_, items) = typst_ide::autocomplete(
                &query,
                None::<&PagedDocument>,
                &query.source,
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

    #[test]
    fn roundtrip_ascii() {
        let s = "hello world";
        for i in 0..=s.len() {
            assert_eq!(utf16_to_byte(s, byte_to_utf16(s, i)), i);
        }
    }

    #[test]
    fn handles_two_byte_char() {
        // "é" is 2 UTF-8 bytes but 1 UTF-16 unit.
        let s = "aéb";
        assert_eq!(byte_to_utf16(s, 0), 0);
        assert_eq!(byte_to_utf16(s, 1), 1); // before é
        assert_eq!(byte_to_utf16(s, 3), 2); // after é (2 bytes)
        assert_eq!(byte_to_utf16(s, 4), 3); // after b
        assert_eq!(utf16_to_byte(s, 2), 3);
    }

    #[test]
    fn handles_emoji_surrogate_pair() {
        // "😀" is 4 UTF-8 bytes and 2 UTF-16 units (surrogate pair).
        let s = "a😀b";
        assert_eq!(byte_to_utf16(s, 1), 1); // before emoji
        assert_eq!(byte_to_utf16(s, 5), 3); // after emoji (4 bytes -> +2 units)
        assert_eq!(utf16_to_byte(s, 3), 5);
    }

    #[test]
    fn out_of_range_clamps() {
        let s = "abc";
        assert_eq!(byte_to_utf16(s, 999), 3);
        assert_eq!(utf16_to_byte(s, 999), 3);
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
