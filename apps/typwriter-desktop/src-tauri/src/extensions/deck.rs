//! Extracts a read-only presentation snapshot from a compiled `PagedDocument`.
//!
//! Collects:
//! - Page count and per-page dimensions
//! - Headings per page
//! - Standard Typst `#metadata(...) <label>` items anchored to their exact
//!   0-based page index and `(x, y)` coordinates, flattening `Value::Content`
//!   to plain text so authors can write idiomatic Typst `[content]` blocks
//!   (e.g. `#speaker-note[Rich *text*]`)
//! - All labeled `GroupItem` targets (`data-typst-label` in `typst-svg`) on
//!   each page so presentation extensions can choreograph element animations
//!   and Keynote-style morphs.

use serde::Serialize;
use serde_json::{Map as JsonMap, Value as JsonValue};
use typst::foundations::{NativeElement, Selector, Value};
use typst::introspection::{Introspector, MetadataElem};
use typst::layout::{Frame, FrameItem};
use typst::model::HeadingElem;
use typst_layout::PagedDocument;

#[derive(Debug, Clone, Serialize)]
pub struct DeckMetadataItem {
    pub page: usize,
    pub label: Option<String>,
    pub value: JsonValue,
    pub x_pt: f64,
    pub y_pt: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct DeckSlideSummary {
    pub page: usize,
    pub width_pt: f64,
    pub height_pt: f64,
    pub headings: Vec<String>,
    pub labels: Vec<String>,
    pub metadata: Vec<DeckMetadataItem>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DeckSnapshot {
    pub total_pages: usize,
    pub slides: Vec<DeckSlideSummary>,
}

/// Build a JSON-serializable summary of `doc` for presentation extensions.
///
/// If `allowed_labels` is non-empty, only `#metadata(...)` elements whose
/// label appears in `allowed_labels` are included.
pub fn extract_deck_snapshot(
    doc: &PagedDocument,
    allowed_labels: &[String],
) -> DeckSnapshot {
    let total_pages = doc.pages().len();
    let mut slides: Vec<DeckSlideSummary> = doc
        .pages()
        .iter()
        .enumerate()
        .map(|(page, p)| {
            let mut labels = Vec::new();
            collect_frame_labels(&p.frame, &mut labels);
            labels.sort();
            labels.dedup();
            let size = p.frame.size();
            DeckSlideSummary {
                page,
                width_pt: size.x.to_pt(),
                height_pt: size.y.to_pt(),
                headings: Vec::new(),
                labels,
                metadata: Vec::new(),
            }
        })
        .collect();

    let introspector = doc.introspector();

    // Collect headings per page.
    for elem in introspector.query(&Selector::Elem(HeadingElem::ELEM, None)) {
        let Some(loc) = elem.location() else { continue };
        let Some(pos) = introspector.position(loc) else { continue };
        let page_idx = pos.page.get().saturating_sub(1);
        let Some(slide) = slides.get_mut(page_idx) else {
            continue;
        };
        if let Some(heading) = elem.to_packed::<HeadingElem>() {
            let text = heading.body.plain_text().trim().to_string();
            if !text.is_empty() {
                slide.headings.push(text);
            }
        }
    }

    // Collect `#metadata(...)` elements per page.
    for elem in introspector.query(&Selector::Elem(MetadataElem::ELEM, None)) {
        let label = elem.label().map(|l| l.resolve().as_str().to_string());
        if !allowed_labels.is_empty() {
            let matches = label
                .as_ref()
                .is_some_and(|l| allowed_labels.iter().any(|allowed| allowed == l));
            if !matches {
                continue;
            }
        }
        let Some(loc) = elem.location() else { continue };
        let Some(pos) = introspector.position(loc) else { continue };
        let page_idx = pos.page.get().saturating_sub(1);
        let Some(slide) = slides.get_mut(page_idx) else {
            continue;
        };
        let Some(meta) = elem.to_packed::<MetadataElem>() else {
            continue;
        };
        let value = typst_value_to_json(&meta.value, 0);
        slide.metadata.push(DeckMetadataItem {
            page: page_idx,
            label,
            value,
            x_pt: pos.point.x.to_pt(),
            y_pt: pos.point.y.to_pt(),
        });
    }

    DeckSnapshot {
        total_pages,
        slides,
    }
}

/// Convert a Typst metadata `Value` to JSON, normalizing `Value::Content` to
/// plain text and `Value::Duration` to milliseconds so presentation extensions
/// receive clean strings and numbers even when authors write Typst `[content]`
/// blocks or `400ms` durations.
fn typst_value_to_json(val: &Value, depth: usize) -> JsonValue {
    if depth > 16 {
        return JsonValue::Null;
    }
    match val {
        Value::None => JsonValue::Null,
        Value::Bool(b) => JsonValue::Bool(*b),
        Value::Int(i) => JsonValue::from(*i),
        Value::Float(f) if f.is_finite() => JsonValue::from(*f),
        Value::Float(_) => JsonValue::Null,
        Value::Str(s) => JsonValue::String(s.to_string()),
        Value::Content(c) => JsonValue::String(c.plain_text().to_string()),
        Value::Label(l) => JsonValue::String(l.resolve().as_str().to_string()),
        Value::Duration(d) => {
            let ms = (d.seconds() * 1000.0).round();
            if ms.is_finite() && ms >= 0.0 {
                JsonValue::from(ms as u64)
            } else {
                JsonValue::Null
            }
        }
        Value::Array(arr) => JsonValue::Array(
            arr.iter()
                .map(|item| typst_value_to_json(item, depth + 1))
                .collect(),
        ),
        Value::Dict(dict) => {
            let mut map = JsonMap::with_capacity(dict.len());
            for (k, v) in dict.iter() {
                map.insert(k.to_string(), typst_value_to_json(v, depth + 1));
            }
            JsonValue::Object(map)
        }
        other => serde_json::to_value(other).unwrap_or(JsonValue::Null),
    }
}

fn collect_frame_labels(frame: &Frame, out: &mut Vec<String>) {
    for (_, item) in frame.items() {
        if let FrameItem::Group(group) = item {
            if let Some(label) = group.label {
                out.push(label.resolve().as_str().to_string());
            }
            collect_frame_labels(&group.frame, out);
        }
    }
}
