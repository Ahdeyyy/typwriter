//! Strict schema validation for extension return values (editor effects).
//!
//! Extensions return plain Typst dicts/arrays, serialized to `serde_json::Value`
//! at the boundary. Every field is validated and clamped here before crossing
//! into the Svelte/CodeMirror/WebView layer:
//! - Edit count, byte caps, and non-overlapping range checks prevent freezing
//!   or crashing CodeMirror.

use serde::{Deserialize, Serialize};
use serde_json::{Map as JsonMap, Value as JsonValue};

const MAX_EDITS: usize = 500;
const MAX_EDIT_BYTES: usize = 2 * 1024 * 1024;
const MAX_TOAST_LEN: usize = 400;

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

fn parse_usize_field(
    obj: &JsonMap<String, JsonValue>,
    key: &str,
    idx: usize,
) -> Result<usize, String> {
    let raw = obj
        .get(key)
        .and_then(JsonValue::as_u64)
        .ok_or_else(|| format!("edit[{idx}].{key} must be a non-negative integer"))?;
    usize::try_from(raw).map_err(|_| format!("edit[{idx}].{key} exceeds usize"))
}

fn get_any<'a>(obj: &'a JsonMap<String, JsonValue>, keys: &[&str]) -> Option<&'a JsonValue> {
    for &k in keys {
        if let Some(v) = obj.get(k) {
            return Some(v);
        }
    }
    None
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    s.chars().take(max_chars).collect()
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

#[cfg(test)]
mod tests {
    use super::{validate_editor_effect, validate_editor_effect_with_selection};
    use serde_json::json;

    #[test]
    fn validates_shorthands_and_single_edit_dict() {
        let rep = validate_editor_effect_with_selection(
            &json!({ "replace": "hello", "toast": "Updated" }),
            Some((2, 5)),
        )
        .expect("replace shorthand");
        assert!(rep.handled);
        assert_eq!(rep.edits.len(), 1);
        assert_eq!(rep.edits[0].from, 2);
        assert_eq!(rep.edits[0].to, 5);
        assert_eq!(rep.edits[0].insert, "hello");
        assert_eq!(rep.toast.as_ref().unwrap().message, "Updated");

        let single = validate_editor_effect(&json!({
            "edits": { "from": 0, "to": 1, "insert": "x" }
        }))
        .expect("single edit dict");
        assert_eq!(single.edits.len(), 1);
    }

    #[test]
    fn rejects_overlapping_edits() {
        let err = validate_editor_effect(&json!({
            "edits": [
                { "from": 0, "to": 5, "insert": "a" },
                { "from": 3, "to": 7, "insert": "b" }
            ]
        }));
        assert!(err.is_err());
    }
}
