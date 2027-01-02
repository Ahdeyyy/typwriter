// Compile state, stable visual page fingerprinting, and diagnostics
// serialization. The actual `compile` Tauri command lives in
// `commands/compile.rs`; this module owns the shared state it mutates and the
// helpers that turn typst outputs into IPC payloads.

use std::{
    collections::HashMap,
    hash::{Hash, Hasher},
    sync::{atomic::AtomicU64, Arc},
};

use parking_lot::Mutex;
use serde::Serialize;
use typst::{
    diag::{Severity, SourceDiagnostic},
    foundations::Smart,
    layout::{Frame, FrameItem},
    syntax::VirtualRoot,
    visualize::{FixedStroke, Paint},
    World, WorldExt,
};
use typst_layout::{Page, PagedDocument};

use crate::world::MobileWorld;

/// Mixed into every page fingerprint so a Typst/app upgrade that renders the
/// same frame differently never collides with cached WebView HTTP responses.
const FINGERPRINT_SALT: (&str, u32) = (env!("CARGO_PKG_VERSION"), 1);

pub struct CompiledSnapshot {
    pub document: Arc<PagedDocument>,
    pub page_lookup: HashMap<String, usize>,
}

#[derive(Default)]
pub struct CompileState {
    /// Serializes compilations so overlapping compile calls never race on
    /// `revalidate()` / `document` updates while keeping `session_gate.read()`
    /// non-blocking for `read_file`, `save_file`, and `get_completions`.
    pub compile_lock: Mutex<()>,
    /// Monotonic id; one per compile call. The frontend discards responses
    /// whose generation is older than the newest it has seen.
    pub generation: AtomicU64,
    /// Last successfully compiled document paired atomically with its
    /// fingerprint -> page index map so renders never index a mismatched doc.
    snapshot: Mutex<Option<CompiledSnapshot>>,
}

impl CompileState {
    pub fn doc(&self) -> Option<Arc<PagedDocument>> {
        self.snapshot.lock().as_ref().map(|s| s.document.clone())
    }

    pub fn page_for(&self, fp: &str) -> Option<(Arc<PagedDocument>, usize)> {
        let guard = self.snapshot.lock();
        let snap = guard.as_ref()?;
        let &index = snap.page_lookup.get(fp)?;
        Some((snap.document.clone(), index))
    }

    pub fn set_snapshot(&self, document: Arc<PagedDocument>, page_lookup: HashMap<String, usize>) {
        *self.snapshot.lock() = Some(CompiledSnapshot {
            document,
            page_lookup,
        });
    }

    pub fn clear(&self) {
        *self.snapshot.lock() = None;
    }
}

// ─── Stable visual page fingerprinting ──────────────────────────────────────
//
// Typst's own `Hash for Frame` hashes source spans, introspection tags, and
// labels, whose interned ids (`FileId`, `PicoStr`) change across runs and
// edits. Hashing only what `typst_render` actually draws keeps unchanged pages'
// fingerprints identical across edits and app restarts so both `Renderer`'s RAM
// LRU and Android WebView's immutable HTTP cache hit without re-rendering.

pub fn fingerprint_page(page: &Page) -> u128 {
    typst::utils::hash128(&(FINGERPRINT_SALT, PaintedPage(page)))
}

/// Fingerprint every page in `doc`. Uses scoped worker threads when there are
/// enough pages to amortize scheduling overhead, keeping multi-page compiles
/// fast on multi-core phones without extra crate dependencies.
pub fn fingerprint_pages(doc: &PagedDocument) -> Vec<u128> {
    let pages = doc.pages();
    if pages.len() < 4 {
        return pages.iter().map(fingerprint_page).collect();
    }
    let workers = std::thread::available_parallelism()
        .map(|n| n.get().clamp(1, 4))
        .unwrap_or(2)
        .min(pages.len());
    if workers <= 1 {
        return pages.iter().map(fingerprint_page).collect();
    }
    let chunk_size = pages.len().div_ceil(workers);
    let mut out = vec![0u128; pages.len()];
    std::thread::scope(|scope| {
        for (page_chunk, out_chunk) in pages.chunks(chunk_size).zip(out.chunks_mut(chunk_size)) {
            scope.spawn(move || {
                for (page, slot) in page_chunk.iter().zip(out_chunk.iter_mut()) {
                    *slot = fingerprint_page(page);
                }
            });
        }
    });
    out
}

struct PaintedPage<'a>(&'a Page);

impl Hash for PaintedPage<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        match &self.0.fill {
            Smart::Auto => 0u8.hash(state),
            Smart::Custom(fill) => {
                1u8.hash(state);
                fill.as_ref().map(PaintedPaint).hash(state);
            }
        }
        PaintedFrame(&self.0.frame).hash(state);
    }
}

struct PaintedFrame<'a>(&'a Frame);

impl Hash for PaintedFrame<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        let frame = self.0;
        frame.size().hash(state);
        frame.kind().hash(state);
        for (pos, item) in frame.items() {
            match item {
                FrameItem::Group(group) => {
                    0u8.hash(state);
                    pos.hash(state);
                    group.transform.hash(state);
                    group.clip.hash(state);
                    PaintedFrame(&group.frame).hash(state);
                }
                FrameItem::Text(text) => {
                    1u8.hash(state);
                    pos.hash(state);
                    text.font.hash(state);
                    text.size.hash(state);
                    PaintedPaint(&text.fill).hash(state);
                    text.stroke.as_ref().map(PaintedStroke).hash(state);
                    text.glyphs.len().hash(state);
                    for glyph in &text.glyphs {
                        glyph.id.hash(state);
                        glyph.x_advance.hash(state);
                        glyph.x_offset.hash(state);
                        glyph.y_advance.hash(state);
                        glyph.y_offset.hash(state);
                    }
                }
                FrameItem::Shape(shape, _) => {
                    2u8.hash(state);
                    pos.hash(state);
                    shape.geometry.hash(state);
                    shape.fill.as_ref().map(PaintedPaint).hash(state);
                    shape.fill_rule.hash(state);
                    shape.stroke.as_ref().map(PaintedStroke).hash(state);
                }
                FrameItem::Image(image, size, _) => {
                    3u8.hash(state);
                    pos.hash(state);
                    image.hash(state);
                    size.hash(state);
                }
                FrameItem::Link(..) | FrameItem::Tag(_) => {}
            }
        }
        u8::MAX.hash(state);
    }
}

struct PaintedPaint<'a>(&'a Paint);

impl Hash for PaintedPaint<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        match self.0 {
            Paint::Solid(color) => {
                0u8.hash(state);
                color.hash(state);
            }
            Paint::Gradient(gradient) => {
                1u8.hash(state);
                gradient.hash(state);
            }
            Paint::Tiling(tiling) => {
                2u8.hash(state);
                PaintedFrame(tiling.frame()).hash(state);
                tiling.size().hash(state);
                tiling.spacing().hash(state);
                tiling.offset().hash(state);
                tiling.relative().hash(state);
            }
        }
    }
}

struct PaintedStroke<'a>(&'a FixedStroke);

impl Hash for PaintedStroke<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        let stroke = self.0;
        PaintedPaint(&stroke.paint).hash(state);
        stroke.thickness.hash(state);
        stroke.cap.hash(state);
        stroke.join.hash(state);
        stroke.dash.hash(state);
        stroke.miter_limit.hash(state);
    }
}

// ─── Serialisable IPC types (mirror src/lib/ipc/types.ts) ────────────────────

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticRange {
    pub start_line: usize,
    pub start_col: usize,
    pub end_line: usize,
    pub end_col: usize,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostic {
    /// `"error"` or `"warning"`.
    pub severity: String,
    pub message: String,
    pub hints: Vec<String>,
    /// Workspace-relative path, or null for package/internal spans.
    pub file_path: Option<String>,
    pub range: Option<DiagnosticRange>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PageMeta {
    /// 128-bit page-frame hash, hex. Combine with a scale bucket to form the
    /// image URL: previewimg://localhost/{fingerprint}-{bucket}.png
    pub fingerprint: String,
    pub width_pt: f64,
    pub height_pt: f64,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CompileResult {
    pub generation: u64,
    /// Present (possibly empty) on success; null when no document was produced.
    pub pages: Option<Vec<PageMeta>>,
    pub errors: Vec<Diagnostic>,
    pub warnings: Vec<Diagnostic>,
    pub compile_ms: f64,
}

// ─── Diagnostics serialization ───────────────────────────────────────────────

pub fn serialize_diags(world: &MobileWorld, diags: &[SourceDiagnostic]) -> Vec<Diagnostic> {
    diags.iter().map(|d| serialize_one(world, d)).collect()
}

fn serialize_one(world: &MobileWorld, d: &SourceDiagnostic) -> Diagnostic {
    let (file_path, range) = resolve_span(world, d);
    Diagnostic {
        severity: match d.severity {
            Severity::Error => "error".into(),
            Severity::Warning => "warning".into(),
        },
        message: d.message.to_string(),
        // In 0.15 `hints` are `Spanned<EcoString>`; `.v` is the text value.
        hints: d.hints.iter().map(|h| h.v.to_string()).collect(),
        file_path,
        range,
    }
}

fn resolve_span(
    world: &MobileWorld,
    diag: &SourceDiagnostic,
) -> (Option<String>, Option<DiagnosticRange>) {
    let Some(id) = diag.span.id() else {
        return (None, None);
    };
    let Ok(source) = world.source(id) else {
        return (None, None);
    };
    // Package/internal spans have no workspace-relative path.
    let file_path = if matches!(id.root(), VirtualRoot::Package(_)) {
        None
    } else {
        // `get_without_slash` already yields a forward-slash relative path.
        Some(id.vpath().get_without_slash().to_string())
    };
    // 0.15: spans resolve to byte ranges via `WorldExt::range`, not `Source`.
    // Convert column offsets to UTF-16 code units to match CodeMirror's
    // coordinate space (important on lines containing non-BMP characters).
    let range = world.range(diag.span).and_then(|r| {
        let lines = source.lines();
        let text = source.text();
        let sl = lines.byte_to_line(r.start)?;
        let el = lines.byte_to_line(r.end)?;
        let sl_start = lines.line_to_byte(sl)?;
        let el_start = lines.line_to_byte(el)?;
        let sc = crate::commands::editor::byte_to_utf16(&text[sl_start..], r.start.saturating_sub(sl_start));
        let ec = crate::commands::editor::byte_to_utf16(&text[el_start..], r.end.saturating_sub(el_start));
        Some(DiagnosticRange {
            start_line: sl,
            start_col: sc,
            end_line: el,
            end_col: ec,
        })
    });
    (file_path, range)
}

#[cfg(test)]
mod tests {
    use super::{fingerprint_page, fingerprint_pages};
    use std::num::NonZeroU64;
    use typst::foundations::{Content, Smart};
    use typst::layout::{Abs, Frame, FrameItem, Point, Sides, Size};
    use typst::syntax::Span;
    use typst::visualize::{Color, Geometry};
    use typst_layout::Page;

    fn page_with_rect(span: u64, width: f64, fill: Color) -> Page {
        let span = Span::from_raw(NonZeroU64::new(span).unwrap());
        let size = Size::new(Abs::pt(200.0), Abs::pt(100.0));
        let rect = Geometry::Rect(Size::new(Abs::pt(width), Abs::pt(20.0))).filled(fill);
        let mut inner = Frame::soft(size);
        inner.push(Point::zero(), FrameItem::Shape(rect, span));
        let mut frame = Frame::hard(size);
        frame.push_frame(Point::zero(), inner);
        Page {
            frame,
            bleed: Sides::default(),
            fill: Smart::Auto,
            numbering: None,
            supplement: Content::empty(),
            number: 1,
        }
    }

    #[test]
    fn fingerprint_ignores_source_spans_but_tracks_visual_changes() {
        let a = page_with_rect(7, 50.0, Color::BLACK);
        let b = page_with_rect(8, 50.0, Color::BLACK);
        let wider = page_with_rect(7, 51.0, Color::BLACK);
        let recolored = page_with_rect(7, 50.0, Color::WHITE);

        assert_ne!(
            typst::utils::hash128(&a.frame),
            typst::utils::hash128(&b.frame)
        );
        assert_eq!(fingerprint_page(&a), fingerprint_page(&b));
        assert_ne!(fingerprint_page(&a), fingerprint_page(&wider));
        assert_ne!(fingerprint_page(&a), fingerprint_page(&recolored));
        // Exercise the multi-page helper signature so it stays tested.
        let _ = fingerprint_pages;
    }
}
