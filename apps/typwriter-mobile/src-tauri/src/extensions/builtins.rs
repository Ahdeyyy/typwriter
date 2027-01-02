//! Built-in document extensions written in genuine Typst scripting.
//!
//! Mobile ships document-authoring extensions (`latex-math`, `markdown-typst`),
//! omitting desktop-only presentation extensions (`powertyp`).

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
paste_priority = 40

[api]
exports = ["convert_latex", "convert_typst_to_latex", "convert_latex_with_settings"]
"#;

const LATEX_MATH_TYP: &str = include_str!("builtin_scripts/latex_math.typ");

const MARKDOWN_TYPST_TOML: &str = r##"
id = "markdown-typst"
name = "Markdown -> Typst"
version = "0.1.0"
api_version = 1
description = "Convert Markdown text (headings, emphasis, lists, links, images, code blocks, blockquotes, tables, footnotes) to idiomatic Typst syntax via commands or automatic context-aware paste transform. Converts embedded LaTeX math automatically when LaTeX Math <-> Typst is enabled."
author = "Typwriter"
entry = "main.typ"
permissions = ["editor.edit", "paste.transform"]
uses = ["latex-math"]

[[settings]]
key = "auto_paste"
title = "Auto-convert pasted Markdown"
description = "Automatically transform Markdown when pasting into Typst prose."
type = "bool"
default = true

[[settings]]
key = "convert_math"
title = "Convert embedded LaTeX math"
description = "When LaTeX Math <-> Typst is enabled, convert LaTeX equations inside Markdown to Typst math."
type = "bool"
default = true

[[settings]]
key = "heading_offset"
title = "Heading level offset"
description = "Shift Markdown heading levels down (e.g. 1 turns # into ==)."
type = "number"
default = 0
min = 0
max = 5
step = 1

[[settings]]
key = "image_style"
title = "Image syntax"
description = "Output bare `#image(...)` calls or wrap captioned images in `#figure(...)`."
type = "select"
default = "image"
options = [
  { value = "image", label = "#image(...)" },
  { value = "figure", label = "#figure(image(...), caption: [...])" },
]

[[commands]]
id = "convert-selection"
title = "Convert Markdown to Typst"
description = "Transform the selected Markdown text into idiomatic Typst syntax."
keywords = ["markdown", "md", "convert", "typst", "paste", "format"]
default_shortcut = "Mod-Shift-m"
when = "typst-editor"
handler = "on_convert"

[[commands]]
id = "convert-document"
title = "Convert entire document from Markdown to Typst"
description = "Transform the entire active document from Markdown into Typst syntax."
keywords = ["markdown", "md", "convert", "document", "all", "typst"]
when = "typst-editor"
handler = "on_convert_document"

[hooks]
on_paste = "on_paste"
paste_priority = 20

[api]
exports = ["convert_markdown"]
"##;

const MARKDOWN_TYPST_TYP: &str = include_str!("builtin_scripts/markdown_typst.typ");

/// Return `(manifest_toml, entry_filename, entry_source)` for a built-in extension.
pub fn builtin_raw_source(id: &str) -> Option<(&'static str, &'static str, &'static str)> {
    match id {
        "latex-math" => Some((LATEX_MATH_TOML.trim(), "main.typ", LATEX_MATH_TYP)),
        "markdown-typst" => Some((MARKDOWN_TYPST_TOML.trim(), "main.typ", MARKDOWN_TYPST_TYP)),
        _ => None,
    }
}

pub fn builtin_extensions() -> Vec<BuiltinExtension> {
    let mut out = Vec::new();
    for (toml_src, typ_src) in [
        (LATEX_MATH_TOML, LATEX_MATH_TYP),
        (MARKDOWN_TYPST_TOML, MARKDOWN_TYPST_TYP),
    ] {
        let manifest = ExtensionManifest::parse_str(toml_src)
            .expect("built-in extension manifest must be valid");
        let mut files = HashMap::new();
        files.insert(manifest.entry.clone(), typ_src.to_string());
        out.push(BuiltinExtension {
            manifest,
            source: ExtensionSource::from_strings(files),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::builtin_extensions;
    use crate::extensions::effects::validate_editor_effect;
    use crate::extensions::runtime::{invoke_typst_function, invoke_typst_function_with_peers};
    use crate::extensions::world::PeerExtension;
    use serde_json::json;
    use std::collections::HashMap;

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

    #[test]
    fn builtin_markdown_typst_converts_and_pastes() {
        let exts = builtin_extensions();
        let ext = exts
            .iter()
            .find(|e| e.manifest.id == "markdown-typst")
            .expect("markdown-typst builtin exists");
        let latex = exts
            .iter()
            .find(|e| e.manifest.id == "latex-math")
            .expect("latex-math builtin exists");

        let peers_on = vec![PeerExtension {
            id: latex.manifest.id.clone(),
            available: true,
            entry: latex.manifest.entry.clone(),
            exports: latex.manifest.api.exports.clone(),
            settings: HashMap::new(),
            source: Some(latex.source.clone()),
            fingerprint: 1,
        }];

        let md = "## Hello\n\nSome **bold** and *italic* text with [Typst](https://typst.app) and $\\alpha + \\beta$.";
        let raw = invoke_typst_function_with_peers(
            ext.source.clone(),
            ext.manifest.entry.clone(),
            "on_convert".into(),
            vec![json!({
                "selection": { "from": 0, "to": md.len(), "text": md }
            })],
            peers_on.clone(),
            2_000,
        )
        .expect("on_convert runs");

        let eff = validate_editor_effect(&raw).expect("valid effect");
        assert!(eff.handled);
        assert_eq!(
            eff.edits[0].insert,
            "== Hello\n\nSome *bold* and _italic_ text with #link(\"https://typst.app\")[Typst] and $alpha + beta$."
        );

        let paste_raw = invoke_typst_function_with_peers(
            ext.source.clone(),
            ext.manifest.entry.clone(),
            "on_paste".into(),
            vec![json!({
                "paste_text": md,
                "cursor_context": "prose",
                "selection": { "from": 0, "to": 0, "text": "" }
            })],
            vec![PeerExtension::unavailable("latex-math")],
            2_000,
        )
        .expect("on_paste runs");
        let paste_eff = validate_editor_effect(&paste_raw).expect("valid paste effect");
        assert!(paste_eff.handled);
        assert_eq!(
            paste_eff.edits[0].insert,
            "== Hello\n\nSome *bold* and _italic_ text with #link(\"https://typst.app\")[Typst] and $\\alpha + \\beta$."
        );
    }
}
