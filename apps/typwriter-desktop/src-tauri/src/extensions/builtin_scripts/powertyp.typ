// PowerTyp — PowerPoint-style slide transitions, SVG element animations,
// Magic Move morphing, and presenter speaker notes driven by standard Typst
// `#metadata(...)` (100% compatible with vanilla `typst compile` PDF export).
//
// Authoring quick reference (insert via `PowerTyp: Insert helper functions`):
//   #deck-defaults(transition: "fade", duration: 350)
//   #slide-transition("push-left", duration: 450)
//   #speaker-note[Key talking point...]
//   #morph("title")[*My Slide Title*]
//   #reveal[First point — auto-numbered step 1, auto-ID!]
//   #reveal(effect: "pop")[Second point — auto-numbered step 2]
//   #reveal(step: "with", effect: "fade-in")[Appears simultaneously with step 2]
//   #reveal(id: "key", step: 0)[Animates automatically on slide enter]
//   #emphasis("key", effect: "pulse")
//   #exit("key", effect: "fade-out")
//
// Also supports:
//   - Legacy `<tw-present>` metadata and `<tw-morph-*>` labels
//   - Touying / Polylux `<pdfpc>` speaker notes & `#pause` / `#later` overlay detection
//   - Exact reverse transitions when stepping backward (`direction: "prev"`)

#import "@typwriter/ext:0.1.0": css-num, insert-at-cursor, pdfpc-note, pdfpc-overlay, replace-selection, setting, to-int, to-str, toast, wrap-selection

// ─── Defensive helpers ───────────────────────────────────────────────────────

#let _to_nonneg_int(val, fallback) = {
  let n = to-int(val, fallback: fallback)
  if n < 0 { fallback } else { n }
}

#let _parse_duration_ms(val) = {
  if type(val) == int or type(val) == float {
    let n = to-int(val, fallback: -1)
    if n >= 0 { return n }
    return none
  }
  if type(val) == str {
    let t = val.trim()
    if t.ends-with("ms") {
      let body = t.slice(0, t.len() - 2).trim()
      if body.match(regex("^[0-9]+(\\.[0-9]+)?$")) != none {
        return int(calc.round(float(body)))
      }
    } else if t.ends-with("s") {
      let body = t.slice(0, t.len() - 1).trim()
      if body.match(regex("^[0-9]+(\\.[0-9]+)?$")) != none {
        return int(calc.round(float(body) * 1000))
      }
    } else if t.match(regex("^[0-9]+$")) != none {
      return int(t)
    }
  }
  none
}

#let _read_ms(dict, keys, fallback) = {
  for k in keys {
    if k in dict and dict.at(k) != none {
      let parsed = _parse_duration_ms(dict.at(k))
      if parsed != none and parsed >= 0 { return parsed }
    }
  }
  fallback
}

#let _read_str(dict, keys, fallback) = {
  for k in keys {
    if k in dict and dict.at(k) != none {
      let s = to-str(dict.at(k), fallback: "").trim()
      if s != "" { return s }
    }
  }
  fallback
}

#let _is_same_pdfpc_overlay(from_slide, to_slide, direction) = {
  let f = pdfpc-overlay(from_slide)
  let t = pdfpc-overlay(to_slide)
  if f.overlay == none or t.overlay == none { return false }
  if f.logical != none and t.logical != none and f.logical != t.logical {
    return false
  }
  if direction == "prev" {
    f.overlay > 0
  } else {
    t.overlay > 0
  }
}

#let _normalize_mode(val) = {
  let m = to-str(val, fallback: "enter")
  if m == "emphasis" or m == "exit" { m } else { "enter" }
}

#let _is_morph_label(lbl) = {
  lbl.starts-with("powertyp-morph-") or lbl.starts-with("tw-morph-")
}

#let _slide_entries(slide) = {
  let transition = none
  let defaults = none
  let notes = ()
  let anims = ()
  let morphs = ()

  for item in slide.metadata {
    let val = item.value
    let pdfpc = pdfpc-note(val)
    if pdfpc != none {
      notes.push(pdfpc)
      continue
    }
    if type(val) != dictionary or "kind" not in val { continue }
    let kind = to-str(val.kind, fallback: "")
    if kind == "defaults" {
      defaults = val
    } else if kind == "transition" {
      transition = val
    } else if kind == "note" {
      if "text" in val {
        let txt = to-str(val.text, fallback: "").trim()
        if txt != "" { notes.push(txt) }
      }
    } else if kind == "anim" {
      if "target" in val {
        let tgt = to-str(val.target, fallback: "").trim()
        if tgt != "" { anims.push(val) }
      }
    } else if kind == "morph" {
      if "targets" in val and type(val.targets) == array {
        for t in val.targets {
          let s = to-str(t, fallback: "").trim()
          if s != "" { morphs.push(s) }
        }
      } else if "target" in val {
        let s = to-str(val.target, fallback: "").trim()
        if s != "" { morphs.push(s) }
      }
    }
  }

  (defaults: defaults, transition: transition, notes: notes, anims: anims, morphs: morphs)
}

/// Resolve deck-wide defaults from:
///   1. `#deck-defaults(...)` metadata on slide 0 (or any slide passed in `deck_metadata`)
///   2. Extension settings (`default_transition`, `default_duration_ms`, `default_effect`)
///   3. Built-in fallbacks
#let _resolve_defaults(ctx, deck_metadata) = {
  let meta_def = none
  if deck_metadata != none and type(deck_metadata) == array {
    for item in deck_metadata {
      if type(item) == dictionary and "value" in item {
        let v = item.value
        if type(v) == dictionary and "kind" in v and to-str(v.kind, fallback: "") == "defaults" {
          meta_def = v
        }
      }
    }
  }

  let s_trans = to-str(setting(ctx, "default_transition", default: "none"), fallback: "none")
  let s_dur = _to_nonneg_int(setting(ctx, "default_duration_ms", default: 380), 380)
  let s_eff = to-str(setting(ctx, "default_effect", default: "fade-up"), fallback: "fade-up")

  let transition = if meta_def != none {
    _read_str(meta_def, ("transition", "effect"), s_trans)
  } else {
    s_trans
  }
  let duration_ms = if meta_def != none {
    _read_ms(meta_def, ("duration", "duration_ms", "duration-ms"), s_dur)
  } else {
    s_dur
  }
  let easing = if meta_def != none {
    _read_str(meta_def, ("easing",), "cubic-bezier(0.22, 1, 0.36, 1)")
  } else {
    "cubic-bezier(0.22, 1, 0.36, 1)"
  }
  let effect = if meta_def != none {
    _read_str(meta_def, ("effect", "anim_effect"), s_eff)
  } else {
    s_eff
  }

  (
    transition: transition,
    duration_ms: duration_ms,
    easing: easing,
    effect: effect,
  )
}

/// Resolve every valid animation on `slide` with deterministic auto-stepping
/// (`step: "auto"` advances +1; `step: "with"` / `"="` shares the previous step;
/// `step: 0` runs on slide enter; explicit ints jump and advance the counter).
#let _resolve_slide_anims(slide, info) = {
  let resolved = ()
  let missing = ()
  let current_step = 0

  for a in info.anims {
    let target = to-str(a.target, fallback: "").trim()
    if target == "" { continue }
    if target not in slide.labels {
      if target not in missing { missing.push(target) }
      continue
    }

    let raw_step = if "step" in a { a.step } else { "auto" }
    let step = if raw_step == none or raw_step == "auto" or raw_step == "+1" {
      current_step += 1
      current_step
    } else if raw_step == "with" or raw_step == "=" {
      if current_step == 0 {
        current_step = 1
      }
      current_step
    } else {
      let n = _to_nonneg_int(raw_step, current_step + 1)
      if n > current_step {
        current_step = n
      }
      n
    }

    let mode = _normalize_mode(if "mode" in a { a.mode } else { "enter" })
    resolved.push((
      target: target,
      step: step,
      mode: mode,
      raw: a,
    ))
  }

  (items: resolved, missing: missing)
}

#let slide_plan(deck) = {
  let first_meta = if deck.slides.len() > 0 { deck.slides.at(0).metadata } else { () }
  let defaults = _resolve_defaults(deck, first_meta)
  let raw_slides = ()
  let warnings = ()
  let any_visual_directive = defaults.transition != "none"

  for slide in deck.slides {
    let info = _slide_entries(slide)
    let ov = pdfpc-overlay(slide)
    let has_morph_label = slide.labels.any(_is_morph_label)
    if info.transition != none or info.anims.len() > 0 or info.morphs.len() > 0 or has_morph_label {
      any_visual_directive = true
    }

    let anim_res = _resolve_slide_anims(slide, info)
    for miss in anim_res.missing {
      warnings.push(
        "Slide " + str(slide.page + 1) + ": animation target <" + miss + "> was not found in SVG labels (wrap the element in #block[...] or use #reveal[...])."
      )
    }

    let max_step = 0
    let hidden = ()
    let step_targets = ()
    let has_enter_animations = false

    for item in anim_res.items {
      if item.step == 0 {
        has_enter_animations = true
      } else if item.step > max_step {
        max_step = item.step
      }
      step_targets.push((target: item.target, step: item.step, mode: item.mode))
      if item.step > 0 and item.mode == "enter" and item.target not in hidden {
        hidden.push(item.target)
      }
    }

    let t_hint = if info.transition != none {
      let eff = _read_str(info.transition, ("effect",), "")
      if eff != "" and eff != "none" { eff } else { none }
    } else if defaults.transition != "none" {
      defaults.transition
    } else {
      none
    }

    raw_slides.push((
      page: slide.page,
      notes_list: info.notes,
      overlay: ov.overlay,
      logical: ov.logical,
      steps: max_step,
      hidden_initially: hidden,
      step_targets: step_targets,
      has_enter_animations: has_enter_animations,
      transition: t_hint,
    ))
  }

  // Propagate speaker notes across contiguous Polylux / Touying `#pause` / `#later`
  // overlay groups (`Overlay: 0, 1, 2...` with the same `LogicalSlide`).
  let out_slides = ()
  let n = raw_slides.len()
  let i = 0
  while i < n {
    let cur = raw_slides.at(i)
    let j = i + 1
    if cur.overlay != none {
      while j < n {
        let nxt = raw_slides.at(j)
        if nxt.overlay != none and nxt.overlay > 0 and (cur.logical == none or nxt.logical == none or nxt.logical == cur.logical) {
          j += 1
        } else {
          break
        }
      }
    }
    let group_notes = ()
    for k in range(i, j) {
      for note in raw_slides.at(k).notes_list {
        if note not in group_notes { group_notes.push(note) }
      }
    }
    let joined_notes = if group_notes.len() > 0 { group_notes.join("\n\n") } else { none }
    for k in range(i, j) {
      let s = raw_slides.at(k)
      out_slides.push((
        page: s.page,
        notes: joined_notes,
        steps: s.steps,
        hidden_initially: s.hidden_initially,
        step_targets: s.step_targets,
        has_enter_animations: s.has_enter_animations,
        transition: s.transition,
      ))
    }
    i = j
  }

  (
    requires_svg: any_visual_directive,
    slides: out_slides,
    warnings: warnings,
  )
}

#let _preset_transition(effect, direction, duration_ms, easing) = {
  if effect == "none" { return none }
  let pair(out_kf, in_kf) = (
    outgoing: (duration_ms: duration_ms, easing: easing, keyframes: out_kf),
    incoming: (duration_ms: duration_ms, easing: easing, keyframes: in_kf),
  )
  let dir = if direction == "prev" { -1 } else { 1 }

  if effect == "fade" or effect == "dissolve" {
    return pair(((opacity: 1), (opacity: 0)), ((opacity: 0), (opacity: 1)))
  }
  if effect == "push-left" or effect == "push" or effect == "push-right" {
    let sign = if effect == "push-right" { -dir } else { dir }
    let in_x = css-num(sign * 100) + "%"
    let out_x = css-num(-sign * 100) + "%"
    return pair(
      ((transform: "translateX(0%)", opacity: 1), (transform: "translateX(" + out_x + ")", opacity: 0.9)),
      ((transform: "translateX(" + in_x + ")", opacity: 0.9), (transform: "translateX(0%)", opacity: 1)),
    )
  }
  if effect == "slide-up" {
    let dy_in = if dir > 0 { "48px" } else { "-48px" }
    let dy_out = if dir > 0 { "-32px" } else { "32px" }
    return pair(
      ((transform: "translateY(0px)", opacity: 1), (transform: "translateY(" + dy_out + ")", opacity: 0)),
      ((transform: "translateY(" + dy_in + ")", opacity: 0), (transform: "translateY(0px)", opacity: 1)),
    )
  }
  if effect == "zoom" {
    let s_in = if dir > 0 { "scale(0.92)" } else { "scale(1.08)" }
    let s_out = if dir > 0 { "scale(1.06)" } else { "scale(0.94)" }
    return pair(
      ((transform: "scale(1)", opacity: 1), (transform: s_out, opacity: 0)),
      ((transform: s_in, opacity: 0), (transform: "scale(1)", opacity: 1)),
    )
  }
  if effect == "wipe" {
    let start_clip = if dir > 0 { "inset(0 100% 0 0)" } else { "inset(0 0 0 100%)" }
    return pair(
      ((opacity: 1), (opacity: 0.4)),
      ((clipPath: start_clip, opacity: 1), (clipPath: "inset(0 0 0 0)", opacity: 1)),
    )
  }
  let slide_in_x = css-num(dir * 32) + "px"
  let slide_out_x = css-num(-dir * 24) + "px"
  pair(
    ((transform: "translateX(0px)", opacity: 1), (transform: "translateX(" + slide_out_x + ")", opacity: 0)),
    ((transform: "translateX(" + slide_in_x + ")", opacity: 0), (transform: "translateX(0px)", opacity: 1)),
  )
}

#let transition(req) = {
  let from_slide = req.from_slide
  let to_slide = req.to_slide
  let direction = to-str(req.direction, fallback: "next")

  if _is_same_pdfpc_overlay(from_slide, to_slide, direction) {
    return none
  }

  let deck_meta = if "deck_metadata" in req { req.deck_metadata } else { none }
  let defaults = _resolve_defaults(req, deck_meta)
  let from_info = _slide_entries(from_slide)
  let to_info = _slide_entries(to_slide)

  // Stepping backward reverses the departing slide's transition (falling back to
  // deck defaults when the departing slide has none) so backward `N -> N-1` is
  // always the exact visual inverse of forward `N-1 -> N`, never leaking
  // `to_slide`'s own incoming transition from `N-2 -> N-1`.
  let t = if direction == "prev" {
    from_info.transition
  } else {
    to_info.transition
  }

  // Auto-detect shared `powertyp-morph-*` / `tw-morph-*` labels + explicit morph targets.
  let morphs = ()
  for lbl in to_slide.labels {
    if _is_morph_label(lbl) and lbl in from_slide.labels {
      morphs.push(lbl)
    }
  }
  let morph_sources = if direction == "prev" { from_info.morphs + to_info.morphs } else { to_info.morphs }
  for lbl in morph_sources {
    if lbl in from_slide.labels and lbl in to_slide.labels and lbl not in morphs {
      morphs.push(lbl)
    }
  }

  // Support custom raw WAAPI tracks supplied directly by slide authors/libraries.
  if t != none and ("outgoing" in t or "incoming" in t) {
    return (
      outgoing: if "outgoing" in t { t.outgoing } else { none },
      incoming: if "incoming" in t { t.incoming } else { none },
      morph: morphs,
      morph_duration_ms: _read_ms(t, ("duration", "duration_ms", "duration-ms"), 450),
      morph_easing: _read_str(t, ("easing",), defaults.easing),
    )
  }

  let effect = if t != none {
    _read_str(t, ("effect",), defaults.transition)
  } else {
    defaults.transition
  }

  if (effect == "" or effect == "none") and morphs.len() == 0 {
    return none
  }

  let duration_ms = if t != none {
    _read_ms(t, ("duration", "duration_ms", "duration-ms"), defaults.duration_ms)
  } else {
    defaults.duration_ms
  }
  let easing = if t != none {
    _read_str(t, ("easing",), defaults.easing)
  } else {
    defaults.easing
  }

  let base = _preset_transition(effect, direction, duration_ms, easing)
  if base == none and morphs.len() == 0 { return none }

  (
    outgoing: if base != none { base.outgoing } else { none },
    incoming: if base != none { base.incoming } else { none },
    morph: morphs,
    morph_duration_ms: duration_ms,
    morph_easing: easing,
  )
}

#let _preset_element_keyframes(effect, mode) = {
  // Emphasis presets
  if effect == "pulse" {
    return (
      (offset: 0.0, transform: "scale(1)"),
      (offset: 0.45, transform: "scale(1.07)"),
      (offset: 1.0, transform: "scale(1)"),
    )
  }
  if effect == "shake" {
    return (
      (offset: 0.0, transform: "translateX(0px)"),
      (offset: 0.25, transform: "translateX(-8px)"),
      (offset: 0.5, transform: "translateX(8px)"),
      (offset: 0.75, transform: "translateX(-4px)"),
      (offset: 1.0, transform: "translateX(0px)"),
    )
  }
  if effect == "highlight" {
    return (
      (offset: 0.0, filter: "brightness(1)"),
      (offset: 0.4, filter: "brightness(1.35)"),
      (offset: 1.0, filter: "brightness(1)"),
    )
  }
  // Exit presets
  if effect == "fade-out" or (mode == "exit" and effect == "fade-in") {
    return ((opacity: 1), (opacity: 0))
  }
  if effect == "fade-down-out" {
    return (
      (opacity: 1, transform: "translateY(0px)"),
      (opacity: 0, transform: "translateY(18px)"),
    )
  }
  if effect == "zoom-out" {
    return (
      (opacity: 1, transform: "scale(1)"),
      (opacity: 0, transform: "scale(0.86)"),
    )
  }
  if mode == "exit" {
    return (
      (opacity: 1, transform: "translateY(0px)"),
      (opacity: 0, transform: "translateY(-14px)"),
    )
  }
  // Entrance presets
  if effect == "fade-in" {
    return ((opacity: 0), (opacity: 1))
  }
  if effect == "fade-down" {
    return (
      (opacity: 0, transform: "translateY(-18px)"),
      (opacity: 1, transform: "translateY(0px)"),
    )
  }
  if effect == "slide-left" {
    return (
      (opacity: 0, transform: "translateX(28px)"),
      (opacity: 1, transform: "translateX(0px)"),
    )
  }
  if effect == "slide-right" {
    return (
      (opacity: 0, transform: "translateX(-28px)"),
      (opacity: 1, transform: "translateX(0px)"),
    )
  }
  if effect == "zoom-in" {
    return (
      (opacity: 0, transform: "scale(0.86)"),
      (opacity: 1, transform: "scale(1)"),
    )
  }
  if effect == "pop" {
    return (
      (offset: 0.0, opacity: 0, transform: "scale(0.82)"),
      (offset: 0.7, opacity: 1, transform: "scale(1.04)"),
      (offset: 1.0, opacity: 1, transform: "scale(1)"),
    )
  }
  // Default: fade-up
  (
    (opacity: 0, transform: "translateY(18px)"),
    (opacity: 1, transform: "translateY(0px)"),
  )
}

#let animate_element(req) = {
  let slide = req.slide
  let step = _to_nonneg_int(req.step, 0)
  let deck_meta = if "deck_metadata" in req { req.deck_metadata } else { none }
  let defaults = _resolve_defaults(req, deck_meta)
  let info = _slide_entries(slide)
  let anim_res = _resolve_slide_anims(slide, info)
  let out = ()

  for item in anim_res.items {
    if item.step != step { continue }
    let a = item.raw
    let duration_ms = _read_ms(a, ("duration", "duration_ms", "duration-ms"), 360)
    let delay_ms = _read_ms(a, ("delay", "delay_ms", "delay-ms"), 0)
    let easing = _read_str(a, ("easing",), defaults.easing)
    let keyframes = if "keyframes" in a and type(a.keyframes) == array {
      a.keyframes
    } else {
      let effect = _read_str(a, ("effect",), defaults.effect)
      _preset_element_keyframes(effect, item.mode)
    }

    out.push((
      target: item.target,
      mode: item.mode,
      keyframes: keyframes,
      duration_ms: duration_ms,
      delay_ms: delay_ms,
      easing: easing,
      fill: "both",
    ))
  }

  out
}

// ─── Document-authoring helper snippets & commands ───────────────────────────

#let _POWERTYP_HELPERS = (
  "// PowerTyp helpers (100% standard Typst — clean PDF export)",
  "#let _pt-seq = counter(\"powertyp-seq\")",
  "#let deck-defaults(transition: \"fade\", duration: 380, easing: \"cubic-bezier(0.22, 1, 0.36, 1)\", effect: \"fade-up\") = {",
  "  [#metadata((kind: \"defaults\", transition: transition, duration: duration, easing: easing, effect: effect)) <powertyp>]",
  "}",
  "#let slide-transition(effect, duration: none, easing: none) = {",
  "  [#metadata((kind: \"transition\", effect: effect, duration: duration, easing: easing)) <powertyp>]",
  "}",
  "#let speaker-note(text) = [#metadata((kind: \"note\", text: text)) <powertyp>]",
  "#let morph(id, body) = [#block(body)#label(\"powertyp-morph-\" + id)]",
  "#let reveal(body, effect: none, step: \"auto\", mode: \"enter\", duration: none, delay: 0, id: none, inline: false) = {",
  "  if id != none {",
  "    let meta = [#metadata((kind: \"anim\", target: id, effect: effect, mode: mode, step: step, duration: duration, delay: delay)) <powertyp>]",
  "    if inline [#box[#meta#body]#label(id)] else [#block[#meta#body]#label(id)]",
  "  } else {",
  "    _pt-seq.step()",
  "    context {",
  "      let auto-id = \"pt-\" + str(_pt-seq.get().first())",
  "      let meta = [#metadata((kind: \"anim\", target: auto-id, effect: effect, mode: mode, step: step, duration: duration, delay: delay)) <powertyp>]",
  "      if inline [#box[#meta#body]#label(auto-id)] else [#block[#meta#body]#label(auto-id)]",
  "    }",
  "  }",
  "}",
  "#let emphasis(id, effect: \"pulse\", step: \"auto\", duration: none, delay: 0) = {",
  "  [#metadata((kind: \"anim\", target: id, effect: effect, mode: \"emphasis\", step: step, duration: duration, delay: delay)) <powertyp>]",
  "}",
  "#let exit(id, effect: \"fade-out\", step: \"auto\", duration: none, delay: 0) = {",
  "  [#metadata((kind: \"anim\", target: id, effect: effect, mode: \"exit\", step: step, duration: duration, delay: delay)) <powertyp>]",
  "}",
).join("\n")

#let on_insert_helpers(ctx) = {
  let snippet = _POWERTYP_HELPERS + "\n\n"
  replace-selection(ctx, snippet, toast: toast("Inserted PowerTyp helpers", level: "success"))
}

#let on_insert_starter(ctx) = {
  let snippet = (
    _POWERTYP_HELPERS,
    "",
    "#set page(paper: \"presentation-16-9\", margin: 2cm)",
    "#set text(size: 24pt)",
    "#deck-defaults(transition: \"fade\", duration: 380)",
    "",
    "#speaker-note[Welcome everyone! Press Space or Right Arrow to advance each build.]",
    "#morph(\"title\")[*PowerTyp Presentations*]",
    "#reveal[Smooth SVG slide transitions & progressive element builds.]",
    "#reveal(effect: \"pop\")[Auto-numbered steps & auto-IDs — reorder bullets freely!]",
    "#reveal(step: \"with\", effect: \"fade-in\")[Use `step: \"with\"` to reveal alongside the previous item.]",
    "",
    "#pagebreak()",
    "",
    "#slide-transition(\"push-left\", duration: 450)",
    "#speaker-note[Notice how `#morph(\"title\")` glides smoothly across slides.]",
    "#align(right)[#morph(\"title\")[*PowerTyp Presentations*]]",
    "#reveal(id: \"hero\", effect: \"slide-left\")[100% standard Typst — clean PDF export anywhere.]",
    "#emphasis(\"hero\", effect: \"pulse\")",
    "",
  ).join("\n")

  replace-selection(ctx, snippet, toast: toast("Inserted PowerTyp starter deck", level: "success"))
}

#let on_wrap_reveal(ctx) = {
  wrap-selection(ctx, "#reveal[", "]")
}

#let on_wrap_morph(ctx) = {
  let sel = ctx.selection.text
  if sel == "" {
    let text = "#morph(\"title\")[]"
    return replace-selection(ctx, text, cursor: ctx.selection.from + 16)
  }
  wrap-selection(ctx, "#morph(\"title\")[", "]")
}

#let on_insert_transition(ctx) = {
  let text = "#slide-transition(\"fade\", duration: 380)\n"
  insert-at-cursor(ctx, text)
}

#let on_insert_note(ctx) = {
  wrap-selection(ctx, "#speaker-note[", "]")
}
