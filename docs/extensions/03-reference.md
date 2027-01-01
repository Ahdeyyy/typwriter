# API & Manifest Reference

This document mirrors the exact validation logic in `apps/typwriter-desktop/src-tauri/src/extensions/`. For editor autocomplete and automated validation of `extension.toml`, use [`extension.schema.json`](./extension.schema.json).

---

## 1. `extension.toml` Manifest

`additionalProperties` is disallowed in the schema.

| Field | Type | Required | Default | Rules |
|---|---|---|---|---|
| `id` | string | yes | — | Slug matching `^[a-z0-9][a-z0-9_-]{0,47}$` |
| `name` | string | yes | — | Non-empty display name |
| `version` | string | yes | — | Non-empty SemVer string (e.g. `"0.1.0"`) |
| `api_version` | integer | no | `1` | Must be `1` |
| `description` | string | no | `""` | Short summary shown in Settings |
| `author` | string | no | `""` | Author name or handle |
| `entry` | string | no | `"main.typ"` | Relative `.typ` path inside the extension folder (no leading `/` or `..`) |
| `permissions` | string[] | no | `[]` | Unique subset of the 4 allowed permissions below |
| `uses` | string[] | no | `[]` | Up to `16` unique peer extension IDs importable via `@ext/<id>:0.1.0` (no self-dependency) |
| `api` | table | no | `{}` | `[api]` public export table (`exports = [...]`, up to `32` Typst identifiers) |
| `requires_renderer` | `"png" \| "svg"` | no | `none` | Set `"svg"` with `"preview.svg"` for animated presentations |
| `commands` | array | no | `[]` | `[[commands]]` entries |
| `hooks` | table | no | `{}` | `[hooks]` handler names |
| `presentation` | table | no | `{}` | `[presentation]` options |
| `settings` | array | no | `[]` | Up to `32` `[[settings]]` entries |

### Permissions

| Permission | Grants |
|---|---|
| `editor.edit` | Returning text `edits` (or `replace` / `insert` shorthands) from commands or `on_paste`. |
| `paste.transform` | Running the `on_paste` hook on plain-text paste (must be paired with `editor.edit`). |
| `presentation.animate` | Running `slide_plan`, `transition`, and `animate_element` hooks. |
| `preview.svg` | Requesting SVG rendering in presentation mode (paired with `requires_renderer = "svg"`). |

### `[[commands]]`

| Field | Type | Required | Default | Rules |
|---|---|---|---|---|
| `id` | string | yes | — | Unique slug `^[a-z0-9][a-z0-9_-]{0,47}$` (namespaced as `ext.<ext_id>.<id>`) |
| `title` | string | yes | — | Non-empty Command Palette label |
| `handler` | string | yes | — | Exported Typst function identifier (`^[A-Za-z_][A-Za-z0-9_-]*$`) |
| `description` | string | no | `none` | Optional subtitle / search text |
| `keywords` | string[] | no | `[]` | Extra Command Palette search terms |
| `default_shortcut` | string | no | `none` | Optional CodeMirror chord (max 64 printable ASCII chars, e.g. `"Mod-Shift-l"`) |
| `when` | string | no | `"typst-editor"` | `"typst-editor" \| "text-editor" \| "always"` |

### `[hooks]`

| Field | Signature | Timeout |
|---|---|---|
| `on_paste` | `(ctx) => effect \| none` (runs in composable pipeline; `stop: true` halts downstream stages) | 350 ms / stage (1000 ms total) |
| `paste_priority` | optional integer `-1000..=1000` (default `50`; lower runs earlier unless reordered in Settings) | — |
| `slide_plan` | `(deck) => plan \| none` | 2000 ms |
| `transition` | `(req) => transition_spec \| none` | 350 ms |
| `animate_element` | `(req) => array<element_anim> \| element_anim \| none` | 350 ms |

### `[api]` & `uses` (Cross-Extension Calls)

Extensions can compose safely through the `@ext/<id>:0.1.0` virtual package namespace:

- **Provider (`[api]`):** Declare `exports = ["fn_a", "fn_b"]` (up to `32` unique Typst identifiers; `"available"` and `"settings"` are reserved). Only listed symbols are exposed.
- **Consumer (`uses`):** Declare `uses = ["peer-id"]` (up to `16` unique slugs; no self-reference or cycles) and import `#import "@ext/peer-id:0.1.0" as peer`.
- **Availability:** When the peer is active, trusted, and not quarantined, `peer.available` is `true`, `peer.settings` holds its resolved settings dictionary, and every declared export is callable. Otherwise, `peer.available` is `false` and `peer.settings` is `(:)`.

### `[presentation]`

| Field | Type | Default | Rules |
|---|---|---|---|
| `metadata_labels` | string[] | `[]` | Up to `32` `#metadata(...) <label>` names (1..64 chars each). Empty = forward all labeled metadata. |

### `[[settings]]`

| Field | Type | Required | Rules |
|---|---|---|---|
| `key` | string | yes | Unique slug `^[a-z0-9][a-z0-9_-]{0,47}$` |
| `title` | string | yes | Non-empty label |
| `description` | string | no | Optional helper text |
| `type` | string | yes | `"bool" \| "string" \| "number" \| "select"` |
| `default` | any | yes | Must match `type` |
| `options` | array | `select` only | `1..=32` objects of `{ value, label }` (unique non-empty `value`) |
| `min`, `max`, `step` | number | no | Finite bounds for `number` (`min <= max`; user values are clamped) |

String settings are truncated to `512` characters.

---

## 2. Built-in SDK (`@typwriter/ext:0.1.0`)

Import inside any extension with `#import "@typwriter/ext:0.1.0": *`.

### Editor effect builders

- `pass()` → `(handled: false)`
- `edit(from, to, insert)` → `(from: from, to: to, insert: insert)` (UTF-8 byte offsets)
- `toast(message, level: "info")` → `(level: level, message: str(message))` (`"info" | "success" | "warning" | "error"`)
- `replace-selection(ctx, text, toast: none, cursor: none)` → replaces `ctx.selection.from..ctx.selection.to`
- `insert-at-cursor(ctx, text, toast: none, cursor: none)` → inserts at `ctx.selection.to`
- `wrap-selection(ctx, before, after, toast: none)` → wraps selection, or places caret between `before` and `after` if empty
- `setting(ctx, key, default: none)` → safely reads `ctx.settings.at(key)` with fallback

### Animation helpers

- `css-num(n)` → formats signed numbers with ASCII `-` (avoids Typst's Unicode `−`)
- `track(keyframes, duration: 350, delay: 0, easing: "cubic-bezier(0.22, 1, 0.36, 1)", fill: "both")`
- `transition-spec(outgoing: none, incoming: none, morph: (), morph-duration: 450, morph-easing: "cubic-bezier(0.22, 1, 0.36, 1)")`
- `element-anim(target, keyframes, mode: "enter", duration: 360, delay: 0, easing: "cubic-bezier(0.22, 1, 0.36, 1)", fill: "both")`

### Presentation metadata helpers

- `to-int(val, fallback: 0)` / `to-str(val, fallback: "")` — defensive coercions
- `pdfpc-note(val)` — extracts Touying / Polylux `<pdfpc>` speaker note string or `none`
- `pdfpc-overlay(slide)` — returns `(logical: int | none, overlay: int | none)` from `<pdfpc>` metadata

---

## 3. Editor Command & `on_paste` Contracts

### Input (`ctx`)

```json
{
  "file_path": "chapter1.typ",
  "cursor_context": "prose",
  "text": "...full document (commands only; omitted in on_paste)...",
  "paste_text": "...clipboard text (or previous stage's output in on_paste)...",
  "transformed_by": ["markdown-typst"],
  "selection": { "from": 12, "to": 24, "text": "selected text" },
  "settings": { "my_key": true }
}
```

Possible `cursor_context` values: `"prose"`, `"math-inline"`, `"math-block"`, `"code"`, `"string"`, `"raw"`, `"comment"`, `"unknown"`.

### Return value (dictionary or `none`)

```typst
(
  handled: true,
  edits: ((from: 0, to: 5, insert: "hello"),),
  cursor: 5, // optional; defaults to end of single edit
  toast: (level: "success", message: "Done"), // or a plain string
)
```

Supported shorthands:
- `(replace: "new text")` (or `replace_selection` / `replace-selection`) — replaces `ctx.selection.from..ctx.selection.to`
- `(insert: "text")` — inserts at `ctx.selection.to`
- `edits: (from: 0, to: 5, insert: "hi")` — single edit dict accepted without trailing comma

Limits: max `500` edits, max `2 MiB` inserted text, non-overlapping ranges, `toast` max `400` chars.

---

## 4. Presentation Hook Contracts

### `slide_plan(deck)`

Input `deck`:

```json
{
  "total_pages": 3,
  "slides": [
    {
      "page": 0,
      "width_pt": 720.0,
      "height_pt": 405.0,
      "headings": ["Intro"],
      "labels": ["tw-morph-title", "bullet-1"],
      "metadata": [
        { "page": 0, "label": "powertyp", "value": {}, "x_pt": 0.0, "y_pt": 0.0 }
      ]
    }
  ],
  "settings": {}
}
```

Return:

```json
{
  "requires_svg": true,
  "slides": [
    {
      "page": 0,
      "notes": "Speaker note text",
      "steps": 2,
      "hidden_initially": ["bullet-1"],
      "step_targets": [{ "target": "bullet-1", "step": 1, "mode": "enter" }],
      "has_enter_animations": false,
      "transition": "fade"
    }
  ],
  "warnings": ["Optional warning string"]
}
```

Notes: `steps` is clamped to `0..=64`; `notes` max `16 KiB`; `warnings` max `16` items (`400` chars each).

### `transition(req)`

Input `req`: `{ from_slide, to_slide, direction: "next" | "prev", total_pages, deck_metadata, settings }`.

Return `none` or:

```json
{
  "outgoing": { "keyframes": [...], "duration_ms": 380, "delay_ms": 0, "easing": "ease-out", "fill": "both" },
  "incoming": { "keyframes": [...], "duration_ms": 380, "delay_ms": 0, "easing": "ease-out", "fill": "both" },
  "morph": ["label-a"],
  "morph_duration_ms": 450,
  "morph_easing": "cubic-bezier(0.22, 1, 0.36, 1)"
}
```

Also accepts `morph_labels` / `morph-labels`, `morph_duration` / `morph-duration` / `morph-duration-ms`, `morph-easing`.

### `animate_element(req)`

Input `req`: `{ slide, step, deck_metadata, settings }`.

Return `none`, a single entry, or an array (max `64` items) of:

```json
{
  "target": "bullet-1",
  "mode": "enter",
  "keyframes": [{ "opacity": 0, "transform": "translateY(16px)" }, { "opacity": 1, "transform": "translateY(0px)" }],
  "duration_ms": 360,
  "delay_ms": 0,
  "easing": "cubic-bezier(0.22, 1, 0.36, 1)",
  "fill": "both"
}
```

`mode`: `"enter"` (default), `"emphasis"`, or `"exit"`.

### WAAPI Track & CSS Rules

- **Allowed properties:** `opacity`, `transform`, `clipPath` (or `clip-path`), `filter`, `transformOrigin` (or `transform-origin`).
- **Keyframes per track:** `1..=32`. Optional `offset` must be finite, in `0.0..=1.0`, and non-decreasing.
- **Timing:** `duration` / `duration_ms` / `duration-ms` and `delay` / `delay_ms` / `delay-ms` clamped to `0..=5000 ms`.
- **Fill:** `"none" | "forwards" | "backwards" | "both"` (default `"both"`).
- **Easing:** `"linear"`, `"ease"`, `"ease-in"`, `"ease-out"`, `"ease-in-out"`, `"step-start"`, `"step-end"`, or `cubic-bezier(x1, y1, x2, y2)`.
- **CSS value safety:** Max `256` chars; only ASCII alphanumerics, space, `%`, `.`, `,`, `(`, `)`, `-`, `+`. Balanced parentheses required. `url(`, `expression(`, `var(`, `attr(`, and `image-set(` are blocked. Unicode minus `−` is normalized to `-`.

---

## 5. Runtime Limits Summary

| Limit | Value |
|---|---|
| `api_version` | `1` |
| Command / `slide_plan` timeout | `2000 ms` |
| `on_paste` / `transition` / `animate_element` timeout | `350 ms` |
| Consecutive timeouts before quarantine | `3` |
| Max concurrent extension worker threads | `8` |
| Max return JSON payload | `4 MiB` |
| Max single file size inside extension bundle | `2 MiB` |
| Max workspace snapshot files / depth / total bytes | `256` files / depth `8` / `8 MiB` |
| Max edits / total inserted bytes per call | `500` edits / `2 MiB` |
| Max settings per extension | `32` |
| Max `presentation.metadata_labels` | `32` |
