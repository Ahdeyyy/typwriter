---
name: typwriter-extension-author
description: Create, edit, debug, review, or package Typwriter desktop extensions (pure-functional Typst scripts + `extension.toml` manifest) for local use or GitHub distribution. Use whenever a user wants to build a Typwriter extension, command palette action, paste transform hook, presentation transition/animation extension, or prepare an extension repository for GitHub URL installation.
---

# Typwriter Extension Author

Typwriter extensions are **pure-functional Typst scripts** paired with a static `extension.toml` manifest, executed inside an isolated Typst sandbox (`ExtensionWorld`).

## Detailed References

Load these only when you need exact schemas or starter code:
- [`references/contracts.md`](references/contracts.md) — Exact `extension.toml` schema, permissions, `@typwriter/ext:0.1.0` SDK functions, hook I/O shapes, limits, and WAAPI allowlists.
- [`references/templates.md`](references/templates.md) — Copy-ready templates for Command, Paste Hook, Presentation extensions, and a GitHub repo `README.md`.

## Workflow

### 1. Clarify the extension type & scope

Determine which capabilities the extension needs:
- **Command** (`[[commands]]`) — adds Command Palette (`>`) actions. Permission: `editor.edit`.
- **Paste hook** (`[hooks].on_paste`) — transforms matching plain-text pastes. Permissions: `["editor.edit", "paste.transform"]`.
- **Presentation** (`[hooks].slide_plan`, `transition`, `animate_element`) — slide transitions, speaker notes, SVG element builds, Magic Move morphs. Permissions: `["presentation.animate", "preview.svg"]`, `requires_renderer = "svg"`.
- **Combined** — any subset of the above in one extension.

Ask the user only if an important design detail is missing (e.g. target syntax, desired settings, or whether it should live in a standalone GitHub repo vs. `<app_data_dir>/extensions/<id>/`).

### 2. Plan minimal `extension.toml`

- Pick a unique lowercase slug `id` matching `^[a-z0-9][a-z0-9_-]{0,47}$` (avoid `powertyp`, `latex-math`, and `markdown-typst` unless intentionally overriding a built-in).
- Set `api_version = 1`, SemVer `version` (start at `"0.1.0"`), `name`, `description`, `author`, and `entry = "main.typ"`.
- Request **only** the permissions actually used from the 4 allowed values: `editor.edit`, `paste.transform`, `presentation.animate`, `preview.svg`.
- Add declarative `[[settings]]` (`bool`, `string`, `number`, `select`) for anything users might want to toggle or tune.

### 3. Create the folder layout

For **GitHub distribution** (default when sharing): place `extension.toml` and `main.typ` at the repository root so users can point Typwriter at `https://github.com/<owner>/<repo>` (or use `extensions/<id>/` in a multi-extension repo):

```text
<repo-root>/
  extension.toml
  main.typ
  helpers.typ       # optional local modules imported via #import "helpers.typ": ...
  README.md
  LICENSE
```

For **local testing**:
- User extension: `<app_data_dir>/extensions/<id>/` (re-reads `.typ` on every invocation; reload only for `extension.toml` changes).
- Workspace extension: `<workspace>/.typwriter/extensions/<id>/` (requires **Trust** in Settings → Extensions; pinned to SHA-256 snapshot).

### 4. Write pure Typst handlers

Always import helpers from the built-in SDK instead of rewriting boilerplate:

```typst
#import "@typwriter/ext:0.1.0": *
```

#### Non-negotiable sandbox rules

- **No filesystem escape** — only files inside the extension folder can be imported.
- **No `@preview/*` packages** — only `@typwriter/ext:0.1.0` and declared peer extensions (`uses = ["<id>"]` → `@ext/<id>:0.1.0`, exposing only `[api].exports` when active & trusted) are allowed.
- **No WASM / `plugin`** — stripped from `global`, `std`, and `math`; `.wasm` and `\0asm` files are rejected.
- **No introspector or `context`** — handlers are pure functions transforming JSON-marshaled inputs to return dicts/arrays.
- **Stay fast** — `350 ms` timeout for `on_paste`, `transition`, and `animate_element`; `2000 ms` for commands and `slide_plan`. Three consecutive timeouts quarantine the extension.

#### Typst gotchas to avoid

1. **Trailing comma for 1-element arrays:** Write `(item,)`, never `(item)`.
2. **UTF-8 byte offsets:** `ctx.selection.from` / `to` and every returned `edit.from`, `edit.to`, and `cursor` are **UTF-8 byte offsets** matching `str.len()`, `str.slice()`, and `regex.matches()`. Typwriter translates to/from CodeMirror UTF-16 automatically.
3. **Unicode minus in CSS:** Typst renders negative numbers as `−` (`U+2212`). Always format signed numbers inside CSS transforms with `css-num(n)`.
4. **Defensive setting reads:** Always read settings via `setting(ctx, "key", default: ...)`.
5. **Respect `cursor_context` in `on_paste`:** Skip `"raw"`, `"comment"`, and `"string"` (and usually `"code"`) by returning `pass()`.
6. **Non-overlapping edits:** Never emit overlapping `(from, to)` ranges.
7. **Compositor-safe WAAPI properties only:** `opacity`, `transform`, `clipPath` (`clip-path`), `filter`, `transformOrigin` (`transform-origin`). No `url()`, `var()`, `expression()`, `attr()`, or `image-set()`.

### 5. Review & verify before finishing

Check every item:
- [ ] `extension.toml` has valid slugs, `api_version = 1`, exact handler names matching exported `#let` functions in `entry`, and only allowed permissions (`paste.transform` paired with `editor.edit`; `requires_renderer = "svg"` paired with `preview.svg`).
- [ ] Every `select` setting defines 1..=32 unique `{ value, label }` options; every `default` matches its `type`.
- [ ] No `@preview/*` imports, `.wasm` files, symlinks, or paths escaping the extension folder.
- [ ] Single-element arrays use trailing commas `(item,)`.
- [ ] `README.md` explains commands, settings, permissions, and GitHub installation (noting the repo URL).
- [ ] Provide clear instructions to test locally: place in `<app_data_dir>/extensions/<id>/` (via **Settings → Extensions → Open folder**) and click **Reload**.
