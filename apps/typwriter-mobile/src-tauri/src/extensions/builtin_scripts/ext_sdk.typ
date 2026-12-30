// Built-in Typwriter Extension SDK — available inside any extension via:
//   #import "@typwriter/ext:0.1.0": *
//
// Provides ergonomic helpers for building editor commands, paste transforms,
// and presentation animations without repeating boilerplate.

// ─── Editor effect builders ──────────────────────────────────────────────────

/// Return an unhandled / pass-through result (primarily for `on_paste` hooks).
#let pass() = (handled: false)

/// Build a single text edit dictionary.
#let edit(from, to, insert) = (from: from, to: to, insert: insert)

/// Build a toast notification dictionary (`level`: "info" | "success" | "warning" | "error").
#let toast(message, level: "info") = (level: level, message: str(message))

/// Replace the current editor selection with `text`.
/// If `cursor` is omitted, Typwriter places the caret at the end of the replacement.
#let replace-selection(ctx, text, toast: none, cursor: none) = {
  let out = (
    handled: true,
    edits: ((from: ctx.selection.from, to: ctx.selection.to, insert: text),),
  )
  if cursor != none { out.insert("cursor", cursor) }
  if toast != none { out.insert("toast", toast) }
  out
}

/// Insert `text` at the current cursor (or immediately after the selection).
#let insert-at-cursor(ctx, text, toast: none, cursor: none) = {
  let pos = ctx.selection.to
  let out = (
    handled: true,
    edits: ((from: pos, to: pos, insert: text),),
  )
  if cursor != none { out.insert("cursor", cursor) }
  if toast != none { out.insert("toast", toast) }
  out
}

/// Wrap the current selection with `before` and `after`.
/// When nothing is selected, inserts `before + after` and places the caret in between.
#let wrap-selection(ctx, before, after, toast: none) = {
  let sel = ctx.selection.text
  let inserted = before + sel + after
  let cursor = if sel == "" {
    ctx.selection.from + before.len()
  } else {
    ctx.selection.from + inserted.len()
  }
  replace-selection(ctx, inserted, toast: toast, cursor: cursor)
}

/// Read an extension setting from `ctx.settings` with a safe fallback.
#let setting(ctx, key, default: none) = {
  if type(ctx) == dictionary and "settings" in ctx and type(ctx.settings) == dictionary and key in ctx.settings {
    ctx.settings.at(key)
  } else {
    default
  }
}

// ─── CSS / WAAPI animation helpers ───────────────────────────────────────────

/// Format a number with an ASCII minus sign (`-`), avoiding Typst's Unicode
/// minus (`−`, U+2212) inside CSS functions like `translateX(-100%)`.
#let css-num(n) = {
  if type(n) == int or type(n) == float {
    if n < 0 { "-" + str(-n) } else { str(n) }
  } else {
    str(n).replace("−", "-")
  }
}

/// Build a validated WAAPI animation track dictionary.
#let track(
  keyframes,
  duration: 350,
  delay: 0,
  easing: "cubic-bezier(0.22, 1, 0.36, 1)",
  fill: "both",
) = (
  keyframes: keyframes,
  duration_ms: duration,
  delay_ms: delay,
  easing: easing,
  fill: fill,
)

/// Build a slide-to-slide transition spec from outgoing/incoming tracks and optional morph labels.
#let transition-spec(
  outgoing: none,
  incoming: none,
  morph: (),
  morph-duration: 450,
  morph-easing: "cubic-bezier(0.22, 1, 0.36, 1)",
) = (
  outgoing: outgoing,
  incoming: incoming,
  morph: morph,
  morph_duration_ms: morph-duration,
  morph_easing: morph-easing,
)

/// Build an element animation entry for `animate_element`.
#let element-anim(
  target,
  keyframes,
  mode: "enter",
  duration: 360,
  delay: 0,
  easing: "cubic-bezier(0.22, 1, 0.36, 1)",
  fill: "both",
) = (
  target: target,
  mode: mode,
  keyframes: keyframes,
  duration_ms: duration,
  delay_ms: delay,
  easing: easing,
  fill: fill,
)

// ─── Presentation metadata helpers ───────────────────────────────────────────

/// Coerce an integer/float/numeric-string safely without throwing.
#let to-int(val, fallback: 0) = {
  if type(val) == int { return val }
  if type(val) == float { return int(calc.round(val)) }
  if type(val) == str {
    let t = val.trim()
    if t.match(regex("^-?[0-9]+$")) != none { return int(t) }
  }
  fallback
}

/// Coerce a scalar value to string safely without throwing.
#let to-str(val, fallback: "") = {
  if val == none { return fallback }
  if type(val) == str { return val }
  if type(val) in (int, float, bool) { return str(val) }
  fallback
}

/// Extract a Touying / Polylux `<pdfpc>` speaker note string if present.
#let pdfpc-note(val) = {
  if type(val) == str and val.starts-with("note:") {
    return val.slice(5).trim()
  }
  if type(val) == dictionary and "t" in val and val.t == "Note" and "v" in val {
    let s = to-str(val.v, fallback: "").trim()
    if s != "" { return s }
  }
  none
}

/// Extract Touying / Polylux `(logical, overlay)` slide indices from a `slide` summary.
#let pdfpc-overlay(slide) = {
  let logical = none
  let overlay = none
  for item in slide.metadata {
    let val = item.value
    if type(val) == dictionary and "t" in val and "v" in val {
      if val.t == "LogicalSlide" {
        let n = to-int(val.v, fallback: -1)
        if n >= 0 { logical = n }
      } else if val.t == "Overlay" {
        let n = to-int(val.v, fallback: -1)
        if n >= 0 { overlay = n }
      }
    }
  }
  (logical: logical, overlay: overlay)
}
