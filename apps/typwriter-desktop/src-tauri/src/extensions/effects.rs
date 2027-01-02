//! Strict schema validation for extension return values (editor effects and
//! presentation animation/transition specs).
//!
//! Extensions return plain Typst dicts/arrays, serialized to `serde_json::Value`
//! at the boundary. Every field is validated and clamped here before crossing
//! into the Svelte/CodeMirror/WebView layer:
//! - Edit count, byte caps, and non-overlapping range checks prevent freezing
//!   or crashing CodeMirror.
//! - Animation keyframes accept ONLY compositor-safe CSS properties
//!   (`transform`, `opacity`, `clipPath`, `filter`, `transformOrigin`) with
//!   strictly allowlisted CSS value characters and parsed easing functions.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map as JsonMap, Value as JsonValue};

const MAX_EDITS: usize = 500;
const MAX_EDIT_BYTES: usize = 2 * 1024 * 1024;
const MAX_TOAST_LEN: usize = 400;
const MAX_KEYFRAMES_PER_TRACK: usize = 32;
const MAX_ANIMATION_MS: u32 = 5_000;
const MAX_STEPS_PER_SLIDE: usize = 64;
const MAX_NOTE_LEN: usize = 16 * 1024;
const MAX_WARNINGS: usize = 16;

/// Strictly allowlisted Web Animations API properties an extension may animate.
const ALLOWED_ANIM_PROPS: &[&str] = &[
    "opacity",
    "transform",
    "clipPath",
    "filter",
    "transformOrigin",
];

fn canonical_anim_prop(raw: &str) -> Option<&'static str> {
    match raw {
        "opacity" => Some("opacity"),
        "transform" => Some("transform"),
        "clipPath" | "clip-path" => Some("clipPath"),
        "filter" => Some("filter"),
        "transformOrigin" | "transform-origin" => Some("transformOrigin"),
        _ => None,
    }
}

/// Normalize Typst's Unicode minus sign (`−`, U+2212, produced by `str(-1)`)
/// to ASCII `-` so CSS values like `translateX(−100%)` work seamlessly.
fn normalize_css_minus(s: &str) -> String {
    s.replace('\u{2212}', "-")
}

// ─── Editor effects ───────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TextEditEffect {
    pub from: usize,
    pub to: usize,
    pub insert: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ToastEffect {
    /// `"info"` | `"success"` | `"warning"` | `"error"`
    pub level: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct EditorEffectPayload {
    pub edits: Vec<TextEditEffect>,
    pub cursor: Option<usize>,
    pub toast: Option<ToastEffect>,
    /// Used by `on_paste`: when `false`, Typwriter passes the clipboard text
    /// unchanged to the next paste hook (or default paste).
    pub handled: bool,
    /// Used by `on_paste`: when `true`, stops the paste pipeline after this
    /// extension instead of passing its output to downstream `on_paste` hooks.
    #[serde(default)]
    pub stop: bool,
}

fn parse_usize_field(obj: &JsonMap<String, JsonValue>, key: &str, idx: usize) -> Result<usize, String> {
    let raw = obj
        .get(key)
        .and_then(JsonValue::as_u64)
        .ok_or_else(|| format!("edit[{idx}].{key} must be a non-negative integer"))?;
    usize::try_from(raw).map_err(|_| format!("edit[{idx}].{key} exceeds usize"))
}

fn parse_label_list_any(
    obj: &JsonMap<String, JsonValue>,
    keys: &[&str],
    max_items: usize,
) -> Result<Vec<String>, String> {
    for &key in keys {
        let Some(val) = obj.get(key) else { continue };
        if val.is_null() {
            return Ok(Vec::new());
        }
        if let Some(s) = val.as_str() {
            let trimmed = s.trim();
            return Ok(if !trimmed.is_empty() && trimmed.len() <= 128 {
                vec![trimmed.to_string()]
            } else {
                Vec::new()
            });
        }
        if let Some(arr) = val.as_array() {
            return Ok(arr
                .iter()
                .filter_map(JsonValue::as_str)
                .filter(|s| !s.is_empty() && s.len() <= 128)
                .take(max_items)
                .map(String::from)
                .collect());
        }
        return Err(format!(
            "`{key}` must be an array of label strings (or a single label string)"
        ));
    }
    Ok(Vec::new())
}

fn parse_clamped_ms_any(obj: &JsonMap<String, JsonValue>, keys: &[&str], default: u32) -> u32 {
    for &key in keys {
        if let Some(v) = obj.get(key).and_then(|v| {
            v.as_u64().or_else(|| {
                v.as_f64()
                    .filter(|f| f.is_finite() && *f >= 0.0)
                    .map(|f| f.round() as u64)
            })
        }) {
            return v.min(MAX_ANIMATION_MS as u64) as u32;
        }
    }
    default
}

fn get_any<'a>(obj: &'a JsonMap<String, JsonValue>, keys: &[&str]) -> Option<&'a JsonValue> {
    for &k in keys {
        if let Some(v) = obj.get(k) {
            return Some(v);
        }
    }
    None
}

#[cfg(test)]
pub fn validate_editor_effect(raw: &JsonValue) -> Result<EditorEffectPayload, String> {
    validate_editor_effect_with_selection(raw, None)
}

/// Validate an extension command or paste handler return value.
///
/// When `selection` is provided (`Some((from, to))`), supports ergonomic
/// shorthands in addition to explicit `edits`:
/// - `replace: "..."` (or `replace_selection: "..."`) replaces `from..to`
/// - `insert: "..."` inserts at `to`
/// - `edits: (from: ..., to: ..., insert: ...)` accepts a single edit dict
///   (forgiving Typst's 1-element tuple trailing-comma gotcha).
pub fn validate_editor_effect_with_selection(
    raw: &JsonValue,
    selection: Option<(usize, usize)>,
) -> Result<EditorEffectPayload, String> {
    if raw.is_null() {
        return Ok(EditorEffectPayload::default());
    }
    let Some(obj) = raw.as_object() else {
        return Err("extension handler must return a dictionary or none".into());
    };

    let mut edits = Vec::new();
    let mut total_bytes = 0usize;

    match obj.get("edits") {
        None | Some(JsonValue::Null) => {
            // Ergonomic shorthands when `edits` is omitted.
            let replace_str = get_any(obj, &["replace", "replace_selection", "replace-selection"])
                .filter(|v| !v.is_null());
            let insert_str = obj.get("insert").filter(|v| !v.is_null());

            if let Some(val) = replace_str {
                let text = val
                    .as_str()
                    .ok_or_else(|| "`replace` shorthand must be a string".to_string())?;
                let (from, to) = selection.ok_or_else(|| {
                    "`replace` shorthand requires an editor selection context".to_string()
                })?;
                if text.len() > MAX_EDIT_BYTES {
                    return Err("extension edit payload exceeds size limit".into());
                }
                edits.push(TextEditEffect {
                    from,
                    to,
                    insert: text.to_string(),
                });
            } else if let Some(val) = insert_str {
                let text = val
                    .as_str()
                    .ok_or_else(|| "`insert` shorthand must be a string".to_string())?;
                let (_, to) = selection.ok_or_else(|| {
                    "`insert` shorthand requires an editor selection context".to_string()
                })?;
                if text.len() > MAX_EDIT_BYTES {
                    return Err("extension edit payload exceeds size limit".into());
                }
                edits.push(TextEditEffect {
                    from: to,
                    to,
                    insert: text.to_string(),
                });
            }
        }
        Some(JsonValue::Object(single)) => {
            // Forgive Typst's missing trailing comma on a 1-element edit tuple:
            // `edits: ((from: 0, to: 1, insert: "x"))` evaluates to a dict.
            let from = parse_usize_field(single, "from", 0)?;
            let to = parse_usize_field(single, "to", 0)?;
            if to < from {
                return Err(format!("edit[0] has to ({to}) < from ({from})"));
            }
            let insert = single
                .get("insert")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| "edit[0].insert must be a string".to_string())?
                .to_string();
            if insert.len() > MAX_EDIT_BYTES {
                return Err("extension edit payload exceeds size limit".into());
            }
            edits.push(TextEditEffect { from, to, insert });
        }
        Some(JsonValue::Array(arr)) => {
            if arr.len() > MAX_EDITS {
                return Err(format!(
                    "extension returned {} edits (max {MAX_EDITS})",
                    arr.len()
                ));
            }
            edits.reserve(arr.len());
            for (i, item) in arr.iter().enumerate() {
                let Some(eobj) = item.as_object() else {
                    return Err(format!("edit[{i}] must be a dictionary"));
                };
                let from = parse_usize_field(eobj, "from", i)?;
                let to = parse_usize_field(eobj, "to", i)?;
                if to < from {
                    return Err(format!("edit[{i}] has to ({to}) < from ({from})"));
                }
                let insert = eobj
                    .get("insert")
                    .and_then(JsonValue::as_str)
                    .ok_or_else(|| format!("edit[{i}].insert must be a string"))?
                    .to_string();
                total_bytes += insert.len();
                if total_bytes > MAX_EDIT_BYTES {
                    return Err("extension edit payload exceeds size limit".into());
                }
                edits.push(TextEditEffect { from, to, insert });
            }
        }
        Some(_) => {
            return Err(
                "`edits` must be an array of edit dictionaries (in Typst, a 1-element array needs a trailing comma: `(edit,)`)"
                    .into(),
            );
        }
    }

    // Sort and verify edits do not overlap so CodeMirror's `dispatch({ changes })`
    // can never throw `RangeError: Changes may not overlap`.
    if edits.len() > 1 {
        let mut sorted: Vec<(usize, usize)> = edits.iter().map(|e| (e.from, e.to)).collect();
        sorted.sort_unstable();
        for pair in sorted.windows(2) {
            if pair[1].0 < pair[0].1 {
                return Err(format!(
                    "extension returned overlapping edit ranges ({}..{} and {}..{})",
                    pair[0].0, pair[0].1, pair[1].0, pair[1].1
                ));
            }
        }
    }

    let cursor = obj
        .get("cursor")
        .and_then(JsonValue::as_u64)
        .and_then(|v| usize::try_from(v).ok());

    let toast = match obj.get("toast") {
        None | Some(JsonValue::Null) => None,
        Some(JsonValue::String(msg)) => {
            let trimmed = msg.trim();
            (!trimmed.is_empty()).then(|| ToastEffect {
                level: "info".into(),
                message: truncate_chars(trimmed, MAX_TOAST_LEN),
            })
        }
        Some(JsonValue::Object(tobj)) => {
            let level = tobj
                .get("level")
                .and_then(JsonValue::as_str)
                .filter(|s| matches!(*s, "success" | "warning" | "error"))
                .unwrap_or("info");
            let trimmed = tobj
                .get("message")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .trim();
            (!trimmed.is_empty()).then(|| ToastEffect {
                level: level.into(),
                message: truncate_chars(trimmed, MAX_TOAST_LEN),
            })
        }
        Some(_) => return Err("toast must be a string or dictionary".into()),
    };

    let handled = obj
        .get("handled")
        .and_then(JsonValue::as_bool)
        .unwrap_or(!edits.is_empty() || toast.is_some());

    let stop = obj
        .get("stop")
        .and_then(JsonValue::as_bool)
        .unwrap_or(false);

    Ok(EditorEffectPayload {
        edits,
        cursor,
        toast,
        handled,
        stop,
    })
}

// ─── Presentation effects (WAAPI keyframes + speaker notes) ──────────────────

/// One validated Web Animations API keyframe object (strictly allowlisted CSS
/// properties + optional `offset` in `0.0..=1.0`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ValidatedKeyframe {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset: Option<f64>,
    #[serde(flatten)]
    pub props: BTreeMap<String, JsonValue>,
}

/// Validated WAAPI animation track (`el.animate(keyframes, { duration, delay, easing, fill })`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AnimationTrack {
    pub keyframes: Vec<ValidatedKeyframe>,
    pub duration_ms: u32,
    pub delay_ms: u32,
    pub easing: String,
    pub fill: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SlideTransitionSpec {
    pub outgoing: Option<AnimationTrack>,
    pub incoming: Option<AnimationTrack>,
    /// `data-typst-label` names to morph across outgoing -> incoming slides
    /// (Keynote-style Magic Move).
    pub morph_labels: Vec<String>,
    /// Duration used for Magic Move morph interpolation.
    pub morph_duration_ms: u32,
    pub morph_easing: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ElementAnimationSpec {
    /// Target `data-typst-label` value inside the slide SVG.
    pub target: String,
    /// Animation mode: `"enter"` (hidden before step, shown at step),
    /// `"emphasis"` (remains visible before/after), or `"exit"` (visible before,
    /// hidden after step).
    pub mode: String,
    pub track: AnimationTrack,
}

/// Per-target step choreography metadata so the presentation stage can compute
/// exact element visibility at any arbitrary step (e.g. after live recompiles,
/// blackout toggles, or stepping backward from a later slide).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SlideStepTarget {
    pub target: String,
    pub step: usize,
    /// `"enter"` | `"emphasis"` | `"exit"`
    pub mode: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SlidePlanEntry {
    pub page: usize,
    pub notes: Option<String>,
    pub steps: usize,
    /// Labels hidden at step 0 (backward-compatible summary of `enter` targets with `step > 0`).
    pub hidden_initially: Vec<String>,
    /// Detailed per-step target choreography (`enter` / `emphasis` / `exit`).
    pub step_targets: Vec<SlideStepTarget>,
    /// Whether this slide has `step == 0` on-enter element animations.
    pub has_enter_animations: bool,
    pub transition_hint: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct PresentationPlan {
    pub extension_id: Option<String>,
    pub requires_svg: bool,
    pub slides: Vec<SlidePlanEntry>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

fn normalize_anim_mode(raw: Option<&str>) -> String {
    match raw {
        Some("emphasis") => "emphasis".into(),
        Some("exit") => "exit".into(),
        _ => "enter".into(),
    }
}

pub fn validate_presentation_plan(
    raw: &JsonValue,
    extension_id: String,
    requires_svg: bool,
    total_pages: usize,
) -> Result<PresentationPlan, String> {
    if raw.is_null() {
        return Ok(PresentationPlan {
            extension_id: Some(extension_id),
            requires_svg,
            slides: Vec::new(),
            warnings: Vec::new(),
        });
    }
    let Some(obj) = raw.as_object() else {
        return Err("slide_plan must return a dictionary or none".into());
    };
    let req_svg = get_any(obj, &["requires_svg", "requires-svg"])
        .and_then(JsonValue::as_bool)
        .unwrap_or(requires_svg);

    let raw_slides: Vec<&JsonValue> = match obj.get("slides") {
        None | Some(JsonValue::Null) => Vec::new(),
        Some(JsonValue::Array(arr)) => arr.iter().collect(),
        Some(single @ JsonValue::Object(_)) => vec![single],
        Some(_) => {
            return Err(
                "slide_plan `slides` must be an array of slide dictionaries (in Typst, a 1-element array needs a trailing comma: `(slide,)`)"
                    .into(),
            );
        }
    };

    let mut slides = Vec::new();
    for item in raw_slides {
        let Some(sobj) = item.as_object() else {
            continue;
        };
        let Some(page_u64) = sobj.get("page").and_then(JsonValue::as_u64) else {
            continue;
        };
        let Ok(page) = usize::try_from(page_u64) else {
            continue;
        };
        if page >= total_pages {
            continue;
        }
        let notes = sobj
            .get("notes")
            .and_then(JsonValue::as_str)
            .map(|s| truncate_chars(s.trim(), MAX_NOTE_LEN))
            .filter(|s| !s.is_empty());
        let steps = sobj
            .get("steps")
            .and_then(JsonValue::as_u64)
            .unwrap_or(0)
            .min(MAX_STEPS_PER_SLIDE as u64) as usize;
        let hidden_initially = parse_label_list_any(
            sobj,
            &["hidden_initially", "hidden-initially"],
            MAX_STEPS_PER_SLIDE,
        )?;
        let raw_targets = get_any(sobj, &["step_targets", "step-targets"]);
        let step_targets: Vec<SlideStepTarget> = match raw_targets {
            Some(JsonValue::Array(a)) => a
                .iter()
                .take(MAX_STEPS_PER_SLIDE * 4)
                .filter_map(|t| {
                    let tobj = t.as_object()?;
                    let target = tobj.get("target").and_then(JsonValue::as_str)?;
                    if target.is_empty() || target.len() > 128 {
                        return None;
                    }
                    let step = tobj
                        .get("step")
                        .and_then(JsonValue::as_u64)
                        .unwrap_or(1)
                        .min(MAX_STEPS_PER_SLIDE as u64) as usize;
                    let mode = normalize_anim_mode(tobj.get("mode").and_then(JsonValue::as_str));
                    Some(SlideStepTarget {
                        target: target.to_string(),
                        step,
                        mode,
                    })
                })
                .collect(),
            Some(JsonValue::Object(tobj)) => {
                if let Some(target) = tobj.get("target").and_then(JsonValue::as_str) {
                    if !target.is_empty() && target.len() <= 128 {
                        let step = tobj
                            .get("step")
                            .and_then(JsonValue::as_u64)
                            .unwrap_or(1)
                            .min(MAX_STEPS_PER_SLIDE as u64)
                            as usize;
                        let mode =
                            normalize_anim_mode(tobj.get("mode").and_then(JsonValue::as_str));
                        vec![SlideStepTarget {
                            target: target.to_string(),
                            step,
                            mode,
                        }]
                    } else {
                        Vec::new()
                    }
                } else {
                    Vec::new()
                }
            }
            _ => Vec::new(),
        };
        let has_enter_animations = get_any(sobj, &["has_enter_animations", "has-enter-animations"])
            .and_then(JsonValue::as_bool)
            .unwrap_or_else(|| step_targets.iter().any(|t| t.step == 0));
        let transition_hint = sobj
            .get("transition")
            .and_then(JsonValue::as_str)
            .map(|s| truncate_chars(s, 64));

        slides.push(SlidePlanEntry {
            page,
            notes,
            steps,
            hidden_initially,
            step_targets,
            has_enter_animations,
            transition_hint,
        });
    }

    let warnings = obj
        .get("warnings")
        .and_then(JsonValue::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(JsonValue::as_str)
                .map(|s| truncate_chars(s.trim(), MAX_TOAST_LEN))
                .filter(|s| !s.is_empty())
                .take(MAX_WARNINGS)
                .collect()
        })
        .unwrap_or_default();

    Ok(PresentationPlan {
        extension_id: Some(extension_id),
        requires_svg: req_svg,
        slides,
        warnings,
    })
}

pub fn validate_transition_spec(raw: &JsonValue) -> Result<Option<SlideTransitionSpec>, String> {
    if raw.is_null() {
        return Ok(None);
    }
    let Some(obj) = raw.as_object() else {
        return Err("transition hook must return a dictionary or none".into());
    };
    let outgoing = obj
        .get("outgoing")
        .filter(|v| !v.is_null())
        .map(validate_track)
        .transpose()?;
    let incoming = obj
        .get("incoming")
        .filter(|v| !v.is_null())
        .map(validate_track)
        .transpose()?;
    let morph_labels = parse_label_list_any(obj, &["morph", "morph_labels", "morph-labels"], 32)?;
    let morph_duration_ms = parse_clamped_ms_any(
        obj,
        &["morph_duration_ms", "morph-duration-ms", "morph_duration", "morph-duration"],
        450,
    );
    let morph_easing = validate_easing(
        get_any(obj, &["morph_easing", "morph-easing"])
            .and_then(JsonValue::as_str)
            .unwrap_or("cubic-bezier(0.22, 1, 0.36, 1)"),
    );

    if outgoing.is_none() && incoming.is_none() && morph_labels.is_empty() {
        return Ok(None);
    }

    Ok(Some(SlideTransitionSpec {
        outgoing,
        incoming,
        morph_labels,
        morph_duration_ms,
        morph_easing,
    }))
}

pub fn validate_element_animations(raw: &JsonValue) -> Result<Vec<ElementAnimationSpec>, String> {
    if raw.is_null() {
        return Ok(Vec::new());
    }
    let items: Vec<&JsonValue> = match raw {
        JsonValue::Array(arr) => arr.iter().take(64).collect(),
        single @ JsonValue::Object(_) => vec![single],
        _ => {
            return Err(
                "animate_element hook must return an array of animation specs (or a single spec, or none)"
                    .into(),
            );
        }
    };
    let mut out = Vec::new();
    for item in items {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let Some(target) = obj.get("target").and_then(JsonValue::as_str) else {
            continue;
        };
        if target.is_empty() || target.len() > 128 {
            continue;
        }
        let mode = normalize_anim_mode(obj.get("mode").and_then(JsonValue::as_str));
        let track = validate_track(item)?;
        out.push(ElementAnimationSpec {
            target: target.to_string(),
            mode,
            track,
        });
    }
    Ok(out)
}

fn validate_track(raw: &JsonValue) -> Result<AnimationTrack, String> {
    let Some(obj) = raw.as_object() else {
        return Err("animation track must be a dictionary".into());
    };
    let raw_kf = obj
        .get("keyframes")
        .and_then(JsonValue::as_array)
        .ok_or_else(|| "animation track requires a `keyframes` array".to_string())?;
    if raw_kf.is_empty() || raw_kf.len() > MAX_KEYFRAMES_PER_TRACK {
        return Err(format!(
            "keyframes length must be 1..={MAX_KEYFRAMES_PER_TRACK}"
        ));
    }

    let mut keyframes = Vec::with_capacity(raw_kf.len());
    let mut last_offset: Option<f64> = None;
    for kf in raw_kf {
        let Some(kobj) = kf.as_object() else {
            return Err("each keyframe must be a dictionary".into());
        };
        let offset = match kobj.get("offset") {
            Some(v) if !v.is_null() => {
                let Some(o) = v.as_f64() else {
                    return Err("keyframe offset must be a finite number".into());
                };
                if !o.is_finite() {
                    return Err("keyframe offset must be finite".into());
                }
                let clamped = o.clamp(0.0, 1.0);
                if let Some(prev) = last_offset {
                    if clamped < prev {
                        return Err(format!(
                            "keyframe offsets must be non-decreasing ({clamped} < {prev})"
                        ));
                    }
                }
                last_offset = Some(clamped);
                Some(clamped)
            }
            _ => None,
        };
        let mut props = BTreeMap::new();
        for (k, v) in kobj {
            if k == "offset" {
                continue;
            }
            let Some(canon_k) = canonical_anim_prop(k) else {
                return Err(format!(
                    "disallowed animation property {k:?}; allowed: {ALLOWED_ANIM_PROPS:?} (or kebab-case clip-path / transform-origin)"
                ));
            };
            match v {
                JsonValue::Number(n) if n.as_f64().is_some_and(f64::is_finite) => {
                    props.insert(canon_k.to_string(), v.clone());
                }
                JsonValue::String(s) => {
                    let normalized = normalize_css_minus(s);
                    if is_safe_css_value(&normalized) {
                        props.insert(canon_k.to_string(), JsonValue::String(normalized));
                    } else {
                        return Err(format!("invalid value for animation property {k:?}"));
                    }
                }
                _ => {
                    return Err(format!("invalid value for animation property {k:?}"));
                }
            }
        }
        if props.is_empty() {
            return Err("each keyframe must animate at least one property".into());
        }
        keyframes.push(ValidatedKeyframe { offset, props });
    }

    let duration_ms = parse_clamped_ms_any(obj, &["duration_ms", "duration-ms", "duration"], 350);
    let delay_ms = parse_clamped_ms_any(obj, &["delay_ms", "delay-ms", "delay"], 0);
    let easing_raw = normalize_css_minus(
        obj.get("easing")
            .and_then(JsonValue::as_str)
            .unwrap_or("ease-out"),
    );
    let easing = validate_easing(&easing_raw);
    let fill = obj
        .get("fill")
        .and_then(JsonValue::as_str)
        .filter(|s| matches!(*s, "none" | "forwards" | "backwards"))
        .unwrap_or("both");

    Ok(AnimationTrack {
        keyframes,
        duration_ms,
        delay_ms,
        easing,
        fill: fill.into(),
    })
}

/// Strictly allowlist CSS animation value characters and block dangerous CSS
/// functions (`url`, `expression`, `var`, `attr`, `image-set`).
fn is_safe_css_value(s: &str) -> bool {
    let trimmed = s.trim();
    if trimmed.is_empty() || trimmed.len() > 256 {
        return false;
    }
    // Strict character allowlist: blocks `\`, `;`, `{`, `}`, `/*`, quotes, `:`, etc.
    if !trimmed.bytes().all(|b| {
        b.is_ascii_alphanumeric()
            || matches!(b, b' ' | b'%' | b'.' | b',' | b'(' | b')' | b'-' | b'+')
    }) {
        return false;
    }
    // Check balanced parentheses and reject dangerous CSS functions.
    if !trimmed.contains('(') {
        return !trimmed.contains(')');
    }
    let mut depth = 0i32;
    for b in trimmed.bytes() {
        if b == b'(' {
            depth += 1;
        } else if b == b')' {
            depth -= 1;
            if depth < 0 {
                return false;
            }
        }
    }
    if depth != 0 {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    !(lower.contains("url(")
        || lower.contains("expression(")
        || lower.contains("var(")
        || lower.contains("attr(")
        || lower.contains("image-set("))
}

fn validate_easing(raw: &str) -> String {
    let trimmed = raw.trim();
    match trimmed {
        "linear" | "ease" | "ease-in" | "ease-out" | "ease-in-out" | "step-start" | "step-end" => {
            trimmed.to_string()
        }
        _ => {
            if let Some(inner) = trimmed
                .strip_prefix("cubic-bezier(")
                .and_then(|s| s.strip_suffix(')'))
            {
                let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
                if parts.len() == 4 {
                    if let (Ok(x1), Ok(y1), Ok(x2), Ok(y2)) = (
                        parts[0].parse::<f64>(),
                        parts[1].parse::<f64>(),
                        parts[2].parse::<f64>(),
                        parts[3].parse::<f64>(),
                    ) {
                        if x1.is_finite()
                            && y1.is_finite()
                            && x2.is_finite()
                            && y2.is_finite()
                            && (0.0..=1.0).contains(&x1)
                            && (0.0..=1.0).contains(&x2)
                        {
                            return format!("cubic-bezier({x1}, {y1}, {x2}, {y2})");
                        }
                    }
                }
            }
            if let Some(inner) = trimmed
                .strip_prefix("steps(")
                .and_then(|s| s.strip_suffix(')'))
            {
                let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
                if let Some(Ok(n)) = parts.first().map(|p| p.parse::<u32>()) {
                    if (1..=100).contains(&n) {
                        if parts.len() == 1 {
                            return format!("steps({n})");
                        }
                        if parts.len() == 2
                            && matches!(
                                parts[1],
                                "start"
                                    | "end"
                                    | "jump-start"
                                    | "jump-end"
                                    | "jump-none"
                                    | "jump-both"
                            )
                        {
                            return format!("steps({n}, {})", parts[1]);
                        }
                    }
                }
            }
            "ease-out".to_string()
        }
    }
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

#[cfg(test)]
mod tests {
    use super::{validate_editor_effect, validate_transition_spec};
    use serde_json::json;

    #[test]
    fn rejects_disallowed_css_animation_property() {
        let bad = json!({
            "incoming": {
                "duration_ms": 300,
                "keyframes": [
                    { "backgroundImage": "url(https://evil.test/x)" },
                    { "opacity": 1 }
                ]
            }
        });
        assert!(validate_transition_spec(&bad).is_err());
    }

    #[test]
    fn rejects_css_escape_bypass_and_unsorted_offsets() {
        let escaped = json!({
            "incoming": {
                "duration_ms": 300,
                "keyframes": [
                    { "filter": "\\75rl(https://evil.test/x)" },
                    { "opacity": 1 }
                ]
            }
        });
        assert!(validate_transition_spec(&escaped).is_err());

        let unsorted = json!({
            "incoming": {
                "duration_ms": 300,
                "keyframes": [
                    { "offset": 0.8, "opacity": 0 },
                    { "offset": 0.2, "opacity": 1 }
                ]
            }
        });
        assert!(validate_transition_spec(&unsorted).is_err());
    }

    #[test]
    fn clamps_u64_duration_without_wrapping_and_sanitizes_easing() {
        let spec = validate_transition_spec(&json!({
            "incoming": {
                // u32::MAX + 2 must clamp to 5000, NOT wrap to 1!
                "duration_ms": 4_294_967_297u64,
                "easing": "cubic-bezier(0,0,1,1) evil()",
                "keyframes": [
                    { "opacity": 0, "transform": "translateX(40px)" },
                    { "opacity": 1, "transform": "translateX(0px)" }
                ]
            },
            "morph": ["hero-title"]
        }))
        .expect("valid spec")
        .expect("non-empty spec");

        let incoming = spec.incoming.expect("incoming track");
        assert_eq!(incoming.duration_ms, 5000);
        assert_eq!(incoming.easing, "ease-out");
        assert_eq!(spec.morph_labels, vec!["hero-title"]);
    }

    #[test]
    fn validates_editor_edits_and_rejects_overlaps() {
        let eff = validate_editor_effect(&json!({
            "edits": [{ "from": 0, "to": 5, "insert": "alpha" }],
            "toast": { "level": "success", "message": "Converted!" }
        }))
        .expect("valid effect");
        assert!(eff.handled);
        assert_eq!(eff.edits.len(), 1);
        assert_eq!(eff.toast.expect("toast").level, "success");

        let overlapping = json!({
            "edits": [
                { "from": 0, "to": 5, "insert": "a" },
                { "from": 3, "to": 8, "insert": "b" }
            ]
        });
        assert!(validate_editor_effect(&overlapping).is_err());
    }

    #[test]
    fn normalizes_unicode_minus_kebab_props_and_shorthands() {
        use super::validate_editor_effect_with_selection;

        let spec = validate_transition_spec(&json!({
            "incoming": {
                "duration": 420,
                "keyframes": [
                    { "clip-path": "inset(0 100% 0 0)", "transform": "translateX(\u{2212}100%)", "transform-origin": "0 0" },
                    { "clip-path": "inset(0 0 0 0)", "transform": "translateX(0%)", "transform-origin": "0 0" }
                ]
            },
            "morph": "hero-title"
        }))
        .expect("valid normalized spec")
        .expect("non-empty spec");

        let inc = spec.incoming.expect("incoming");
        assert_eq!(inc.duration_ms, 420);
        assert_eq!(inc.keyframes[0].props["transform"], "translateX(-100%)");
        assert_eq!(inc.keyframes[0].props["clipPath"], "inset(0 100% 0 0)");
        assert_eq!(inc.keyframes[0].props["transformOrigin"], "0 0");
        assert_eq!(spec.morph_labels, vec!["hero-title"]);

        let shorthand = validate_editor_effect_with_selection(
            &json!({ "replace": "hello" }),
            Some((2, 7)),
        )
        .expect("replace shorthand");
        assert_eq!(shorthand.edits.len(), 1);
        assert_eq!(shorthand.edits[0].from, 2);
        assert_eq!(shorthand.edits[0].to, 7);
        assert_eq!(shorthand.edits[0].insert, "hello");

        let single_dict_edit = validate_editor_effect(&json!({
            "edits": { "from": 0, "to": 1, "insert": "x" }
        }))
        .expect("single dict edit accepted");
        assert_eq!(single_dict_edit.edits.len(), 1);

        assert!(validate_editor_effect(&json!({ "edits": "not-an-array" })).is_err());
    }
}
