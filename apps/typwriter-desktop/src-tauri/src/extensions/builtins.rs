//! Built-in starter extensions written in genuine Typst scripting.
//!
//! Shipping these two flagship extensions inside the app serves two purposes:
//! 1. Users get **LaTeX Math <-> Typst** and **PowerTyp** immediately with
//!    zero setup.
//! 2. Both extensions exercise the exact same `ExtensionWorld` + `typst_eval` +
//!    validation pipeline that user and workspace extensions run through.
//!
//! A user can override either built-in by placing an extension with the same
//! `id` in `<app_data_dir>/extensions/<id>/` (or clicking "Fork" in Settings).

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
        "powertyp" => Some((POWERTYP_TOML.trim(), "main.typ", POWERTYP_TYP)),
        _ => None,
    }
}

pub fn builtin_extensions() -> Vec<BuiltinExtension> {
    let mut out = Vec::new();
    for (toml_src, typ_src) in [
        (LATEX_MATH_TOML, LATEX_MATH_TYP),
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
    use crate::extensions::runtime::invoke_typst_function;
    use serde_json::json;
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
}
