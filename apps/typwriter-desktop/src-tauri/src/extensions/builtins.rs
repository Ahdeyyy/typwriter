//! Built-in starter extensions written in genuine Typst scripting.
//!
//! Shipping these flagship extensions inside the app serves two purposes:
//! 1. Users get **LaTeX Math <-> Typst**, **Markdown -> Typst**, and
//!    **PowerTyp** immediately with zero setup.
//! 2. All built-in extensions exercise the exact same `ExtensionWorld` +
//!    `typst_eval` + validation pipeline that user and workspace extensions run
//!    through.
//!
//! A user can override any built-in by placing an extension with the same `id`
//! in `<app_data_dir>/extensions/<id>/` (or clicking "Fork" in Settings).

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

const POWERTYP_TOML: &str = r#"
id = "powertyp"
name = "PowerTyp"
version = "0.3.0"
api_version = 1
description = "PowerPoint-style slide transitions, auto-stepped SVG element builds (#reveal, #emphasis, #exit), Magic Move (#morph), and speaker notes driven by standard Typst metadata."
author = "Typwriter"
entry = "main.typ"
permissions = ["presentation.animate", "preview.svg", "editor.edit"]
requires_renderer = "svg"

[[settings]]
key = "default_transition"
title = "Default slide transition"
description = "Applied to every slide unless overridden by #deck-defaults or #slide-transition."
type = "select"
default = "none"
options = [
  { value = "none", label = "None" },
  { value = "fade", label = "Fade" },
  { value = "push-left", label = "Push Left" },
  { value = "push-right", label = "Push Right" },
  { value = "slide-up", label = "Slide Up" },
  { value = "zoom", label = "Zoom" },
  { value = "wipe", label = "Wipe" },
]

[[settings]]
key = "default_duration_ms"
title = "Default transition duration (ms)"
description = "Fallback duration in milliseconds when not specified on a slide."
type = "number"
default = 380
min = 50
max = 3000
step = 20

[[settings]]
key = "default_effect"
title = "Default reveal animation"
description = "Fallback animation preset for #reveal[...] when `effect` is omitted."
type = "select"
default = "fade-up"
options = [
  { value = "fade-up", label = "Fade Up" },
  { value = "fade-in", label = "Fade In" },
  { value = "fade-down", label = "Fade Down" },
  { value = "slide-left", label = "Slide Left" },
  { value = "slide-right", label = "Slide Right" },
  { value = "zoom-in", label = "Zoom In" },
  { value = "pop", label = "Pop" },
]

[[commands]]
id = "insert-starter"
title = "PowerTyp: Insert animated starter deck"
description = "Insert PowerTyp helper functions and a two-slide animated starter deck into the active Typst file."
keywords = ["powertyp", "slides", "presentation", "transition", "animation", "speaker note", "magic move"]
when = "typst-editor"
handler = "on_insert_starter"

[[commands]]
id = "insert-helpers"
title = "PowerTyp: Insert helper functions"
description = "Insert only the compact PowerTyp #reveal, #morph, #slide-transition, and #speaker-note helpers (keeps your existing page setup)."
keywords = ["powertyp", "slides", "helpers", "touying", "polylux", "reveal", "morph"]
when = "typst-editor"
handler = "on_insert_helpers"

[[commands]]
id = "wrap-reveal"
title = "PowerTyp: Wrap selection in #reveal[...]"
description = "Wrap the selected content in an auto-stepped #reveal[...] animation."
keywords = ["powertyp", "animate", "reveal", "build", "step"]
when = "typst-editor"
handler = "on_wrap_reveal"

[[commands]]
id = "wrap-morph"
title = "PowerTyp: Wrap selection in #morph(...)"
description = "Wrap the selected content in a Magic Move #morph(...) container."
keywords = ["powertyp", "morph", "magic move", "transition"]
when = "typst-editor"
handler = "on_wrap_morph"

[[commands]]
id = "insert-transition"
title = "PowerTyp: Insert #slide-transition(...)"
description = "Insert a #slide-transition(...) directive at the cursor."
keywords = ["powertyp", "transition", "slide", "fade", "push"]
when = "typst-editor"
handler = "on_insert_transition"

[[commands]]
id = "insert-note"
title = "PowerTyp: Insert #speaker-note[...]"
description = "Wrap selection or insert a #speaker-note[...] block for the presenter view."
keywords = ["powertyp", "speaker", "notes", "presenter"]
when = "typst-editor"
handler = "on_insert_note"

[hooks]
slide_plan = "slide_plan"
transition = "transition"
animate_element = "animate_element"

[presentation]
metadata_labels = ["powertyp", "tw-present", "pdfpc"]
"#;

const POWERTYP_TYP: &str = include_str!("builtin_scripts/powertyp.typ");

/// Return `(manifest_toml, entry_filename, entry_source)` for a built-in extension.
pub fn builtin_raw_source(id: &str) -> Option<(&'static str, &'static str, &'static str)> {
    match id {
        "latex-math" => Some((LATEX_MATH_TOML.trim(), "main.typ", LATEX_MATH_TYP)),
        "markdown-typst" => Some((MARKDOWN_TYPST_TOML.trim(), "main.typ", MARKDOWN_TYPST_TYP)),
        "powertyp" => Some((POWERTYP_TOML.trim(), "main.typ", POWERTYP_TYP)),
        _ => None,
    }
}

pub fn builtin_extensions() -> Vec<BuiltinExtension> {
    let mut out = Vec::new();
    for (toml_src, typ_src) in [
        (LATEX_MATH_TOML, LATEX_MATH_TYP),
        (MARKDOWN_TYPST_TOML, MARKDOWN_TYPST_TYP),
        (POWERTYP_TOML, POWERTYP_TYP),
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
    use crate::extensions::effects::{
        validate_editor_effect, validate_element_animations, validate_presentation_plan,
        validate_transition_spec,
    };
    use crate::extensions::runtime::{invoke_typst_function, invoke_typst_function_with_peers};
    use crate::extensions::world::PeerExtension;
    use serde_json::json;
    use std::collections::HashMap;
    use std::sync::LazyLock;
    use typst::diag::{FileError, FileResult};
    use typst::foundations::{Bytes, Datetime, Duration};
    use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
    use typst::text::{Font, FontBook};
    use typst::utils::LazyHash;
    use typst::{Library, LibraryExt, World};
    use typst_kit::fonts::{self, FontStore};
    use typst_layout::PagedDocument;

    static EMBEDDED_FONTS: LazyLock<FontStore> = LazyLock::new(|| {
        let mut store = FontStore::new();
        store.extend(fonts::embedded());
        store
    });
    static TEST_LIBRARY: LazyLock<LazyHash<Library>> =
        LazyLock::new(|| LazyHash::new(Library::builder().build()));

    struct TestCompileWorld {
        main_id: FileId,
        source: Source,
    }
    impl World for TestCompileWorld {
        fn library(&self) -> &LazyHash<Library> {
            &TEST_LIBRARY
        }
        fn book(&self) -> &LazyHash<FontBook> {
            EMBEDDED_FONTS.book()
        }
        fn main(&self) -> FileId {
            self.main_id
        }
        fn source(&self, id: FileId) -> FileResult<Source> {
            if id == self.main_id {
                Ok(self.source.clone())
            } else {
                Err(FileError::NotFound(id.vpath().get_without_slash().into()))
            }
        }
        fn file(&self, id: FileId) -> FileResult<Bytes> {
            Err(FileError::NotFound(id.vpath().get_without_slash().into()))
        }
        fn font(&self, index: usize) -> Option<Font> {
            EMBEDDED_FONTS.font(index)
        }
        fn today(&self, _: Option<Duration>) -> Option<Datetime> {
            None
        }
    }

    fn compile_typst_check(source_code: &str) -> Result<PagedDocument, String> {
        let main_id = RootedPath::new(
            VirtualRoot::Project,
            VirtualPath::new("main.typ").expect("valid vpath"),
        )
        .intern();
        let compiled = typst::compile::<PagedDocument>(&TestCompileWorld {
            main_id,
            source: Source::new(main_id, format!("{source_code}\n")),
        });
        compiled.output.map_err(|e| format!("{e:?}"))
    }

    #[test]
    fn builtin_latex_math_converts_fractions_integrals_and_matrices() {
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
        assert!(out.contains("(alpha)/(x^2 + 1)"), "got: {out}");
        assert!(out.contains("dif x"), "got: {out}");
    }

    #[test]
    fn all_latex_symbols_compile_cleanly_in_typst() {
        let ext = builtin_extensions()
            .into_iter()
            .find(|e| e.manifest.id == "latex-math")
            .expect("latex-math builtin exists");

        // Extract every key from `_LATEX_SYMBOLS` by calling a small helper or
        // scanning the table directly and compiling every mapped Typst token!
        let mut bad: Vec<(String, String, String)> = Vec::new();
        for line in super::LATEX_MATH_TYP.lines() {
            let trimmed = line.trim();
            if !trimmed.starts_with("\"\\\\") {
                continue;
            }
            let Some((k_part, v_part)) = trimmed.split_once("\": \"") else {
                continue;
            };
            let cmd = k_part.trim_start_matches('"').replace("\\\\", "\\");
            let val = v_part
                .trim_end_matches(',')
                .trim_end_matches('"')
                .replace("\\\"", "\"")
                .replace("\\\\", "\\");
            if val.is_empty() || val == "\\" || val == ":" {
                continue;
            }
            // Compile `$ <val> $` (or `$ lr(<val> x) $` for `mid(|)`)
            let snippet = if val.starts_with("mid(") {
                format!("$ lr((x {val} y)) $")
            } else {
                format!("$ {val} $")
            };
            if let Err(err) = compile_typst_check(&snippet) {
                bad.push((cmd, val, err));
            }
        }
        assert!(
            bad.is_empty(),
            "Invalid Typst 0.15 symbols in _LATEX_SYMBOLS ({}):\n{}",
            bad.len(),
            bad.iter()
                .map(|(k, v, e)| format!("  {k} -> {v}: {e}"))
                .collect::<Vec<_>>()
                .join("\n")
        );
        let _ = ext;
    }

    #[test]
    fn builtin_latex_math_comprehensive_edge_cases_compile_in_typst() {
        let ext = builtin_extensions()
            .into_iter()
            .find(|e| e.manifest.id == "latex-math")
            .expect("latex-math builtin exists");

        let cases: &[(&str, &str)] = &[
            // Prefix collisions that previously broke conversion (`\rightarrow` before `\right`, `\dots` before `\dot`, `\textbf` before `\text`)
            (
                r"$$\lim_{x \rightarrow 0} \left( \frac{\sin x}{x} \right) = 1$$",
                "lr(",
            ),
            (
                r"$$a_1, \dots, \dot{x} + \ddot{y}$$",
                "dot(x)",
            ),
            (
                r#"$$\textbf{Note:} \; \text{hello "world"}$$"#,
                r#"bold("Note:")"#,
            ),
            // Implicit multi-letter multiplication (fundamental LaTeX vs Typst divergence)
            (
                r"$$E = mc^2, \; y = mx + b, \; ax^2 + bx + c = 0, \; x_{ij} = 2ab$$",
                "m c^2",
            ),
            // Correct `\Leftarrow` (`arrow.l.double`, NOT `<=`), escaped braces `\{ \}`, `\mid`, `\colon`
            (
                r"$$A \Leftarrow B, \; f \colon X \to Y, \; S = \{ x \in \mathbb{R} \mid x > 0 \}$$",
                "arrow.l.double",
            ),
            (
                r"$$P = \left\{ x \in \mathbb{E} \middle| x \leqslant 1 \right\}$$",
                "bb(E)",
            ),
            // `\mathbb` shorthands vs `bb(...)`
            (
                r"$$\mathbb{E}[X] + \mathbb{P}(A) + \mathbb{F}_p + \mathbb{R}^n + \mathbb{Z} + \mathbb{C}$$",
                "bb(P)",
            ),
            // Multi-letter `\mathrm` / `\mathbf` / `\bm` quoting
            (
                r"$$F_{\mathrm{eff}} = \mathbf{const} + \bm{\theta} + \mathsf{T} + \mathtt{id}$$",
                r#"upright("eff")"#,
            ),
            // Bare `{...}` grouping, TeX infix `\over` / `\choose`, old switches, dummy base `{}`
            (
                r"$${n \choose k} = {a + b \over c + d} + {\bf v} + {}^n C_r$$",
                "binom(n, k)",
            ),
            // Backslash space `\ ` must become `space`, NOT a Typst line break
            (
                r"$$a \ b + \text{if}\ x > 0$$",
                "space",
            ),
            // Accents, overbrace/underbrace, overset/underset, cancel, boxed, operatorname*, limits, substack
            (
                r"$$\overbrace{a + b}^{n} + \underbrace{c + d}_{k} + \overset{\text{def}}{=} + \cancel{x} + \boxed{42}$$",
                "overbrace(a + b, n)",
            ),
            (
                r"$$\operatorname*{arg\,max}_{x \in \mathcal{X}} \sum\limits_{\substack{i=1 \\ i \neq j}}^n x_i$$",
                "limits: #true",
            ),
            // Sizing macros (`\bigl`, `\bigr`, `\Bigm`, `\Bigg`), `\not=`, `\not\in`, `\pmod`
            (
                r"$$\bigl( a + b \bigr) \Bigm| x \not\in S \pmod{p}$$",
                "(mod p)",
            ),
            // Matrices: bare, Vmatrix, angle fusion, asymmetric fusion, starred `[r]`, augmented array, `\\[6pt]`
            (
                r"$$\begin{matrix} a & b \\[4pt] c & d \end{matrix}$$",
                "mat(delim: #none, a, b; c, d)",
            ),
            (
                r"$$\begin{Vmatrix} 1 & 0 \\ 0 & 1 \end{Vmatrix}$$",
                "mat(delim: bar.v.double, 1, 0; 0, 1)",
            ),
            (
                r"$$\left\langle \begin{matrix} a & b \\ c & d \end{matrix} \right\rangle$$",
                "mat(delim: chevron.l, a, b; c, d)",
            ),
            (
                r"$$\left\langle \begin{matrix} a & b \\ c & d \end{matrix} \right.$$",
                "mat(delim: #(sym.chevron.l, none), a, b; c, d)",
            ),
            (
                r"$$\left\{ \begin{array}{ll} x & y \\ z & w \end{array} \right.$$",
                r#"mat(delim: #("{", none), x, y; z, w)"#,
            ),
            (
                r"$$\begin{bmatrix*}[r] -1 & 2 \\ 3 & -4 \end{bmatrix*}$$",
                r#"mat(delim: "[", -1, 2; 3, -4)"#,
            ),
            (
                r"$$\left(\begin{array}{cc|c} 1 & 2 & 3 \\ 4 & 5 & 6 \end{array}\right)$$",
                "augment: #2",
            ),
            // Bra-ket & evaluation bar
            (
                r"$$\left\langle \psi \middle| \hat{H} \middle| \phi \right\rangle$$",
                "lr(chevron.l psi mid(|) hat(H) mid(|) phi.alt chevron.r)",
            ),
            (
                r"$$\left. \frac{df}{dx} \right|_{x=0} + \frac{dy}{dt}$$",
                "dif x",
            ),
            // Cases, rcases, align with comments & `\nonumber` / `\label`
            (
                r"$$f(x) = \begin{cases} x^2 & \text{if } x \ge 0 \\ -x & \text{otherwise} \end{cases}$$",
                "cases(",
            ),
            (
                "\\begin{align*}\na &= b + c \\nonumber % comment\n\\\\\nd &= e \\otimes f \\oplus g \\label{eq:one}\n\\end{align*}",
                "times.o",
            ),
            // Differentials, roots, arrows, dots, extended symbols
            (
                r"$$\int_0^\infty \sqrt[3]{\frac{x^2 + 1}{n}} dr + \cdots + \ell \hbar \xrightarrow{f} \alpha \in \mathbb{R}$$",
                "dif r",
            ),
            // Mixed prose + multiple equations (ChatGPT / paper copy-paste)
            (
                r"The Gaussian integral is $\int_{-\infty}^\infty e^{-x^2} dx = \sqrt{\pi}$ for all $x \in \mathbb{R}$, and $$a^2 + b^2 = c^2$$ plus $$E = mc^2$$.",
                "The Gaussian integral is $",
            ),
        ];

        for &(latex, expected_substr) in cases {
            let raw = invoke_typst_function(
                ext.source.clone(),
                ext.manifest.entry.clone(),
                "on_convert".into(),
                vec![json!({
                    "selection": { "from": 0, "to": latex.len(), "text": latex }
                })],
                2_000,
            )
            .unwrap_or_else(|e| panic!("on_convert failed for {latex}: {e}"));

            let eff = validate_editor_effect(&raw).expect("valid effect");
            assert_eq!(eff.edits.len(), 1, "expected edit for {latex}");
            let typst_code = &eff.edits[0].insert;
            assert!(
                typst_code.contains(expected_substr),
                "for {latex}\n  expected substring: {expected_substr}\n  got: {typst_code}"
            );

            if let Err(err) = compile_typst_check(typst_code) {
                panic!(
                    "converted Typst failed to compile!\n  LaTeX: {latex}\n  Typst: {typst_code}\n  Errors: {err}"
                );
            }
        }
    }

    #[test]
    fn builtin_latex_math_context_aware_paste_and_reverse_conversion() {
        let ext = builtin_extensions()
            .into_iter()
            .find(|e| e.manifest.id == "latex-math")
            .expect("latex-math builtin exists");

        // 1. Pasting `$\alpha + \beta$` while ALREADY inside Typst math mode strips outer `$`
        let inside_math = invoke_typst_function(
            ext.source.clone(),
            ext.manifest.entry.clone(),
            "on_paste".into(),
            vec![json!({
                "paste_text": r"$\alpha + \beta$",
                "cursor_context": "math-inline",
                "selection": { "from": 2, "to": 2, "text": "" }
            })],
            2_000,
        )
        .expect("on_paste inside math");
        let eff_in = validate_editor_effect(&inside_math).expect("valid");
        assert!(eff_in.handled);
        assert_eq!(eff_in.edits[0].insert, "alpha + beta");

        // 2. Pasting bare `\frac{1}{2}` into prose auto-wraps in `$...$`
        let in_prose = invoke_typst_function(
            ext.source.clone(),
            ext.manifest.entry.clone(),
            "on_paste".into(),
            vec![json!({
                "paste_text": r"\frac{1}{2}",
                "cursor_context": "prose",
                "selection": { "from": 0, "to": 0, "text": "" }
            })],
            2_000,
        )
        .expect("on_paste in prose");
        let eff_prose = validate_editor_effect(&in_prose).expect("valid");
        assert!(eff_prose.handled);
        assert_eq!(eff_prose.edits[0].insert, "$(1)/(2)$");

        // 3. Pasting LaTeX inside a raw block, comment, or string literal is untouched
        for ctx_kind in ["raw", "comment", "string"] {
            let skipped = invoke_typst_function(
                ext.source.clone(),
                ext.manifest.entry.clone(),
                "on_paste".into(),
                vec![json!({
                    "paste_text": r"$$\frac{1}{2}$$",
                    "cursor_context": ctx_kind,
                    "selection": { "from": 0, "to": 0, "text": "" }
                })],
                2_000,
            )
            .expect("on_paste in raw/comment/string");
            let eff_skip = validate_editor_effect(&skipped).expect("valid");
            assert!(!eff_skip.handled, "should ignore paste in {ctx_kind}");
        }

        // 3b. Respects `auto_paste = false`, `fraction_style = "frac"`, `differential_style = "d"`,
        //     and detects math after an earlier non-math macro like `\ref{eq1}`.
        let disabled = invoke_typst_function(
            ext.source.clone(),
            ext.manifest.entry.clone(),
            "on_paste".into(),
            vec![json!({
                "paste_text": r"$$\frac{1}{2}$$",
                "cursor_context": "prose",
                "settings": { "auto_paste": false },
                "selection": { "from": 0, "to": 0, "text": "" }
            })],
            2_000,
        )
        .expect("on_paste disabled");
        assert!(!validate_editor_effect(&disabled).expect("valid").handled);

        let styled = invoke_typst_function(
            ext.source.clone(),
            ext.manifest.entry.clone(),
            "on_paste".into(),
            vec![json!({
                "paste_text": r"See \ref{eq1}: $\frac{1}{2} dx$",
                "cursor_context": "prose",
                "settings": { "auto_paste": true, "fraction_style": "frac", "differential_style": "d" },
                "selection": { "from": 0, "to": 0, "text": "" }
            })],
            2_000,
        )
        .expect("on_paste styled");
        let eff_styled = validate_editor_effect(&styled).expect("valid");
        assert!(eff_styled.handled);
        assert!(eff_styled.edits[0].insert.contains("frac(1, 2) d x"), "got: {}", eff_styled.edits[0].insert);

        // 3c. Smart empty-selection conversion expands to enclosing `$...$` equation
        let doc = "Intro — $$\\frac{a}{b}$$ outro";
        let cursor = doc.find("\\frac").expect("find frac");
        let empty_sel = invoke_typst_function(
            ext.source.clone(),
            ext.manifest.entry.clone(),
            "on_convert".into(),
            vec![json!({
                "text": doc,
                "cursor_context": "math-block",
                "selection": { "from": cursor, "to": cursor, "text": "" }
            })],
            2_000,
        )
        .expect("on_convert empty selection");
        let eff_auto = validate_editor_effect(&empty_sel).expect("valid");
        assert_eq!(eff_auto.edits.len(), 1);
        assert_eq!(eff_auto.edits[0].insert, "$ (a)/(b) $");

        // 4. Reverse direction: Typst -> LaTeX
        let rev = invoke_typst_function(
            ext.source,
            ext.manifest.entry,
            "on_convert_to_latex".into(),
            vec![json!({
                "selection": {
                    "from": 0,
                    "to": 50,
                    "text": "$ integral_0^infinity (alpha)/(x^2 + 1) dif x in RR $"
                }
            })],
            2_000,
        )
        .expect("on_convert_to_latex runs");
        let eff_rev = validate_editor_effect(&rev).expect("valid");
        assert!(eff_rev.handled);
        let latex_out = &eff_rev.edits[0].insert;
        assert!(latex_out.starts_with("$$") && latex_out.ends_with("$$"), "got: {latex_out}");
        assert!(latex_out.contains(r"\int_0^{\infty}"), "got: {latex_out}");
        assert!(latex_out.contains(r"\frac{\alpha}{x^2 + 1}"), "got: {latex_out}");
        assert!(latex_out.contains("dx"), "got: {latex_out}");
        assert!(latex_out.contains(r"\mathbb{R}"), "got: {latex_out}");
    }

    #[test]
    fn builtin_latex_math_ignores_ordinary_and_currency_paste() {
        let ext = builtin_extensions()
            .into_iter()
            .find(|e| e.manifest.id == "latex-math")
            .expect("latex-math builtin exists");

        for sample in [
            "Hello world, just normal prose.",
            "The ticket costs $5 to $10 per person.",
            "$$$",
        ] {
            let raw = invoke_typst_function(
                ext.source.clone(),
                ext.manifest.entry.clone(),
                "on_paste".into(),
                vec![json!({
                    "paste_text": sample,
                    "cursor_context": "prose",
                    "selection": { "from": 0, "to": 0, "text": "" }
                })],
                2_000,
            )
            .expect("on_paste runs");

            let eff = validate_editor_effect(&raw).expect("valid effect");
            assert!(!eff.handled, "should not transform {sample:?}");
            assert!(eff.edits.is_empty());
        }
    }

    #[test]
    fn builtin_powertyp_plans_transitions_reversals_overlays_and_malformed_metadata() {
        let ext = builtin_extensions()
            .into_iter()
            .find(|e| e.manifest.id == "powertyp")
            .expect("powertyp builtin exists");

        let deck = json!({
            "total_pages": 3,
            "slides": [
                {
                    "page": 0,
                    "width_pt": 720.0,
                    "height_pt": 405.0,
                    "headings": ["Intro"],
                    "labels": ["tw-morph-title", "bullet-1"],
                    "metadata": [
                        { "page": 0, "label": "tw-present", "x_pt": 0.0, "y_pt": 0.0, "value": { "kind": "note", "text": "Open strong." } },
                        { "page": 0, "label": "tw-present", "x_pt": 0.0, "y_pt": 0.0, "value": { "kind": "anim", "target": "bullet-1", "effect": "fade-up", "step": 1 } },
                        // Malformed metadata & missing label should never crash or create phantom steps (and emits a helpful warning!)
                        { "page": 0, "label": "tw-present", "x_pt": 0.0, "y_pt": 0.0, "value": { "kind": "anim", "target": "nonexistent", "step": "bad" } },
                        { "page": 0, "label": "pdfpc", "x_pt": 0.0, "y_pt": 0.0, "value": { "t": "Idx", "v": 0 } },
                        { "page": 0, "label": "pdfpc", "x_pt": 0.0, "y_pt": 0.0, "value": { "t": "Overlay", "v": 0 } },
                        { "page": 0, "label": "pdfpc", "x_pt": 0.0, "y_pt": 0.0, "value": { "t": "LogicalSlide", "v": 1 } }
                    ]
                },
                {
                    "page": 1,
                    "width_pt": 720.0,
                    "height_pt": 405.0,
                    "headings": ["Details"],
                    "labels": ["tw-morph-title"],
                    "metadata": [
                        { "page": 1, "label": "tw-present", "x_pt": 0.0, "y_pt": 0.0, "value": { "kind": "transition", "effect": "push-left", "duration_ms": 420 } },
                        { "page": 1, "label": "pdfpc", "x_pt": 0.0, "y_pt": 0.0, "value": { "t": "Idx", "v": 1 } },
                        { "page": 1, "label": "pdfpc", "x_pt": 0.0, "y_pt": 0.0, "value": { "t": "Overlay", "v": 0 } },
                        { "page": 1, "label": "pdfpc", "x_pt": 0.0, "y_pt": 0.0, "value": { "t": "LogicalSlide", "v": 1 } }
                    ]
                },
                {
                    "page": 2,
                    "width_pt": 720.0,
                    "height_pt": 405.0,
                    "headings": ["Details (overlay 2)"],
                    "labels": ["tw-morph-title"],
                    "metadata": [
                        { "page": 2, "label": "tw-present", "x_pt": 0.0, "y_pt": 0.0, "value": { "kind": "transition", "effect": "push-left", "duration_ms": 420 } },
                        { "page": 2, "label": "pdfpc", "x_pt": 0.0, "y_pt": 0.0, "value": { "t": "Idx", "v": 2 } },
                        { "page": 2, "label": "pdfpc", "x_pt": 0.0, "y_pt": 0.0, "value": { "t": "Overlay", "v": 1 } },
                        { "page": 2, "label": "pdfpc", "x_pt": 0.0, "y_pt": 0.0, "value": { "t": "LogicalSlide", "v": 1 } },
                        { "page": 2, "label": "pdfpc", "x_pt": 0.0, "y_pt": 0.0, "value": { "t": "Note", "v": "Propagated overlay note." } }
                    ]
                }
            ]
        });

        let plan_raw = invoke_typst_function(
            ext.source.clone(),
            ext.manifest.entry.clone(),
            "slide_plan".into(),
            vec![deck.clone()],
            2_000,
        )
        .expect("slide_plan runs");
        let plan = validate_presentation_plan(&plan_raw, ext.manifest.id.clone(), true, 3)
            .expect("valid plan");
        assert!(plan.requires_svg);
        assert_eq!(plan.slides[0].notes.as_deref(), Some("Open strong."));
        assert_eq!(plan.slides[0].steps, 1);
        assert_eq!(plan.slides[0].hidden_initially, vec!["bullet-1"]);
        assert_eq!(plan.slides[0].step_targets.len(), 1);
        assert_eq!(plan.warnings.len(), 1, "missing label should produce a helpful warning");
        // Overlay note on page 2 (`Overlay: 1`) propagates back to page 1 (`Overlay: 0`)!
        assert_eq!(plan.slides[1].notes.as_deref(), Some("Propagated overlay note."));
        assert_eq!(plan.slides[2].notes.as_deref(), Some("Propagated overlay note."));

        // Forward 0 -> 1 uses slide 1's push-left
        let tr_fwd = invoke_typst_function(
            ext.source.clone(),
            ext.manifest.entry.clone(),
            "transition".into(),
            vec![json!({
                "from_slide": deck["slides"][0],
                "to_slide": deck["slides"][1],
                "direction": "next"
            })],
            2_000,
        )
        .expect("forward transition runs");
        let tr = validate_transition_spec(&tr_fwd)
            .expect("valid transition")
            .expect("some transition");
        assert!(tr.incoming.is_some());
        assert_eq!(tr.morph_labels, vec!["tw-morph-title"]);

        // Backward 1 -> 0 reverses slide 1's transition even though slide 0 has none
        let tr_back = invoke_typst_function(
            ext.source.clone(),
            ext.manifest.entry.clone(),
            "transition".into(),
            vec![json!({
                "from_slide": deck["slides"][1],
                "to_slide": deck["slides"][0],
                "direction": "prev"
            })],
            2_000,
        )
        .expect("backward transition runs");
        let tr_rev = validate_transition_spec(&tr_back)
            .expect("valid reverse transition")
            .expect("reverse transition should play");
        assert!(tr_rev.incoming.is_some());

        // Backward from a slide without an explicit transition (and default `"none"`)
        // must NOT leak the destination slide's own incoming transition.
        let slide_plain = json!({
            "page": 3,
            "width_pt": 720.0,
            "height_pt": 405.0,
            "headings": ["Plain"],
            "labels": [],
            "metadata": []
        });
        let tr_back_plain = invoke_typst_function(
            ext.source.clone(),
            ext.manifest.entry.clone(),
            "transition".into(),
            vec![json!({
                "from_slide": slide_plain,
                "to_slide": deck["slides"][1],
                "direction": "prev"
            })],
            2_000,
        )
        .expect("plain backward transition runs");
        assert!(
            validate_transition_spec(&tr_back_plain)
                .expect("valid")
                .is_none(),
            "going back from a slide with no transition should match forward default (none), not leak destination slide's incoming transition"
        );

        // Same Touying/Polylux logical `Idx: 1` (page 1 -> page 2) suppresses slide transition
        let tr_overlay = invoke_typst_function(
            ext.source.clone(),
            ext.manifest.entry.clone(),
            "transition".into(),
            vec![json!({
                "from_slide": deck["slides"][1],
                "to_slide": deck["slides"][2],
                "direction": "next"
            })],
            2_000,
        )
        .expect("overlay transition runs");
        assert!(
            validate_transition_spec(&tr_overlay)
                .expect("valid")
                .is_none(),
            "overlays within same logical slide should suppress transitions"
        );

        let anim_raw = invoke_typst_function(
            ext.source,
            ext.manifest.entry,
            "animate_element".into(),
            vec![json!({
                "slide": deck["slides"][0],
                "step": 1
            })],
            2_000,
        )
        .expect("animate_element runs");
        let anims = validate_element_animations(&anim_raw).expect("valid element animations");
        assert_eq!(anims.len(), 1);
        assert_eq!(anims[0].target, "bullet-1");
        assert_eq!(anims[0].mode, "enter");
    }

    #[test]
    fn builtin_powertyp_starter_compiles_with_auto_ids_auto_steps_and_svg_labels() {
        use crate::compiler::render_page_svg;
        use crate::extensions::deck::extract_deck_snapshot;

        let ext = builtin_extensions()
            .into_iter()
            .find(|e| e.manifest.id == "powertyp")
            .expect("powertyp builtin exists");
        let raw = invoke_typst_function(
            ext.source.clone(),
            ext.manifest.entry.clone(),
            "on_insert_starter".into(),
            vec![json!({ "selection": { "from": 0, "to": 0, "text": "" } })],
            2_000,
        )
        .expect("on_insert_starter runs");
        let eff = validate_editor_effect(&raw).expect("valid effect");
        let snippet = &eff.edits[0].insert;

        let doc = compile_typst_check(snippet).expect("starter deck compiles");
        assert_eq!(doc.pages().len(), 2);

        let deck = extract_deck_snapshot(&doc, &["powertyp".to_string(), "tw-present".to_string()]);
        assert!(
            deck.slides[0]
                .labels
                .contains(&"powertyp-morph-title".to_string()),
            "slide 0 labels: {:?}",
            deck.slides[0].labels
        );
        assert!(
            deck.slides[0].labels.contains(&"pt-1".to_string()),
            "slide 0 labels missing auto-generated `pt-1`: {:?}",
            deck.slides[0].labels
        );
        assert!(
            deck.slides[0].labels.contains(&"pt-2".to_string()),
            "slide 0 labels missing auto-generated `pt-2`: {:?}",
            deck.slides[0].labels
        );
        assert!(
            deck.slides[0].labels.contains(&"pt-3".to_string()),
            "slide 0 labels missing auto-generated `pt-3`: {:?}",
            deck.slides[0].labels
        );

        let deck_json = serde_json::to_value(&deck).expect("deck serializes");
        let plan_raw = invoke_typst_function(
            ext.source.clone(),
            ext.manifest.entry.clone(),
            "slide_plan".into(),
            vec![deck_json],
            2_000,
        )
        .expect("slide_plan runs on starter deck");
        let plan = validate_presentation_plan(&plan_raw, "powertyp".into(), true, 2)
            .expect("valid plan");
        assert!(plan.warnings.is_empty(), "unexpected warnings: {:?}", plan.warnings);
        assert!(
            plan.slides[0]
                .notes
                .as_deref()
                .is_some_and(|n| n.contains("Welcome everyone")),
            "expected flattened content note, got: {:?}",
            plan.slides[0].notes
        );
        // Slide 0 has 3 `#reveal` items: auto step 1, auto step 2, and `step: "with"` -> step 2!
        assert_eq!(plan.slides[0].steps, 2, "expected 2 total steps on slide 0");
        assert_eq!(plan.slides[0].transition_hint.as_deref(), Some("fade"));
        // Slide 1 has `#reveal(id: "hero")` (auto step 1) + `#emphasis("hero")` (auto step 2)
        assert_eq!(plan.slides[1].steps, 2, "expected 2 total steps on slide 1");
        assert_eq!(plan.slides[1].transition_hint.as_deref(), Some("push-left"));

        // Verify step 2 on slide 0 animates BOTH `pt-2` and `pt-3` (`step: "with"`)
        let step2_raw = invoke_typst_function(
            ext.source,
            ext.manifest.entry,
            "animate_element".into(),
            vec![json!({
                "slide": deck.slides[0],
                "step": 2,
                "deck_metadata": deck.slides[0].metadata
            })],
            2_000,
        )
        .expect("animate_element step 2 runs");
        let step2_anims = validate_element_animations(&step2_raw).expect("valid step 2 anims");
        assert_eq!(step2_anims.len(), 2, "step 2 should animate pt-2 and pt-3 together");

        let svg0 = render_page_svg(&doc.pages()[0]);
        assert!(
            svg0.contains(r#"data-typst-label="pt-1""#),
            "SVG missing data-typst-label=\"pt-1\""
        );
        assert!(
            svg0.contains(r#"data-typst-label="powertyp-morph-title""#),
            "SVG missing data-typst-label=\"powertyp-morph-title\""
        );
    }

    fn markdown_peers(
        latex_enabled: bool,
        latex_settings: HashMap<String, serde_json::Value>,
    ) -> Vec<PeerExtension> {
        if !latex_enabled {
            return vec![PeerExtension::unavailable("latex-math")];
        }
        let latex = builtin_extensions()
            .into_iter()
            .find(|e| e.manifest.id == "latex-math")
            .expect("latex-math builtin exists");
        vec![PeerExtension {
            id: latex.manifest.id,
            available: true,
            entry: latex.manifest.entry,
            exports: latex.manifest.api.exports,
            settings: latex_settings,
            source: Some(latex.source),
            fingerprint: 42,
        }]
    }

    #[test]
    fn builtin_markdown_typst_comprehensive_conversion_compiles_in_typst() {
        let ext = builtin_extensions()
            .into_iter()
            .find(|e| e.manifest.id == "markdown-typst")
            .expect("markdown-typst builtin exists");
        let peers_off = markdown_peers(false, HashMap::new());

        let cases: &[(&str, &str)] = &[
            // Headings (ATX + Setext) and emphasis nesting
            (
                "# Title\n\n## Subtitle ##\n\nThis has **bold**, *italic*, ***both***, __bold2__, _ital2_, ~~strike~~, and ==mark==.",
                "= Title",
            ),
            (
                "Main Heading\n============\n\nSub Heading\n-----------\n\nNested **bold with *italic* inside** and *italic with **bold** inside*.",
                "*bold with _italic_ inside*",
            ),
            // Lists (unordered *, +, -, nested, ordered with custom start, task lists)
            (
                "* Item one\n  * Nested A\n  - Nested B\n+ Item two\n- [ ] Todo item\n- [x] Done item\n\n3. Third\n4. Fourth",
                "3. Third\n+ Fourth",
            ),
            // Links (inline, balanced parens in URL, titles, autolinks, reference links)
            (
                "Visit [Rust](https://en.wikipedia.org/wiki/Rust_(programming_language) \"Wiki\") or <https://typst.app> and [Docs][d].\n\n[d]: https://typst.app/docs",
                r#"#link("https://en.wikipedia.org/wiki/Rust_(programming_language)")[Rust]"#,
            ),
            // Blockquotes, nested blockquotes, and GitHub alerts
            (
                "> Simple quote\n\n> [!NOTE]\n> Important detail\n> > Nested line",
                "#quote(block: true)[Simple quote]",
            ),
            // GFM pipe tables with alignment, inline code pipes, and formatting
            (
                "| Feature | Syntax | Status |\n| :--- | :---: | ---: |\n| Bold | `**a**` | **Yes** |\n| Pipe | `a | b` | OK |",
                "align: (left, center, right),",
            ),
            // Fenced code blocks (backticks + tildes) untouched inside
            (
                "```typst\n#let x = **not bold**\n```\n\n~~~python\nprint(\"hello\")\n~~~",
                "#let x = **not bold**",
            ),
            // Multi-backtick inline code spans (CommonMark `` `` ``` `` `` -> `#raw("```")`)
            (
                "Fenced code blocks (`` ``` `` and `~~~`, plus `` `nested` ``) compile cleanly.",
                r#"#raw("```")"#,
            ),
            // Footnotes, horizontal rules, hard line breaks, HTML tags
            (
                "Typst is fast[^1].\n\n---\n\nH<sub>2</sub>O and x<sup>2</sup> with <del>old</del> and <kbd>Ctrl+C</kbd>.\n\nLine one  \nLine two\n\n[^1]: Written in **Rust**.",
                "#footnote[Written in *Rust*.]",
            ),
            // Typst-special prose characters escaped cleanly (`#tag`, `@user`, currency `$5`, `<T>`, `//`, snake_case)
            (
                "Email user@example.com about issue #42 for $29.99 with Vec<T>, snake_case_var, and a // b.",
                r"user\@example.com",
            ),
            // Inline & display math preserved without mangling `_` / `*`
            (
                "For **all** $x_1 * x_2 = y$, we have:\n\n$$\na_1 + b_2 = c_3\n$$",
                "$x_1 * x_2 = y$",
            ),
        ];

        for &(md, expected_substr) in cases {
            let raw = invoke_typst_function_with_peers(
                ext.source.clone(),
                ext.manifest.entry.clone(),
                "on_convert".into(),
                vec![json!({
                    "selection": { "from": 0, "to": md.len(), "text": md }
                })],
                peers_off.clone(),
                2_000,
            )
            .unwrap_or_else(|e| panic!("on_convert failed for {md}: {e}"));

            let eff = validate_editor_effect(&raw).expect("valid effect");
            assert_eq!(eff.edits.len(), 1, "expected edit for {md}");
            let typst_code = &eff.edits[0].insert;
            assert!(
                typst_code.contains(expected_substr),
                "for {md}\n  expected substring: {expected_substr}\n  got: {typst_code}"
            );

            if let Err(err) = compile_typst_check(typst_code) {
                panic!(
                    "converted Markdown->Typst failed to compile!\n  Markdown: {md}\n  Typst: {typst_code}\n  Errors: {err}"
                );
            }
        }
    }

    #[test]
    fn builtin_markdown_typst_converts_embedded_latex_via_peer_extension() {
        let md_ext = builtin_extensions()
            .into_iter()
            .find(|e| e.manifest.id == "markdown-typst")
            .expect("markdown-typst builtin exists");

        let mixed = "## Quadratic Formula\n\nFor a **quadratic** equation $ax^2 + bx + c = 0$ with $x \\in \\mathbb{R}$,\n\n$$\nx = \\frac{-b \\pm \\sqrt{b^2 - 4ac}}{2a}\n$$\n\nAnd inline integral $\\int_0^\\infty e^{-x^2} dx = \\frac{\\sqrt{\\pi}}{2}$ plus \\(\\alpha + \\beta\\).";

        // 1. With `latex-math` active + custom `fraction_style = "frac"` & `differential_style = "d"`
        let mut latex_settings = HashMap::new();
        latex_settings.insert("fraction_style".into(), json!("frac"));
        latex_settings.insert("differential_style".into(), json!("d"));
        let peers_on = markdown_peers(true, latex_settings);

        let raw = invoke_typst_function_with_peers(
            md_ext.source.clone(),
            md_ext.manifest.entry.clone(),
            "on_paste".into(),
            vec![json!({
                "paste_text": mixed,
                "cursor_context": "prose",
                "selection": { "from": 0, "to": 0, "text": "" }
            })],
            peers_on.clone(),
            2_000,
        )
        .expect("on_paste mixed md+latex runs");
        let eff = validate_editor_effect(&raw).expect("valid effect");
        assert!(eff.handled);
        let out = &eff.edits[0].insert;
        assert!(out.contains("== Quadratic Formula"), "got: {out}");
        assert!(out.contains("*quadratic*"), "got: {out}");
        assert!(out.contains("x in RR"), "got: {out}");
        assert!(out.contains("frac(-b plus.minus sqrt(b^2 - 4 a c), 2 a)"), "got: {out}");
        assert!(out.contains("d x"), "got: {out}");
        assert!(out.contains("$alpha + beta$"), "got: {out}");
        compile_typst_check(out).unwrap_or_else(|e| panic!("mixed md+latex failed to compile:\n{out}\nerr: {e}"));

        // 2. With `convert_math = false`, embedded LaTeX stays untouched even when `latex-math` is active
        let raw_no_math = invoke_typst_function_with_peers(
            md_ext.source.clone(),
            md_ext.manifest.entry.clone(),
            "on_paste".into(),
            vec![json!({
                "paste_text": "## Math\n\n$$\\frac{1}{2}$$",
                "cursor_context": "prose",
                "settings": { "convert_math": false },
                "selection": { "from": 0, "to": 0, "text": "" }
            })],
            peers_on,
            2_000,
        )
        .expect("on_paste convert_math=false");
        let eff_no_math = validate_editor_effect(&raw_no_math).expect("valid");
        assert!(eff_no_math.edits[0].insert.contains(r"$$\frac{1}{2}$$"));

        // 3. Real-world pasted Markdown containing `` `` ``` `` ``, backticked `$...$` / `$$...$$` / `\(...\)`, links, HTML tags, and CRLF
        let real_paste = concat!(
            "Added the built-in **`Markdown -> Typst`** (`markdown-typst`) extension.\r\n\r\n",
            "### What was added\r\n\r\n",
            "- **Blocks:** fenced code blocks (`` ``` `` and `~~~`, preserved verbatim), display math blocks (`$$`), callouts (`> [!NOTE]`), tables (`#table(...)`).\r\n",
            "- **Inline:** nested `***`, `**`, `~~` (`#strike[...]`), HTML (`<strong>`, `<br>`, `<!-- -->`), math preservation (`$...$`, `$$...$$`, `\\(...\\)`, `\\[...\\]`), escaping (`#tag`, `@user`/emails, currency `$`, `<label>`, `//`, `/*`).\r\n",
            "- [markdown_typst.typ](file:///C:/repo/markdown_typst.typ)\r\n"
        );
        for enabled in [false, true] {
            let peers = markdown_peers(enabled, HashMap::new());
            let pasted = invoke_typst_function_with_peers(
                md_ext.source.clone(),
                md_ext.manifest.entry.clone(),
                "on_paste".into(),
                vec![json!({
                    "paste_text": real_paste,
                    "cursor_context": "prose",
                    "selection": { "from": 0, "to": 0, "text": "" }
                })],
                peers,
                2_000,
            )
            .expect("real_paste converts");
            let eff_real = validate_editor_effect(&pasted).expect("valid");
            assert!(eff_real.handled);
            let out_real = &eff_real.edits[0].insert;
            assert!(!out_real.contains('\r'), "should normalize CRLF");
            assert!(out_real.contains(r#"#raw("```")"#), "got: {out_real}");
            compile_typst_check(out_real).unwrap_or_else(|e| {
                panic!("real_paste failed to compile (latex_enabled={enabled}):\n{out_real}\nerr: {e}")
            });
        }
    }

    #[test]
    fn builtin_markdown_typst_settings_images_and_full_document_command() {
        let ext = builtin_extensions()
            .into_iter()
            .find(|e| e.manifest.id == "markdown-typst")
            .expect("markdown-typst builtin exists");
        let peers_off = markdown_peers(false, HashMap::new());

        // Heading offset + figure image style
        let md = "# Intro\n\n## Details\n\n![System diagram](diagram.png)";
        let raw = invoke_typst_function_with_peers(
            ext.source.clone(),
            ext.manifest.entry.clone(),
            "on_convert".into(),
            vec![json!({
                "selection": { "from": 0, "to": md.len(), "text": md },
                "settings": { "heading_offset": 1, "image_style": "figure" }
            })],
            peers_off.clone(),
            2_000,
        )
        .expect("on_convert with settings");
        let eff = validate_editor_effect(&raw).expect("valid effect");
        let out = &eff.edits[0].insert;
        assert!(out.contains("== Intro"), "got: {out}");
        assert!(out.contains("=== Details"), "got: {out}");
        assert!(
            out.contains(r#"#figure(image("diagram.png"), caption: [System diagram])"#),
            "got: {out}"
        );

        // Default image style emits `#image(..., alt: ...)`
        let img_raw = invoke_typst_function_with_peers(
            ext.source.clone(),
            ext.manifest.entry.clone(),
            "on_convert".into(),
            vec![json!({
                "selection": { "from": 0, "to": 28, "text": "![Logo](assets/logo.svg)" }
            })],
            peers_off.clone(),
            2_000,
        )
        .expect("on_convert image");
        let img_eff = validate_editor_effect(&img_raw).expect("valid");
        assert_eq!(
            img_eff.edits[0].insert,
            r#"#image("assets/logo.svg", alt: "Logo")"#
        );

        // Full-document command converts entire buffer even with empty selection
        let doc = "# Doc\n\nSome **bold** text.";
        let doc_raw = invoke_typst_function_with_peers(
            ext.source,
            ext.manifest.entry,
            "on_convert_document".into(),
            vec![json!({
                "text": doc,
                "selection": { "from": 0, "to": 0, "text": "" }
            })],
            peers_off,
            2_000,
        )
        .expect("on_convert_document");
        let doc_eff = validate_editor_effect(&doc_raw).expect("valid");
        assert_eq!(doc_eff.edits.len(), 1);
        assert_eq!(doc_eff.edits[0].from, 0);
        assert_eq!(doc_eff.edits[0].to, doc.len());
        assert_eq!(doc_eff.edits[0].insert, "= Doc\n\nSome *bold* text.");
    }

    #[test]
    fn builtin_markdown_typst_context_aware_paste_and_guards() {
        let ext = builtin_extensions()
            .into_iter()
            .find(|e| e.manifest.id == "markdown-typst")
            .expect("markdown-typst builtin exists");
        let peers_off = markdown_peers(false, HashMap::new());

        // 1. Pasting Markdown into prose converts cleanly
        let pasted = "## Summary\n\nUse **Typst** and [read the docs](https://typst.app).";
        let ok = invoke_typst_function_with_peers(
            ext.source.clone(),
            ext.manifest.entry.clone(),
            "on_paste".into(),
            vec![json!({
                "paste_text": pasted,
                "cursor_context": "prose",
                "selection": { "from": 0, "to": 0, "text": "" }
            })],
            peers_off.clone(),
            2_000,
        )
        .expect("on_paste prose");
        let eff = validate_editor_effect(&ok).expect("valid");
        assert!(eff.handled);
        assert_eq!(
            eff.edits[0].insert,
            "== Summary\n\nUse *Typst* and #link(\"https://typst.app\")[read the docs]."
        );

        // 2. Skips non-prose contexts (raw, comment, string, math-inline, math-block, code)
        for ctx_kind in ["raw", "comment", "string", "math-inline", "math-block", "code"] {
            let skipped = invoke_typst_function_with_peers(
                ext.source.clone(),
                ext.manifest.entry.clone(),
                "on_paste".into(),
                vec![json!({
                    "paste_text": pasted,
                    "cursor_context": ctx_kind,
                    "selection": { "from": 0, "to": 0, "text": "" }
                })],
                peers_off.clone(),
                2_000,
            )
            .expect("on_paste non-prose");
            assert!(
                !validate_editor_effect(&skipped).expect("valid").handled,
                "should ignore Markdown paste in {ctx_kind}"
            );
        }

        // 3. Respects `auto_paste = false`
        let disabled = invoke_typst_function_with_peers(
            ext.source.clone(),
            ext.manifest.entry.clone(),
            "on_paste".into(),
            vec![json!({
                "paste_text": pasted,
                "cursor_context": "prose",
                "settings": { "auto_paste": false },
                "selection": { "from": 0, "to": 0, "text": "" }
            })],
            peers_off.clone(),
            2_000,
        )
        .expect("on_paste disabled");
        assert!(!validate_editor_effect(&disabled).expect("valid").handled);

        // 4. Ignores plain text, already-valid Typst code, inline-code-only Markdown mentions, CRLF plain text, and pure LaTeX math
        for sample in [
            "Hello world, just ordinary prose.",
            "This is *already Typst bold* and _italic_.",
            "#let greet(name) = [Hello, *#name*!]\n= Heading\n- Item 1",
            "Use `**pow**` for exponentiation.\r\nSecond plain line.",
            r"$$\int_0^\infty \frac{\alpha}{x^2 + 1} dx$$",
            r"\frac{1}{2}",
            "```rust\nfn main() {}\n```",
        ] {
            let raw = invoke_typst_function_with_peers(
                ext.source.clone(),
                ext.manifest.entry.clone(),
                "on_paste".into(),
                vec![json!({
                    "paste_text": sample,
                    "cursor_context": "prose",
                    "selection": { "from": 0, "to": 0, "text": "" }
                })],
                peers_off.clone(),
                2_000,
            )
            .expect("on_paste guard");
            let eff_guard = validate_editor_effect(&raw).expect("valid");
            assert!(
                !eff_guard.handled,
                "markdown-typst should NOT hijack paste: {sample:?}"
            );
        }

        // 5. Multi-byte UTF-8 / emoji / CJK paste stays well within the 350ms passive paste budget
        let unicode_md = "# こんにちは **世界** 🎉\r\n\r\nSee [Typst — ドキュメント](https://typst.app) and <strong>café</strong>.";
        let uni = invoke_typst_function_with_peers(
            ext.source,
            ext.manifest.entry,
            "on_paste".into(),
            vec![json!({
                "paste_text": unicode_md,
                "cursor_context": "prose",
                "selection": { "from": 0, "to": 0, "text": "" }
            })],
            peers_off,
            350,
        )
        .expect("on_paste unicode within 350ms");
        let eff_uni = validate_editor_effect(&uni).expect("valid unicode");
        assert!(eff_uni.handled);
        assert_eq!(
            eff_uni.edits[0].insert,
            "= こんにちは *世界* 🎉\n\nSee #link(\"https://typst.app\")[Typst — ドキュメント] and *café*."
        );
    }

    #[test]
    fn paste_pipeline_markdown_and_latex_work_hand_in_hand_in_both_orders() {
        use crate::extensions::{run_paste_pipeline, PasteCandidate};

        let all = builtin_extensions();
        let md_ext = all
            .iter()
            .find(|e| e.manifest.id == "markdown-typst")
            .expect("markdown-typst exists");
        let latex_ext = all
            .iter()
            .find(|e| e.manifest.id == "latex-math")
            .expect("latex-math exists");

        let make_cand = |id: &str, convert_math: bool| -> PasteCandidate {
            if id == "markdown-typst" {
                let mut settings = HashMap::new();
                settings.insert("auto_paste".into(), json!(true));
                settings.insert("convert_math".into(), json!(convert_math));
                settings.insert("heading_offset".into(), json!(0));
                settings.insert("image_style".into(), json!("image"));
                PasteCandidate {
                    id: md_ext.manifest.id.clone(),
                    name: md_ext.manifest.name.clone(),
                    source: md_ext.source.clone(),
                    entry: md_ext.manifest.entry.clone(),
                    handler: "on_paste".into(),
                    settings,
                    peers: markdown_peers(true, HashMap::new()),
                }
            } else {
                let mut settings = HashMap::new();
                settings.insert("auto_paste".into(), json!(true));
                settings.insert("fraction_style".into(), json!("slash"));
                settings.insert("differential_style".into(), json!("dif"));
                PasteCandidate {
                    id: latex_ext.manifest.id.clone(),
                    name: latex_ext.manifest.name.clone(),
                    source: latex_ext.source.clone(),
                    entry: latex_ext.manifest.entry.clone(),
                    handler: "on_paste".into(),
                    settings,
                    peers: Vec::new(),
                }
            }
        };

        let run_order = |order: &[&str], convert_math: bool, paste_text: &str| {
            let cands: Vec<PasteCandidate> = order
                .iter()
                .map(|id| make_cand(id, convert_math))
                .collect();
            let mut errors: Vec<String> = Vec::new();
            let eff = run_paste_pipeline(
                cands,
                json!({
                    "paste_text": paste_text,
                    "cursor_context": "prose",
                    "selection": { "from": 0, "to": 0, "text": "" }
                }),
                4_000,
                2_000,
                |cand, arg, timeout_ms| {
                    Ok(invoke_typst_function_with_peers(
                        cand.source.clone(),
                        cand.entry.clone(),
                        cand.handler.clone(),
                        vec![arg],
                        cand.peers.clone(),
                        timeout_ms,
                    )
                    .unwrap_or_else(|e| panic!("order={order:?} stage={} error: {e}", cand.id)))
                },
                |ext_id, err| errors.push(format!("{ext_id}: {err}")),
            );
            assert!(errors.is_empty(), "validation errors for {order:?}: {errors:?}");
            eff
        };

        let scenarios: &[(&str, &str, &[&str], &[&str])] = &[
            // 1. Mixed ChatGPT-style Markdown + inline/display LaTeX + indented list math + currency + code
            (
                "chatgpt_mixed",
                concat!(
                    "## Quadratic Formula\r\n\r\n",
                    "For a **quadratic** equation $ax^2 + bx + c = 0$ with $x \\in \\mathbb{R}$,\r\n\r\n",
                    "$$\r\n",
                    "x = \\frac{-b \\pm \\sqrt{b^2 - 4ac}}{2a}\r\n",
                    "$$\r\n\r\n",
                    "- Given \\(f(x) = \\alpha x + \\beta\\), compute:\r\n",
                    "  \\[\r\n",
                    "  \\int_0^\\infty e^{-x^2} dx = \\frac{\\sqrt{\\pi}}{2}\r\n",
                    "  \\]\r\n",
                    "- Note: costs $29.99 and raw `$$not math$$` stays untouched."
                ),
                &[
                    "== Quadratic Formula",
                    "*quadratic*",
                    "x in RR",
                    "(-b plus.minus sqrt(b^2 - 4 a c))/(2 a)",
                    "integral_0^infinity",
                    "\\$29.99",
                    "`$$not math$$`",
                ],
                &["\\$ x =", "p l u s", "\\frac", "$$\n"],
            ),
            // 2. Multiline `\begin{align*}...\end{align*}` inside Markdown
            (
                "align_env_in_markdown",
                "### Derivation\n\n\\begin{align*}\na &= b + c \\\\\nd &= e \\otimes f\n\\end{align*}\n\nTherefore **done**.",
                &["=== Derivation", "times.o", "*done*"],
                &["\\$ a", "\\begin{align*}", "t i m e s"],
            ),
            // 3. GFM table containing LaTeX pipes (`$|x|$`, `\left| x \right|`) and half-open interval `[0, 1)`
            (
                "table_with_math_pipes_and_intervals",
                "| Expr | Domain | Note |\n| --- | :---: | --- |\n| $|x|$ | [0, 1) | **Abs** |\n| $\\left| y \\right|$ | (0, 1] | Norm |",
                &["#table(", "*Abs*", "lr(| y |)"],
                &["\\left|", "\\$"],
            ),
            // 4. Bold and link wrapping math with `*` and `]`
            (
                "emphasis_and_link_wrapping_math",
                "See **where $a * b > 0$** and [interval $[0, 1]$](https://example.com) for $\\alpha \\le \\beta$.",
                &["*where $a * b > 0$*", "#link(\"https://example.com\")[interval $[0, 1]$]", "$alpha <= beta$"],
                &["\\alpha", "\\le"],
            ),
            // 5. Blockquote containing multiline `$$...$$` LaTeX math
            (
                "blockquote_with_multiline_math",
                "> **Theorem:** For all $n \\ge 1$:\n> $$\n> \\sum_{k=1}^n k = \\frac{n(n+1)}{2}\n> $$",
                &["#quote(block: true)[", "*Theorem:*", "sum_(k = 1)^n", "(n (n + 1))/(2)"],
                &["\\sum", "\\frac", "\\$ sum"],
            ),
            // 6. Pure LaTeX paste with both extensions active
            (
                "pure_latex",
                "$$\\int_0^\\infty \\frac{\\alpha}{x^2 + 1} dx$$",
                &["integral_0^infinity", "(alpha)/(x^2 + 1)", "dif x"],
                &["\\int", "\\frac", "\\$"],
            ),
            // 7. Pure Markdown with backticked math delimiters and multi-backtick raw
            (
                "pure_markdown_with_code_delimiters",
                "## Docs\n\nUse `` ``` `` for code blocks and `$...$` / `$$...$$` / `\\(...\\)` for math.",
                &["== Docs", r#"#raw("```")"#, "`$$...$$`"],
                &["\\$"],
            ),
        ];

        for &(label, input, must_contain, must_not_contain) in scenarios {
            for &(order, convert_math) in &[
                (&["markdown-typst", "latex-math"][..], true),
                (&["markdown-typst", "latex-math"][..], false),
                (&["latex-math", "markdown-typst"][..], true),
            ] {
                let eff = run_order(order, convert_math, input);
                assert!(
                    eff.handled && eff.edits.len() == 1,
                    "[{label}] order={order:?} convert_math={convert_math} was not handled"
                );
                let out = &eff.edits[0].insert;
                for needle in must_contain {
                    assert!(
                        out.contains(needle),
                        "[{label}] order={order:?} convert_math={convert_math}\n  missing: {needle}\n  got:\n{out}"
                    );
                }
                for forbidden in must_not_contain {
                    assert!(
                        !out.contains(forbidden),
                        "[{label}] order={order:?} convert_math={convert_math}\n  forbidden: {forbidden}\n  got:\n{out}"
                    );
                }
                if let Err(err) = compile_typst_check(out) {
                    panic!(
                        "[{label}] order={order:?} convert_math={convert_math} FAILED typst::compile!\nOutput:\n{out}\nErrors: {err}"
                    );
                }
            }
        }

        // 8. Idempotency: pasting ALREADY-converted Typst display + inline math through `latex-math` never corrupts it
        let already_typst = "$ x = (-b plus.minus sqrt(b^2 - 4 a c))/(2 a) $. Then $y = 2 x$ and $integral_0^infinity dif x$.";
        let idem_raw = invoke_typst_function(
            latex_ext.source.clone(),
            latex_ext.manifest.entry.clone(),
            "on_paste".into(),
            vec![json!({
                "paste_text": already_typst,
                "cursor_context": "prose",
                "selection": { "from": 0, "to": 0, "text": "" }
            })],
            2_000,
        )
        .expect("idempotency run");
        let idem_eff = validate_editor_effect(&idem_raw).expect("valid");
        assert!(
            !idem_eff.handled,
            "latex-math should leave already-converted Typst math untouched, got: {:?}",
            idem_eff.edits
        );

        // 9. `stop: true` halts downstream paste hooks in the pipeline
        let mut stop_files = HashMap::new();
        stop_files.insert(
            "main.typ".into(),
            r#"#let on_paste(ctx) = (handled: true, stop: true, replace: "STOPPED:" + ctx.paste_text)"#.into(),
        );
        let stop_cand = PasteCandidate {
            id: "stopper".into(),
            name: "Stopper".into(),
            source: crate::extensions::world::ExtensionSource::from_strings(stop_files),
            entry: "main.typ".into(),
            handler: "on_paste".into(),
            settings: HashMap::new(),
            peers: Vec::new(),
        };
        let stopped = run_paste_pipeline(
            vec![stop_cand, make_cand("markdown-typst", true)],
            json!({
                "paste_text": "## Title",
                "cursor_context": "prose",
                "selection": { "from": 0, "to": 0, "text": "" }
            }),
            2_000,
            1_000,
            |cand, arg, timeout_ms| {
                invoke_typst_function_with_peers(
                    cand.source.clone(),
                    cand.entry.clone(),
                    cand.handler.clone(),
                    vec![arg],
                    cand.peers.clone(),
                    timeout_ms,
                )
                .map_err(|e| e.to_string())
            },
            |_, _| {},
        );
        assert!(stopped.handled);
        assert_eq!(stopped.edits[0].insert, "STOPPED:## Title");
    }

    #[test]
    fn exact_user_repro_both_orders() {
        use crate::extensions::{run_paste_pipeline, PasteCandidate};

        let input = r#"Added the built-in **`Markdown -> Typst`** (`markdown-typst`) extension to both **desktop** and **mobile**, following the same architecture, paste-hook flow, settings, and command structure as `latex-math`.

### What was added

- **Pure-Typst Markdown → Typst converter:**
  - [markdown_typst.typ](file:///C:/Users/adeal/Documents/Repos/typwriter/apps/typwriter-desktop/src-tauri/src/extensions/builtin_scripts/markdown_typst.typ) (mirrored in [apps/typwriter-mobile/src-tauri/src/extensions/builtin_scripts/markdown_typst.typ](file:///C:/Users/adeal/Documents/Repos/typwriter/apps/typwriter-mobile/src-tauri/src/extensions/builtin_scripts/markdown_typst.typ))
  - **Blocks:** ATX & Setext headings (with configurable level offset), fenced code blocks (`` ``` `` and `~~~`, preserved verbatim), display math blocks (`$$`), nested blockquotes + GitHub/Obsidian callouts (`> [!NOTE]`, etc.), GFM pipe tables with column alignment (`#table(..., table.header(...))`), unordered/ordered/task lists (preserving nesting and custom start numbers), horizontal rules (`#line(length: 100%)`), hard line breaks, and reference link / footnote definitions.
  - **Inline:** nested `***`, `**`, `__`, `*`, `_`, `~~` (`#strike[...]`), `==` (`#highlight[...]`), inline code spans, inline/reference links (including balanced parentheses in URLs), images (`#image(...)` or `#figure(...)`), inline footnotes (`#footnote[...]`), common inline HTML tags (`<strong>`, `<em>`, `<del>`, `<sup>`, `<sub>`, `<u>`, `<code>`, `<kbd>`, `<br>`, `<!-- -->`) and autolinks, math preservation (`$...$`, `$$...$$`, `\(...\)`, `\[...\]`), and safe escaping of Typst-special prose tokens (`#tag`, `@user`/emails, currency `$`, `<label>`, `//`, `/*`).
  - **Context-aware `on_paste`:** Only converts when pasting into Typst prose (skips `raw`, `comment`, `string`, `math-inline`, `math-block`, `code`), uses a high-precision Markdown detector that ignores plain text, inline-code-only mentions, pure LaTeX math (so `latex-math` can handle it when both are enabled), and already-valid Typst code, and shows a toast with the existing **Keep raw** undo action.
- **Built-in registration & manifest:**
  - Registered `markdown-typst` in desktop [builtins.rs](file:///C:/Users/adeal/Documents/Repos/typwriter/apps/typwriter-desktop/src-tauri/src/extensions/builtins.rs) and mobile [builtins.rs](file:///C:/Users/adeal/Documents/Repos/typwriter/apps/typwriter-mobile/src-tauri/src/extensions/builtins.rs) (disabled by default like other built-ins; enable it in **Settings → Extensions**).
  - **Settings:** `auto_paste` (bool, default `true`), `heading_offset` (number `0..=5`, default `0`), `image_style` (`image` or `figure`, default `image`).
  - **Commands:** `Convert Markdown to Typst` (`Mod-Shift-m`, selection) and `Convert entire document from Markdown to Typst` (full buffer).
- **Search keywords & extension docs (all 3 surfaces synced):**
  - [registry.ts](file:///C:/Users/adeal/Documents/Repos/typwriter/apps/typwriter-desktop/src/lib/commands/registry.ts) and [extensions.svelte](file:///C:/Users/adeal/Documents/Repos/typwriter/apps/typwriter-desktop/src/lib/components/settings/groups/extensions.svelte)
  - [docs/extensions/README.md](file:///C:/Users/adeal/Documents/Repos/typwriter/docs/extensions/README.md), [01-how-extensions-work.md](file:///C:/Users/adeal/Documents/Repos/typwriter/docs/extensions/01-how-extensions-work.md), [02-creating-extensions.md](file:///C:/Users/adeal/Documents/Repos/typwriter/docs/extensions/02-creating-extensions.md), [04-distributing-on-github.md](file:///C:/Users/adeal/Documents/Repos/typwriter/docs/extensions/04-distributing-on-github.md)
  - [apps/typwriter-web/src/routes/docs/extensions/+page.svelte](file:///C:/Users/adeal/Documents/Repos/typwriter/apps/typwriter-web/src/routes/docs/extensions/+page.svelte)
  - [.agents/skills/typwriter-extension-author/SKILL.md](file:///C:/Users/adeal/Documents/Repos/typwriter/.agents/skills/typwriter-extension-author/SKILL.md) and [.claude/skills/typwriter-extension-author/SKILL.md](file:///C:/Users/adeal/Documents/Repos/typwriter/.claude/skills/typwriter-extension-author/SKILL.md)

### Verification

- `cargo test --lib extensions::` in `apps/typwriter-desktop/src-tauri`: **27 passed, 0 failed** (including full `typst::compile` checks on converted outputs, settings, commands, non-prose/Typst/LaTeX paste guards, CRLF, and UTF-8/emoji paste within the 350 ms budget).
- `cargo test --lib extensions::` in `apps/typwriter-mobile/src-tauri`: **15 passed, 0 failed**.
- `bun run check-types`: **0 errors, 0 warnings** across all 3 apps.
- `bun run lint`: **0 errors** across all 3 apps."#;

        let all = builtin_extensions();
        let md_ext = all.iter().find(|e| e.manifest.id == "markdown-typst").unwrap();
        let latex_ext = all.iter().find(|e| e.manifest.id == "latex-math").unwrap();

        let mk = |id: &str| {
            if id == "markdown-typst" {
                PasteCandidate {
                    id: md_ext.manifest.id.clone(),
                    name: md_ext.manifest.name.clone(),
                    source: md_ext.source.clone(),
                    entry: md_ext.manifest.entry.clone(),
                    handler: "on_paste".into(),
                    settings: HashMap::new(),
                    peers: markdown_peers(true, HashMap::new()),
                }
            } else {
                PasteCandidate {
                    id: latex_ext.manifest.id.clone(),
                    name: latex_ext.manifest.name.clone(),
                    source: latex_ext.source.clone(),
                    entry: latex_ext.manifest.entry.clone(),
                    handler: "on_paste".into(),
                    settings: HashMap::new(),
                    peers: Vec::new(),
                }
            }
        };

        let input_crlf = input.replace('\n', "\r\n");

        for (label, sample) in [("LF", input), ("CRLF", input_crlf.as_str())] {
            for convert_math in [true, false] {
                for order in [
                    ["latex-math", "markdown-typst"],
                    ["markdown-typst", "latex-math"],
                ] {
                    let eff = run_paste_pipeline(
                        order
                            .iter()
                            .map(|id| {
                                let mut c = mk(id);
                                if *id == "markdown-typst" {
                                    c.settings
                                        .insert("convert_math".into(), json!(convert_math));
                                }
                                c
                            })
                            .collect(),
                        json!({
                            "paste_text": sample,
                            "cursor_context": "prose",
                            "selection": { "from": 0, "to": 0, "text": "" }
                        }),
                        4_000,
                        2_000,
                        |cand, arg, timeout_ms| {
                            invoke_typst_function_with_peers(
                                cand.source.clone(),
                                cand.entry.clone(),
                                cand.handler.clone(),
                                vec![arg],
                                cand.peers.clone(),
                                timeout_ms,
                            )
                            .map_err(|e| e.to_string())
                        },
                        |id, err| panic!("validation error {id}: {err}"),
                    );
                    assert!(eff.handled, "{label} convert_math={convert_math} order={order:?}");
                    let out = &eff.edits[0].insert;
                    assert!(
                        out.contains("display math blocks (`$$`), nested blockquotes"),
                        "{label} convert_math={convert_math} order={order:?} mangled output:\n{out}"
                    );
                    assert!(
                        out.contains("math preservation (`$...$`, `$$...$$`, `\\(...\\)`, `\\[...\\]`)"),
                        "{label} convert_math={convert_math} order={order:?} mangled math preservation:\n{out}"
                    );
                    assert!(
                        !out.contains("n e s t e d"),
                        "{label} convert_math={convert_math} order={order:?} spaced prose as math:\n{out}"
                    );
                    compile_typst_check(out).unwrap_or_else(|e| {
                        panic!("{label} convert_math={convert_math} order={order:?} failed to compile!\n{out}\nerr: {e}")
                    });
                }
            }
        }
    }

    #[test]
    fn crlf_comments_unclosed_backticks_boxed_and_symbol_idempotency() {
        use crate::extensions::{run_paste_pipeline, PasteCandidate};

        let all = builtin_extensions();
        let md_ext = all.iter().find(|e| e.manifest.id == "markdown-typst").unwrap();
        let latex_ext = all.iter().find(|e| e.manifest.id == "latex-math").unwrap();

        // 1. Direct LaTeX `%` comment with Windows CRLF must ONLY strip to `\r\n`,
        //    never eating subsequent lines because `\r\n` is a single Unicode grapheme cluster.
        let crlf_math = "$$\r\na = 1 % comment on line 1\r\n\\\\\r\nb = 2\r\n$$";
        let conv = invoke_typst_function(
            latex_ext.source.clone(),
            latex_ext.manifest.entry.clone(),
            "convert_latex".into(),
            vec![json!(crlf_math)],
            2_000,
        )
        .expect("convert_latex CRLF comment");
        let conv_str = conv.as_str().unwrap();
        assert!(
            conv_str.contains("a = 1") && conv_str.contains("b = 2"),
            "CRLF `%` comment ate line 2: {conv_str:?}"
        );
        assert!(
            !conv_str.contains("comment"),
            "CRLF `%` comment was not stripped: {conv_str:?}"
        );
        compile_typst_check(conv_str).expect("CRLF comment math compiles");

        // 2. Both pipeline orders on tricky mixed Markdown + LaTeX edge cases:
        //    - Stray unclosed backtick in paragraph 1 before ``display math (`$$`)`` in paragraph 2
        //    - Typst symbols emitted by latex-math (`times`, `approx`, `equiv`, `subset`, `quad`)
        //    - `\boxed{...}` and `\textcolor{red}{...}` nested Typst wrappers
        //    - Currency rates (`$50/month ($600/year)`) alongside real LaTeX (`$\alpha + \beta$`)
        let tricky = concat!(
            "# Edge Cases\r\n\r\n",
            "Paragraph with an accidental `stray backtick and **bold** text.\r\n\r\n",
            "Next paragraph mentions display math (`$$`) and pricing $50/month ($600/year) alongside $\\alpha + \\beta$.\r\n\r\n",
            "Math symbols: $a \\times b \\approx c \\equiv d$, $x \\subset y \\quad z$, and boxed $\\boxed{x + 1}$ with $\\textcolor{red}{y}$.\r\n\r\n",
            "```tex\r\n",
            "$$\\frac{1}{2}$$\r\n",
            "````\r\n",
            "Closed with 4 ticks? Wait — 4-tick fence closes 3-tick fence cleanly!\r\n",
        );

        let mk = |id: &str| {
            if id == "markdown-typst" {
                PasteCandidate {
                    id: md_ext.manifest.id.clone(),
                    name: md_ext.manifest.name.clone(),
                    source: md_ext.source.clone(),
                    entry: md_ext.manifest.entry.clone(),
                    handler: "on_paste".into(),
                    settings: HashMap::new(),
                    peers: markdown_peers(true, HashMap::new()),
                }
            } else {
                PasteCandidate {
                    id: latex_ext.manifest.id.clone(),
                    name: latex_ext.manifest.name.clone(),
                    source: latex_ext.source.clone(),
                    entry: latex_ext.manifest.entry.clone(),
                    handler: "on_paste".into(),
                    settings: HashMap::new(),
                    peers: Vec::new(),
                }
            }
        };

        let mut outputs = Vec::new();
        for order in [
            ["latex-math", "markdown-typst"],
            ["markdown-typst", "latex-math"],
        ] {
            let eff = run_paste_pipeline(
                order.iter().map(|id| mk(id)).collect(),
                json!({
                    "paste_text": tricky,
                    "cursor_context": "prose",
                    "selection": { "from": 0, "to": 0, "text": "" }
                }),
                4_000,
                2_000,
                |cand, arg, timeout_ms| {
                    Ok(invoke_typst_function_with_peers(
                        cand.source.clone(),
                        cand.entry.clone(),
                        cand.handler.clone(),
                        vec![arg],
                        cand.peers.clone(),
                        timeout_ms,
                    )
                    .unwrap_or_else(|e| panic!("order={order:?} stage={} error: {e}", cand.id)))
                },
                |id, err| panic!("validation error {id}: {err}"),
            );
            assert!(eff.handled, "order={order:?}");
            let out = eff.edits[0].insert.clone();
            assert!(out.contains("= Edge Cases"), "order={order:?}\n{out}");
            assert!(out.contains("display math (`$$`)"), "order={order:?}\n{out}");
            assert!(out.contains("\\$50/month (\\$600/year)"), "order={order:?}\n{out}");
            assert!(out.contains("$alpha + beta$"), "order={order:?}\n{out}");
            assert!(
                out.contains("$a times b approx c equiv d$"),
                "order={order:?} mangled Typst math symbols:\n{out}"
            );
            assert!(
                out.contains("$x subset y quad z$"),
                "order={order:?} mangled subset/quad:\n{out}"
            );
            assert!(
                out.contains("$#box(stroke: 0.5pt, inset: 3pt)[$x + 1$]$"),
                "order={order:?} mangled \\boxed:\n{out}"
            );
            assert!(
                out.contains("$#text(fill: red)[$y$]$"),
                "order={order:?} mangled \\textcolor:\n{out}"
            );
            assert!(
                out.contains("```tex\n$$\\frac{1}{2}$$\n```"),
                "order={order:?} modified fenced code:\n{out}"
            );
            compile_typst_check(&out).unwrap_or_else(|e| {
                panic!("order={order:?} failed to compile!\n{out}\nerr: {e}")
            });
            outputs.push(out);
        }
        assert_eq!(
            outputs[0], outputs[1],
            "both pipeline orders should produce identical output"
        );
    }
}
