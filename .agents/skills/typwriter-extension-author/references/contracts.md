# Typwriter Extension Contracts (API v1)

## `extension.toml` Fields

No unknown fields allowed.

| Field | Type | Required | Default | Rule |
|---|---|---|---|---|
| `id` | string | yes | — | `^[a-z0-9][a-z0-9_-]{0,47}$` |
| `name` | string | yes | — | Non-empty |
| `version` | string | yes | — | Non-empty SemVer (e.g. `"0.1.0"`) |
| `api_version` | integer | no | `1` | Must be `1` |
| `description` | string | no | `""` | Summary for Settings |
| `author` | string | no | `""` | Author name/handle |
| `entry` | string | no | `"main.typ"` | Relative `.typ` path inside extension dir |
| `permissions` | string[] | no | `[]` | Unique subset of `["editor.edit", "paste.transform", "presentation.animate", "preview.svg"]` |
| `uses` | string[] | no | `[]` | Up to 16 unique peer extension slugs importable via `@ext/<id>:0.1.0` (no self/cycles; stubbed with `available: false` when inactive/untrusted) |
| `api` | `[api]` | no | `{}` | `{ exports?: string[] }` — up to 32 unique Typst identifiers exported to peers (`available`, `settings` reserved) |
| `requires_renderer` | `"png" \| "svg"` | no | `none` | Use `"svg"` + `"preview.svg"` for animated presentations |
| `commands` | `[[commands]]` | no | `[]` | `{ id, title, handler, description?, keywords?, default_shortcut?, when? }` |
| `hooks` | `[hooks]` | no | `{}` | `{ on_paste?, paste_priority?, slide_plan?, transition?, animate_element? }` (`paste_priority`: `-1000..=1000`, default `50`, lower runs first) |
| `presentation` | `[presentation]` | no | `{}` | `{ metadata_labels?: string[] }` (max 32 items, 1..64 chars) |
| `settings` | `[[settings]]` | no | `[]` | Max 32 items |

- `commands[].id`: `^[a-z0-9][a-z0-9_-]{0,47}$` (unique within extension)
- `commands[].handler` & `hooks.*`: `^[A-Za-z_][A-Za-z0-9_-]*$`
- `commands[].when`: `"typst-editor"` (default) | `"text-editor"` | `"always"`
- `commands[].default_shortcut`: max 64 printable ASCII chars (e.g. `"Mod-Shift-l"`)
- `settings[].key`: `^[a-z0-9][a-z0-9_-]{0,47}$` (unique)
- `settings[].type`: `"bool" | "string" | "number" | "select"` (`select` requires `options = [{ value, label }]`, 1..=32 unique values; `number` supports optional `min`, `max`, `step`; `default` must match `type`)

## `@typwriter/ext:0.1.0` SDK Exports

- `pass()` → `(handled: false)`
- `edit(from, to, insert)` → `(from: from, to: to, insert: insert)`
- `toast(message, level: "info")` → `level`: `"info" | "success" | "warning" | "error"`
- `replace-selection(ctx, text, toast: none, cursor: none)`
- `insert-at-cursor(ctx, text, toast: none, cursor: none)`
- `wrap-selection(ctx, before, after, toast: none)`
- `setting(ctx, key, default: none)`
- `css-num(n)` — ASCII `-` formatting for CSS transforms
- `track(keyframes, duration: 350, delay: 0, easing: "cubic-bezier(0.22, 1, 0.36, 1)", fill: "both")`
- `transition-spec(outgoing: none, incoming: none, morph: (), morph-duration: 450, morph-easing: "cubic-bezier(0.22, 1, 0.36, 1)")`
- `element-anim(target, keyframes, mode: "enter", duration: 360, delay: 0, easing: "cubic-bezier(0.22, 1, 0.36, 1)", fill: "both")`
- `to-int(val, fallback: 0)` / `to-str(val, fallback: "")`
- `pdfpc-note(val)` / `pdfpc-overlay(slide)`

## Command & `on_paste` I/O

**Input (`ctx`):**
```json
{
  "file_path": "doc.typ",
  "cursor_context": "prose | math-inline | math-block | code | string | raw | comment | unknown",
  "text": "...full document (commands only; omitted in on_paste)...",
  "paste_text": "...clipboard text (on_paste only)...",
  "selection": { "from": 0, "to": 5, "text": "hello" },
  "settings": {}
}
```
Offsets are **UTF-8 byte offsets**.

**Output:** dictionary or `none`.
- Full: `(handled: true, edits: ((from: 0, to: 5, insert: "hi"),), cursor: 2, toast: (level: "success", message: "Done"))`
- Shorthands: `(replace: "...")`, `(insert: "...")`, single dict `edits: (from: ..., to: ..., insert: ...)`
- Limits: max 500 edits, max 2 MiB inserted text, non-overlapping ranges, toast max 400 chars.

## Presentation Hook I/O

- `slide_plan(deck)`:
  - `deck`: `{ total_pages, slides: [{ page, width_pt, height_pt, headings, labels, metadata: [{ page, label, value, x_pt, y_pt }] }], settings }`
  - Metadata `Value::Content` is flattened to plain text; `Value::Duration` is converted to integer ms.
  - Returns `{ requires_svg, slides: [{ page, notes, steps, hidden_initially, step_targets: [{ target, step, mode }], has_enter_animations, transition }], warnings? }`
- `transition(req)`:
  - `req`: `{ from_slide, to_slide, direction: "next" | "prev", total_pages, deck_metadata, settings }`
  - Returns `none` or `{ outgoing?, incoming?, morph?: ["label"], morph_duration_ms?, morph_easing? }`
- `animate_element(req)`:
  - `req`: `{ slide, step, deck_metadata, settings }`
  - Returns `none`, a single spec, or array (max 64) of `{ target, mode: "enter" | "emphasis" | "exit", keyframes, duration_ms?, delay_ms?, easing?, fill? }`

## WAAPI & Runtime Limits

- Allowed CSS properties: `opacity`, `transform`, `clipPath` (`clip-path`), `filter`, `transformOrigin` (`transform-origin`).
- Keyframes per track: `1..=32`; `offset` finite in `0.0..=1.0`, non-decreasing.
- `duration`/`duration_ms`/`duration-ms`, `delay`/`delay_ms`/`delay-ms`: clamped to `0..=5000`.
- `fill`: `"none" | "forwards" | "backwards" | "both"` (default `"both"`).
- `easing`: `"linear" | "ease" | "ease-in" | "ease-out" | "ease-in-out" | "step-start" | "step-end" | cubic-bezier(x1, y1, x2, y2)`.
- CSS value chars: ASCII alphanumerics, space, `%`, `.`, `,`, `(`, `)`, `-`, `+` (max 256 chars, balanced parens; blocks `url(`, `expression(`, `var(`, `attr(`, `image-set(`).
- Timeouts: `2000 ms` (commands, `slide_plan`), `350 ms` (`on_paste`, `transition`, `animate_element`). Quarantine after 3 consecutive timeouts.
- Caps: 4 MiB JSON return, 2 MiB single file, 8 MiB / 256 files / depth 8 workspace snapshot, 8 concurrent workers.
