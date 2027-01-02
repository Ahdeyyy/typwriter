# Creating Extensions

This guide walks through creating, configuring, testing, and debugging Typwriter extensions — by hand, in the app, or with an AI coding agent.

---

## 1. Choose Your Starting Point

### In the app (fastest for local iteration)

1. Open **Settings → Extensions** and click **New extension…**.
2. Enter a display name (the `id` slug is generated automatically) and choose a template:
   - **Command** — adds a Command Palette entry (`editor.edit`).
   - **Paste hook** — transforms matching clipboard text on paste (`editor.edit`, `paste.transform`).
   - **Presentation** — custom slide transitions and SVG element animations (`presentation.animate`, `preview.svg`).
3. Choose **User** (available in all workspaces) or **Workspace** (scoped to the current folder).

### Fork a built-in extension

In **Settings → Extensions**, open **PowerTyp**, **LaTeX Math <-> Typst**, or **Markdown -> Typst** and click **Fork to user** to copy its exact `extension.toml` and `main.typ` into `<app_data_dir>/extensions/<id>/`. You can also click **View source** to inspect them without copying.

### Author with an AI agent

Point your AI coding agent at the [`typwriter-extension-author`](../../.agents/skills/typwriter-extension-author/SKILL.md) skill and describe what you want the extension to do. The skill knows the manifest schema, `@typwriter/ext:0.1.0` SDK, sandbox rules, and GitHub repository layout.

---

## 2. Folder Layout

Every extension is a directory containing `extension.toml` and at least one `.typ` entry file:

```text
my-extension/
  extension.toml    # Static manifest (required)
  main.typ          # Entry module (default; customizable via `entry`)
  helpers.typ       # Optional additional modules imported by main.typ
  README.md         # Recommended for GitHub distribution
  LICENSE           # Recommended for GitHub distribution
```

You can split larger extensions across multiple `.typ` files inside the same folder and import them with standard relative Typst imports:

```typst
#import "helpers.typ": normalize-text
```

> All imported files must stay inside the extension folder. Imports from `@preview/*` or paths outside the folder are blocked by the sandbox.

---

## 3. Walkthrough: Editor Command

A command extension registers one or more entries in the Command Palette (`>`).

**`extension.toml`**

```toml
id = "callout-wrap"
name = "Callout Wrapper"
version = "0.1.0"
api_version = 1
description = "Wrap the selected text in a styled Typst block."
author = "Your Name"
entry = "main.typ"
permissions = ["editor.edit"]

[[commands]]
id = "wrap-note"
title = "Callout: Wrap selection in note box"
description = "Wraps the active selection in a note block."
keywords = ["callout", "note", "box"]
default_shortcut = "Mod-Alt-n"
when = "typst-editor"
handler = "on_wrap_note"
```

**`main.typ`**

```typst
#import "@typwriter/ext:0.1.0": toast, wrap-selection

#let on_wrap_note(ctx) = {
  let prefix = "#block(inset: 10pt, fill: luma(245), radius: 4pt)["
  let suffix = "]"
  wrap-selection(ctx, prefix, suffix, toast: toast("Wrapped in note box", level: "success"))
}
```

`wrap-selection` handles both cases automatically:
- When text is selected, it wraps the selection and moves the caret to the end.
- When nothing is selected, it inserts `prefix + suffix` and places the caret right inside the brackets.

---

## 4. Walkthrough: Context-Aware Paste Hook

A paste hook runs whenever plain text is pasted into a `.typ` file. It requires **both** `paste.transform` and `editor.edit` permissions.

Return `pass()` whenever the clipboard text should fall through to normal paste.

**`extension.toml`**

```toml
id = "md-bold-paste"
name = "Markdown Bold on Paste"
version = "0.1.0"
api_version = 1
description = "Converts Markdown **bold** syntax to Typst *bold* when pasting."
permissions = ["editor.edit", "paste.transform"]

[[settings]]
key = "enabled_in_prose"
title = "Convert pasted bold syntax"
description = "Automatically convert **text** to *text* in prose."
type = "bool"
default = true

[hooks]
on_paste = "on_paste"
```

**`main.typ`**

```typst
#import "@typwriter/ext:0.1.0": pass, replace-selection, setting, toast

#let on_paste(ctx) = {
  if not setting(ctx, "enabled_in_prose", default: true) {
    return pass()
  }
  // Never rewrite inside raw code blocks, comments, or string literals.
  if ctx.cursor_context in ("raw", "comment", "string", "code") {
    return pass()
  }
  let text = ctx.paste_text
  if not text.contains("**") {
    return pass()
  }
  let converted = text.replace("**", "*")
  replace-selection(
    ctx,
    converted,
    toast: toast("Converted Markdown bold to Typst", level: "info"),
  )
}
```

Users automatically get a **Keep raw** button on the toast to revert to the verbatim clipboard text.

---

## 5. Walkthrough: Presentation Extension

Presentation extensions drive slide transitions, speaker notes, and progressive SVG element builds using standard `#metadata(...) <label>` markers.

They require `permissions = ["presentation.animate", "preview.svg"]` and `requires_renderer = "svg"`.

**`extension.toml`**

```toml
id = "simple-slides"
name = "Simple Slides"
version = "0.1.0"
api_version = 1
description = "Minimal cross-fade slide transitions with speaker notes."
permissions = ["presentation.animate", "preview.svg"]
requires_renderer = "svg"

[[settings]]
key = "duration_ms"
title = "Transition duration (ms)"
type = "number"
default = 320
min = 100
max = 1500
step = 20

[hooks]
slide_plan = "slide_plan"
transition = "transition"
animate_element = "animate_element"

[presentation]
metadata_labels = ["simple-slides"]
```

**`main.typ`**

```typst
#import "@typwriter/ext:0.1.0": css-num, setting, track, transition-spec

#let slide_plan(deck) = {
  let slides = deck.slides.map(s => {
    let notes = s.metadata
      .filter(m => type(m.value) == dictionary and m.value.at("kind", default: "") == "note")
      .map(m => str(m.value.at("text", default: "")))
      .join("\n\n")
    (
      page: s.page,
      notes: if notes == "" { none } else { notes },
      steps: 0,
      hidden_initially: (),
      step_targets: (),
      transition: "fade",
    )
  })
  (requires_svg: true, slides: slides)
}

#let transition(req) = {
  let dur = setting(req, "duration_ms", default: 320)
  let dx = if req.direction == "prev" { css-num(-12) } else { css-num(12) }
  transition-spec(
    outgoing: track(((opacity: 1), (opacity: 0)), duration: dur),
    incoming: track(
      (
        (opacity: 0, transform: "translateX(" + dx + "px)"),
        (opacity: 1, transform: "translateX(0px)"),
      ),
      duration: dur,
    ),
  )
}

#let animate_element(req) = ()
```

---

## 6. Adding Declarative Settings

Declare up to `32` settings in `extension.toml`. Typwriter automatically renders native controls in **Settings → Extensions → \<your extension\>** (switches, text inputs, sliders, segmented controls/selects) and passes the resolved values to every handler in `ctx.settings` (or `deck.settings` / `req.settings`).

```toml
[[settings]]
key = "auto_paste"
title = "Auto-convert on paste"
description = "Transform matching clipboard text automatically."
type = "bool"
default = true

[[settings]]
key = "prefix"
title = "Inserted prefix"
type = "string"
default = "NOTE: "

[[settings]]
key = "duration_ms"
title = "Duration (ms)"
type = "number"
default = 350
min = 50
max = 3000
step = 10

[[settings]]
key = "style"
title = "Output style"
type = "select"
default = "compact"
options = [
  { value = "compact", label = "Compact" },
  { value = "expanded", label = "Expanded" },
]
```

Always read settings with `setting(ctx, "key", default: ...)` from `@typwriter/ext:0.1.0` so handlers remain safe even if called with a minimal test context.

---

## 7. Common Typst Gotchas & Debugging

| Symptom | Cause & Fix |
|---|---|
| Red **"Invalid manifest"** card in Settings | Check the error message directly on the card. Validate against [`extension.schema.json`](./extension.schema.json). Common issues: uppercase `id`, unknown permission, or `select` setting missing `options`. |
| Handler returns error about `edits` / `slides` not being an array | In Typst, `(x)` is a parenthesized value, **not** a 1-element array. Use a trailing comma: `(x,)`. (Typwriter also forgives single-object values for `edits`, `slides`, `step_targets`, `morph`, and `animate_element`, but trailing commas are always best practice.) |
| CSS transform rejected or ignored | Typst formats negative numbers with Unicode minus `−` (`U+2212`). Wrap numeric values in `css-num(-100)` or stick to string literals like `"-100%"`. |
| Off-by-one edits with emojis or accented text | `ctx.selection.from` / `to` and all returned edit/cursor offsets are **UTF-8 byte offsets**, matching Typst's `str.len()`, `str.slice()`, and `regex.matches()`. Never assume characters == bytes. |
| Extension shows **"Quarantined"** | It timed out 3 times in a row (350 ms for passive hooks, 2000 ms for commands/`slide_plan`). Optimize hot loops or regexes, then click **Reload** or toggle it off/on in Settings. |
| Edits to `main.typ` in a **Workspace** extension don't take effect | Workspace extensions run from a pinned SHA-256 snapshot. Click **Reload** in Settings and re-trust the updated hash. |
| Edits to `extension.toml` don't appear | Manifests are only scanned on startup/reload. Click **Reload** in **Settings → Extensions**. |
