//! Built-in document extensions written in genuine Typst scripting.
//!
//! Mobile ships document-authoring extensions (`latex-math`), omitting
//! desktop-only presentation extensions (`powertyp`).

use std::collections::HashMap;

use super::manifest::ExtensionManifest;
use super::world::ExtensionSource;

pub struct BuiltinExtension {
    pub manifest: ExtensionManifest,
    pub source: ExtensionSource,
}

const LATEX_MATH_TOML: &str = r#"
id = "latex-math"
name = "LaTeX Math <-> Typst"
version = "0.3.0"
api_version = 1
description = "Convert LaTeX math to idiomatic Typst syntax (and Typst math back to LaTeX) via commands or automatic context-aware paste transform."
author = "Typwriter"
entry = "main.typ"
permissions = ["editor.edit", "paste.transform"]

[[settings]]
key = "auto_paste"
title = "Auto-convert pasted LaTeX"
description = "Automatically transform LaTeX math when pasting into Typst prose or equations."
type = "bool"
default = true

[[settings]]
key = "fraction_style"
title = "Fraction syntax"
description = "Output slash fractions `(a)/(b)` or explicit `frac(a, b)` calls."
type = "select"
default = "slash"
options = [
  { value = "slash", label = "Slash (a)/(b)" },
  { value = "frac", label = "Function frac(a, b)" },
]

[[settings]]
key = "differential_style"
title = "Differential operator"
description = "Format `dx` as upright `dif x` or italic `d x`."
type = "select"
default = "dif"
options = [
  { value = "dif", label = "dif x" },
  { value = "d", label = "d x" },
]

[[commands]]
id = "convert-selection"
title = "Convert LaTeX math to Typst"
description = "Transform the selected LaTeX expression (or enclosing equation at cursor) into Typst math syntax."
keywords = ["latex", "tex", "math", "equation", "convert", "typst"]
default_shortcut = "Mod-Shift-l"
when = "typst-editor"
handler = "on_convert"

[[commands]]
id = "convert-to-latex"
title = "Convert Typst math to LaTeX"
description = "Transform the selected Typst math expression (or enclosing equation at cursor) into LaTeX syntax."
keywords = ["latex", "tex", "math", "equation", "convert", "export"]
when = "typst-editor"
handler = "on_convert_to_latex"

[hooks]
on_paste = "on_paste"
"#;

const LATEX_MATH_TYP: &str = include_str!("builtin_scripts/latex_math.typ");

/// Return `(manifest_toml, entry_filename, entry_source)` for a built-in extension.
pub fn builtin_raw_source(id: &str) -> Option<(&'static str, &'static str, &'static str)> {
    match id {
        "latex-math" => Some((LATEX_MATH_TOML.trim(), "main.typ", LATEX_MATH_TYP)),
        _ => None,
    }
}

pub fn builtin_extensions() -> Vec<BuiltinExtension> {
    let manifest = ExtensionManifest::parse_str(LATEX_MATH_TOML)
        .expect("built-in extension manifest must be valid");
    let mut files = HashMap::new();
    files.insert(manifest.entry.clone(), LATEX_MATH_TYP.to_string());
    vec![BuiltinExtension {
        manifest,
        source: ExtensionSource::from_strings(files),
    }]
}

#[cfg(test)]
mod tests {
    use super::builtin_extensions;
    use crate::extensions::effects::validate_editor_effect;
    use crate::extensions::runtime::invoke_typst_function;
    use serde_json::json;

    #[test]
    fn builtin_latex_math_converts_and_pastes() {
        let ext = builtin_extensions()
            .into_iter()
            .find(|e| e.manifest.id == "latex-math")
            .expect("latex-math builtin exists");

        let raw = invoke_typst_function(
            ext.source.clone(),
            ext.manifest.entry.clone(),
            "on_convert".into(),
            vec![json!({
                "selection": {
                    "from": 0,
                    "to": 40,
                    "text": "$$\\int_0^\\infty \\frac{\\alpha}{x^2 + 1} dx$$"
                }
            })],
            2_000,
        )
        .expect("on_convert runs");

        let eff = validate_editor_effect(&raw).expect("valid effect");
        assert!(eff.handled);
        assert_eq!(eff.edits.len(), 1);
        let out = &eff.edits[0].insert;
        assert!(out.starts_with("$ ") && out.ends_with(" $"), "got: {out}");
        assert!(out.contains("integral_0^infinity"), "got: {out}");

        let paste_raw = invoke_typst_function(
            ext.source,
            ext.manifest.entry,
            "on_paste".into(),
            vec![json!({
                "paste_text": r"\frac{1}{2}",
                "cursor_context": "prose",
                "selection": { "from": 0, "to": 0, "text": "" }
            })],
            2_000,
        )
        .expect("on_paste runs");
        let paste_eff = validate_editor_effect(&paste_raw).expect("valid paste effect");
        assert!(paste_eff.handled);
        assert_eq!(paste_eff.edits[0].insert, "$(1)/(2)$");
    }
}
