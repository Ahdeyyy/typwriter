//! Static `extension.toml` manifest schema and validation.
//!
//! Keeping metadata, permissions, commands, and hook declarations in TOML lets
//! Typwriter list extensions, show permissions in Settings, and decide which
//! extensions apply to an event *without* evaluating any user Typst code at
//! startup.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use thiserror::Error;

/// Current supported extension manifest API version.
pub const EXTENSION_API_VERSION: u32 = 1;

/// Exhaustive set of capabilities an extension may declare.
pub const ALLOWED_PERMISSIONS: &[&str] = &[
    "editor.edit",
    "paste.transform",
    "presentation.animate",
    "preview.svg",
];

#[derive(Debug, Error)]
pub enum ManifestError {
    #[error("failed to parse extension.toml: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("invalid manifest: {0}")]
    Invalid(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtensionManifest {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default = "default_api_version")]
    pub api_version: u32,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    #[serde(default = "default_entry")]
    pub entry: String,
    #[serde(default)]
    pub permissions: Vec<String>,
    /// Optional peer extension IDs this extension may import via `@ext/<id>:0.1.0`.
    /// Only active, trusted peers that explicitly opt in via `[api].exports` are
    /// exposed; disabled or missing peers resolve to a stub with `available = false`.
    #[serde(default)]
    pub uses: Vec<String>,
    /// Optional public API surface exported to peer extensions declaring `uses = ["<id>"]`.
    #[serde(default)]
    pub api: ExtensionApiDef,
    /// Optional preferred preview renderer (`"png"` or `"svg"`). When `"svg"`
    /// and the extension has `"preview.svg"` permission, presentation mode
    /// automatically uses SVG rendering for animated slides.
    #[serde(default)]
    pub requires_renderer: Option<String>,
    #[serde(default)]
    pub commands: Vec<ExtensionCommandDef>,
    #[serde(default)]
    pub hooks: ExtensionHooksDef,
    #[serde(default)]
    pub presentation: ExtensionPresentationDef,
    #[serde(default)]
    pub settings: Vec<ExtensionSettingDef>,
}

fn default_api_version() -> u32 {
    EXTENSION_API_VERSION
}

fn default_entry() -> String {
    "main.typ".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtensionCommandDef {
    /// Local command id (namespaced as `ext.<ext_id>.<id>` in the app).
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub default_shortcut: Option<String>,
    /// Activation scope: `"typst-editor"` (default), `"text-editor"`, or `"always"`.
    #[serde(default = "default_when")]
    pub when: String,
    /// Exported Typst function name in `entry` invoked when this command runs.
    pub handler: String,
}

fn default_when() -> String {
    "typst-editor".to_string()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ExtensionHooksDef {
    /// Exported Typst function invoked on paste (`(ctx) => effects`).
    #[serde(default)]
    pub on_paste: Option<String>,
    /// Optional default order in the `on_paste` pipeline (lower runs first;
    /// default `50`, valid range `-1000..=1000`). Users can override order in
    /// Settings -> Extensions.
    #[serde(default)]
    pub paste_priority: Option<i32>,
    /// Exported Typst function returning slide notes/steps/grouping (`(deck) => plan`).
    #[serde(default)]
    pub slide_plan: Option<String>,
    /// Exported Typst function returning slide-to-slide WAAPI transition tracks.
    #[serde(default)]
    pub transition: Option<String>,
    /// Exported Typst function returning element-level WAAPI animation tracks.
    #[serde(default)]
    pub animate_element: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ExtensionApiDef {
    /// Exported pure Typst function names exposed to peer extensions via `@ext/<id>:0.1.0`.
    #[serde(default)]
    pub exports: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ExtensionPresentationDef {
    /// Typst `#metadata(...) <label>` labels this extension inspects.
    /// Empty means inspect all labeled metadata elements.
    #[serde(default)]
    pub metadata_labels: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ExtensionSettingOption {
    pub value: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ExtensionSettingDef {
    pub key: String,
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    /// `"bool"` | `"string"` | `"number"` | `"select"`
    #[serde(rename = "type")]
    pub kind: String,
    pub default: JsonValue,
    #[serde(default)]
    pub options: Vec<ExtensionSettingOption>,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
    #[serde(default)]
    pub step: Option<f64>,
}

impl ExtensionSettingDef {
    /// Validate and normalize a candidate user value against this setting definition.
    pub fn validate_value(&self, raw: &JsonValue) -> Result<JsonValue, String> {
        match self.kind.as_str() {
            "bool" => raw
                .as_bool()
                .map(JsonValue::Bool)
                .ok_or_else(|| format!("setting {:?} must be a boolean", self.key)),
            "string" => raw
                .as_str()
                .map(|s| JsonValue::String(s.chars().take(512).collect()))
                .ok_or_else(|| format!("setting {:?} must be a string", self.key)),
            "number" => {
                let n = raw
                    .as_f64()
                    .filter(|v| v.is_finite())
                    .ok_or_else(|| format!("setting {:?} must be a finite number", self.key))?;
                let mut clamped = n;
                if let Some(min) = self.min {
                    clamped = clamped.max(min);
                }
                if let Some(max) = self.max {
                    clamped = clamped.min(max);
                }
                if clamped.fract() == 0.0
                    && clamped >= i64::MIN as f64
                    && clamped <= i64::MAX as f64
                {
                    Ok(JsonValue::from(clamped as i64))
                } else {
                    Ok(JsonValue::from(clamped))
                }
            }
            "select" => {
                let s = raw
                    .as_str()
                    .ok_or_else(|| format!("setting {:?} must be a string option", self.key))?;
                if self.options.iter().any(|o| o.value == s) {
                    Ok(JsonValue::String(s.to_string()))
                } else {
                    let allowed: Vec<&str> = self.options.iter().map(|o| o.value.as_str()).collect();
                    Err(format!(
                        "setting {:?} must be one of {allowed:?}, got {s:?}",
                        self.key
                    ))
                }
            }
            other => Err(format!("unknown setting type {other:?}")),
        }
    }
}

impl ExtensionManifest {
    pub fn parse_str(raw: &str) -> Result<Self, ManifestError> {
        let manifest: Self = toml::from_str(raw)?;
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn has_permission(&self, perm: &str) -> bool {
        self.permissions.iter().any(|p| p == perm)
    }

    /// Resolve effective settings by overlaying persisted user overrides onto
    /// validated manifest defaults.
    pub fn resolve_settings(
        &self,
        overrides: Option<&HashMap<String, JsonValue>>,
    ) -> HashMap<String, JsonValue> {
        let mut out = HashMap::with_capacity(self.settings.len());
        for def in &self.settings {
            let val = overrides
                .and_then(|map| map.get(&def.key))
                .and_then(|v| def.validate_value(v).ok())
                .unwrap_or_else(|| def.default.clone());
            out.insert(def.key.clone(), val);
        }
        out
    }

    pub fn validate_setting(&self, key: &str, value: &JsonValue) -> Result<JsonValue, String> {
        let def = self
            .settings
            .iter()
            .find(|s| s.key == key)
            .ok_or_else(|| format!("unknown setting {key:?} for extension {:?}", self.id))?;
        def.validate_value(value)
    }

    pub fn validate(&self) -> Result<(), ManifestError> {
        if !is_valid_slug(&self.id) {
            return Err(ManifestError::Invalid(format!(
                "invalid extension id {:?}: must be 1..48 lowercase ASCII letters, digits, '-' or '_'",
                self.id
            )));
        }
        if self.name.trim().is_empty() {
            return Err(ManifestError::Invalid("name cannot be empty".into()));
        }
        if self.version.trim().is_empty() {
            return Err(ManifestError::Invalid("version cannot be empty".into()));
        }
        if self.api_version != EXTENSION_API_VERSION {
            return Err(ManifestError::Invalid(format!(
                "unsupported api_version {} (expected {EXTENSION_API_VERSION})",
                self.api_version
            )));
        }
        if !is_safe_rel_path(&self.entry) || !self.entry.ends_with(".typ") {
            return Err(ManifestError::Invalid(format!(
                "entry {:?} must be a relative .typ path inside the extension folder",
                self.entry
            )));
        }
        for perm in &self.permissions {
            if !ALLOWED_PERMISSIONS.contains(&perm.as_str()) {
                return Err(ManifestError::Invalid(format!(
                    "unknown permission {perm:?}"
                )));
            }
        }
        if self.uses.len() > 16 {
            return Err(ManifestError::Invalid(
                "uses cannot exceed 16 peer extensions".into(),
            ));
        }
        let mut seen_uses = HashSet::new();
        for peer_id in &self.uses {
            if !is_valid_slug(peer_id) {
                return Err(ManifestError::Invalid(format!(
                    "invalid peer extension id {peer_id:?} in `uses`"
                )));
            }
            if peer_id == &self.id {
                return Err(ManifestError::Invalid(format!(
                    "extension {:?} cannot list itself in `uses`",
                    self.id
                )));
            }
            if !seen_uses.insert(peer_id.as_str()) {
                return Err(ManifestError::Invalid(format!(
                    "duplicate peer extension id {peer_id:?} in `uses`"
                )));
            }
        }
        if self.api.exports.len() > 32 {
            return Err(ManifestError::Invalid(
                "api.exports cannot exceed 32 symbols".into(),
            ));
        }
        let mut seen_exports = HashSet::new();
        for sym in &self.api.exports {
            if !is_valid_typst_ident(sym) {
                return Err(ManifestError::Invalid(format!(
                    "invalid identifier {sym:?} in `api.exports`"
                )));
            }
            if matches!(sym.as_str(), "available" | "settings") {
                return Err(ManifestError::Invalid(format!(
                    "api.exports cannot use reserved name {sym:?}"
                )));
            }
            if !seen_exports.insert(sym.as_str()) {
                return Err(ManifestError::Invalid(format!(
                    "duplicate symbol {sym:?} in `api.exports`"
                )));
            }
        }
        if let Some(renderer) = &self.requires_renderer {
            if renderer != "png" && renderer != "svg" {
                return Err(ManifestError::Invalid(format!(
                    "requires_renderer must be \"png\" or \"svg\", got {renderer:?}"
                )));
            }
        }

        let mut seen_cmds = HashSet::new();
        for cmd in &self.commands {
            if !is_valid_slug(&cmd.id) {
                return Err(ManifestError::Invalid(format!(
                    "invalid command id {:?}",
                    cmd.id
                )));
            }
            if !seen_cmds.insert(cmd.id.as_str()) {
                return Err(ManifestError::Invalid(format!(
                    "duplicate command id {:?}",
                    cmd.id
                )));
            }
            if cmd.title.trim().is_empty() {
                return Err(ManifestError::Invalid(format!(
                    "command {:?} has empty title",
                    cmd.id
                )));
            }
            if !matches!(cmd.when.as_str(), "typst-editor" | "text-editor" | "always") {
                return Err(ManifestError::Invalid(format!(
                    "command {:?} has invalid `when` scope {:?}",
                    cmd.id, cmd.when
                )));
            }
            if !is_valid_typst_ident(&cmd.handler) {
                return Err(ManifestError::Invalid(format!(
                    "command {:?} has invalid handler identifier {:?}",
                    cmd.id, cmd.handler
                )));
            }
            if let Some(sc) = &cmd.default_shortcut {
                let trimmed = sc.trim();
                if trimmed.is_empty()
                    || trimmed.len() > 64
                    || !trimmed.bytes().all(|b| b.is_ascii_graphic() || b == b' ')
                {
                    return Err(ManifestError::Invalid(format!(
                        "command {:?} has invalid default_shortcut {:?}",
                        cmd.id, sc
                    )));
                }
            }
        }

        if self.presentation.metadata_labels.len() > 32 {
            return Err(ManifestError::Invalid(
                "presentation.metadata_labels cannot exceed 32 entries".into(),
            ));
        }
        for lbl in &self.presentation.metadata_labels {
            let trimmed = lbl.trim();
            if trimmed.is_empty() || trimmed.len() > 64 {
                return Err(ManifestError::Invalid(format!(
                    "invalid presentation metadata label {lbl:?}"
                )));
            }
        }

        for (hook_name, handler) in [
            ("on_paste", &self.hooks.on_paste),
            ("slide_plan", &self.hooks.slide_plan),
            ("transition", &self.hooks.transition),
            ("animate_element", &self.hooks.animate_element),
        ] {
            if let Some(h) = handler {
                if !is_valid_typst_ident(h) {
                    return Err(ManifestError::Invalid(format!(
                        "hook {hook_name} has invalid handler identifier {h:?}"
                    )));
                }
            }
        }
        if let Some(prio) = self.hooks.paste_priority {
            if !(-1000..=1000).contains(&prio) {
                return Err(ManifestError::Invalid(format!(
                    "hooks.paste_priority ({prio}) must be in -1000..=1000"
                )));
            }
        }

        if self.settings.len() > 32 {
            return Err(ManifestError::Invalid(
                "settings cannot exceed 32 entries".into(),
            ));
        }
        let mut seen_settings = HashSet::new();
        for setting in &self.settings {
            if !is_valid_slug(&setting.key) {
                return Err(ManifestError::Invalid(format!(
                    "invalid setting key {:?}: must be 1..48 lowercase ASCII letters, digits, '-' or '_'",
                    setting.key
                )));
            }
            if !seen_settings.insert(setting.key.as_str()) {
                return Err(ManifestError::Invalid(format!(
                    "duplicate setting key {:?}",
                    setting.key
                )));
            }
            if setting.title.trim().is_empty() {
                return Err(ManifestError::Invalid(format!(
                    "setting {:?} has empty title",
                    setting.key
                )));
            }
            if !matches!(
                setting.kind.as_str(),
                "bool" | "string" | "number" | "select"
            ) {
                return Err(ManifestError::Invalid(format!(
                    "setting {:?} has invalid type {:?} (expected \"bool\", \"string\", \"number\", or \"select\")",
                    setting.key, setting.kind
                )));
            }
            if setting.kind == "select" {
                if setting.options.is_empty() || setting.options.len() > 32 {
                    return Err(ManifestError::Invalid(format!(
                        "select setting {:?} must define 1..=32 options",
                        setting.key
                    )));
                }
                let mut seen_vals = HashSet::new();
                for opt in &setting.options {
                    if opt.value.is_empty() || opt.label.trim().is_empty() {
                        return Err(ManifestError::Invalid(format!(
                            "select setting {:?} has option with empty value or label",
                            setting.key
                        )));
                    }
                    if !seen_vals.insert(opt.value.as_str()) {
                        return Err(ManifestError::Invalid(format!(
                            "select setting {:?} has duplicate option value {:?}",
                            setting.key, opt.value
                        )));
                    }
                }
            }
            if let (Some(min), Some(max)) = (setting.min, setting.max) {
                if !min.is_finite() || !max.is_finite() || min > max {
                    return Err(ManifestError::Invalid(format!(
                        "setting {:?} has invalid min/max bounds ({min}..{max})",
                        setting.key
                    )));
                }
            }
            setting
                .validate_value(&setting.default)
                .map_err(|e| ManifestError::Invalid(format!("invalid default for {e}")))?;
        }

        Ok(())
    }
}

fn is_valid_slug(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.is_empty() || bytes.len() > 48 {
        return false;
    }
    let first = bytes[0];
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return false;
    }
    bytes.iter().all(|&b| {
        b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_'
    })
}

fn is_valid_typst_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn is_safe_rel_path(rel: &str) -> bool {
    if rel.is_empty() || rel.starts_with('/') || rel.starts_with('\\') {
        return false;
    }
    let path = Path::new(rel);
    !path.is_absolute()
        && path
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
}

#[cfg(test)]
mod tests {
    use super::ExtensionManifest;

    #[test]
    fn valid_manifest_parses_and_validates() {
        let raw = r#"
            id = "latex-math"
            name = "LaTeX Math"
            version = "0.1.0"
            permissions = ["editor.edit", "paste.transform"]

            [[commands]]
            id = "convert"
            title = "Convert LaTeX to Typst"
            handler = "on_convert"

            [hooks]
            on_paste = "on_paste"
        "#;
        let m = ExtensionManifest::parse_str(raw).expect("manifest should be valid");
        assert_eq!(m.id, "latex-math");
        assert_eq!(m.entry, "main.typ");
        assert!(m.has_permission("editor.edit"));
    }

    #[test]
    fn rejects_path_traversal_and_unknown_permissions() {
        let traversal = r#"
            id = "bad"
            name = "Bad"
            version = "0.1.0"
            entry = "../escape.typ"
        "#;
        assert!(ExtensionManifest::parse_str(traversal).is_err());

        let bad_perm = r#"
            id = "bad"
            name = "Bad"
            version = "0.1.0"
            permissions = ["shell.exec"]
        "#;
        assert!(ExtensionManifest::parse_str(bad_perm).is_err());
    }

    #[test]
    fn validates_declarative_settings_schema() {
        let raw = r#"
            id = "demo"
            name = "Demo"
            version = "0.1.0"

            [[settings]]
            key = "auto_paste"
            title = "Auto-convert on paste"
            type = "bool"
            default = true

            [[settings]]
            key = "style"
            title = "Style"
            type = "select"
            default = "slash"
            options = [
                { value = "slash", label = "Slash (a)/(b)" },
                { value = "frac", label = "Function frac(a, b)" },
            ]

            [[settings]]
            key = "duration"
            title = "Duration (ms)"
            type = "number"
            default = 350
            min = 50
            max = 3000
        "#;
        let m = ExtensionManifest::parse_str(raw).expect("settings manifest should be valid");
        assert_eq!(m.settings.len(), 3);
        let resolved = m.resolve_settings(None);
        assert_eq!(resolved.get("auto_paste").and_then(|v| v.as_bool()), Some(true));
        assert_eq!(resolved.get("style").and_then(|v| v.as_str()), Some("slash"));
        assert!(m
            .validate_setting("style", &serde_json::json!("invalid"))
            .is_err());
        assert_eq!(
            m.validate_setting("duration", &serde_json::json!(9999))
                .expect("clamped"),
            serde_json::json!(3000)
        );
    }

    #[test]
    fn validates_cross_extension_uses_and_api_exports() {
        let ok = r#"
            id = "markdown-typst"
            name = "Markdown"
            version = "0.1.0"
            uses = ["latex-math"]

            [api]
            exports = ["convert_markdown"]
        "#;
        let m = ExtensionManifest::parse_str(ok).expect("valid uses + api");
        assert_eq!(m.uses, vec!["latex-math"]);
        assert_eq!(m.api.exports, vec!["convert_markdown"]);

        // Reject self-dependency
        let self_dep = r#"
            id = "self-loop"
            name = "Loop"
            version = "0.1.0"
            uses = ["self-loop"]
        "#;
        assert!(ExtensionManifest::parse_str(self_dep).is_err());

        // Reject reserved export name
        let reserved = r#"
            id = "bad-api"
            name = "Bad"
            version = "0.1.0"

            [api]
            exports = ["available"]
        "#;
        assert!(ExtensionManifest::parse_str(reserved).is_err());
    }
}
