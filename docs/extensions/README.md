# Typwriter Extensions

Typwriter extensions are **pure-functional Typst scripts** paired with a static `extension.toml` manifest. They run inside an isolated Typst sandbox (`ExtensionWorld`) with no filesystem escape, no network access, no WebAssembly plugins, and strict timeouts — so they are fast to author, easy to distribute on GitHub, and safe to share inside workspaces.

## Guides

| Guide | What it covers |
|---|---|
| [How Extensions Work](./01-how-extensions-work.md) | Architecture, `ExtensionWorld` sandbox, scopes & precedence, Workspace Trust, timeouts, quarantine, UTF-8/UTF-16 offsets, and the presentation SVG pipeline. |
| [Creating Extensions](./02-creating-extensions.md) | Step-by-step walkthroughs for editor commands, context-aware paste hooks, presentation extensions, declarative settings, multi-file modules, and debugging. |
| [API & Manifest Reference](./03-reference.md) | Exact `extension.toml` fields, permissions, `@typwriter/ext:0.1.0` SDK helpers, hook I/O contracts, validation limits, and WAAPI keyframe allowlists. |
| [Distributing on GitHub](./04-distributing-on-github.md) | Repository layout, versioning, security checklist, and installing extensions from a GitHub URL (Global or Workspace). |
| [Manifest JSON Schema](./extension.schema.json) | Machine-readable JSON Schema (`draft-2020-12`) for validating `extension.toml`. |

## Authoring with an AI Agent

This repository ships an Agent Skill for creating, debugging, and packaging Typwriter extensions:

- **Cross-agent path:** [`.agents/skills/typwriter-extension-author/SKILL.md`](../../.agents/skills/typwriter-extension-author/SKILL.md)
- **Claude Code path:** [`.claude/skills/typwriter-extension-author/SKILL.md`](../../.claude/skills/typwriter-extension-author/SKILL.md)

The skill encodes the manifest schema, sandbox constraints, `@typwriter/ext:0.1.0` SDK, Typst-specific gotchas (UTF-8 byte offsets, trailing commas for 1-element tuples, ASCII minus signs in CSS), and GitHub distribution conventions.

## Quickstart (2 minutes)

### Option A — In the app (recommended)

1. Open **Settings → Extensions** and click **New extension…**.
2. Pick a template (**Command**, **Paste hook**, or **Presentation**) and a scope (**User** or **Workspace**).
3. Typwriter writes `extension.toml` and `main.typ`, loads the extension immediately, and reveals the entry file so you can edit it right away.

- **User extensions** live in `<app_data_dir>/extensions/<id>/`. Edits to `.typ` files take effect on the next invocation; click **Reload** only after changing `extension.toml`.
- **Workspace extensions** live in `<workspace>/.typwriter/extensions/<id>/`, require one-click **Trust** in Settings (pinned to their SHA-256 content hash), and override user or built-in extensions with the same `id`.

### Option B — By hand

Create `<app_data_dir>/extensions/shout/extension.toml`:

```toml
id = "shout"
name = "Shout Selection"
version = "0.1.0"
api_version = 1
description = "Uppercase the selected text."
permissions = ["editor.edit"]

[[commands]]
id = "uppercase"
title = "Shout: Uppercase selection"
when = "typst-editor"
handler = "on_uppercase"
```

Create `<app_data_dir>/extensions/shout/main.typ`:

```typst
#import "@typwriter/ext:0.1.0": replace-selection, toast

#let on_uppercase(ctx) = {
  if ctx.selection.text.trim() == "" {
    return (handled: true, toast: toast("Select some text first.", level: "warning"))
  }
  replace-selection(
    ctx,
    upper(ctx.selection.text),
    toast: toast("Done!", level: "success"),
  )
}
```

Click **Reload** in **Settings → Extensions** (or run `Reload extensions` from the Command Palette).

## Built-in Extensions

Typwriter ships three built-in extensions that exercise the exact same sandbox and validation pipeline as third-party extensions. You can inspect their source or click **Fork to user** in **Settings → Extensions** to study or customize them:

- **PowerTyp (`powertyp`)** — PowerPoint-style slide transitions (`fade`, `push-left`, `push-right`, `slide-up`, `zoom`, `wipe`), auto-stepped SVG element builds (`#reveal`, `#emphasis`, `#exit`), Magic Move (`#morph`), and speaker notes (including Touying/Polylux `<pdfpc>` support). Keeps `.typ` files 100% standard Typst for clean PDF export.
- **LaTeX Math <-> Typst (`latex-math`)** — Bidirectional conversion via commands (`Mod-Shift-L` for LaTeX → Typst) and context-aware paste transform with a one-click **Keep raw** undo button on the toast. Exports `convert_latex`, `convert_typst_to_latex`, and `convert_latex_with_settings` via `[api]` for peer extensions.
- **Markdown -> Typst (`markdown-typst`)** — Converts Markdown headings, emphasis, lists, links, images, fenced code blocks, blockquotes, GFM tables, and footnotes into idiomatic Typst via commands (`Mod-Shift-M` for selection, plus full-document conversion) and context-aware paste transform with a one-click **Keep raw** undo button on the toast. Uses `@ext/latex-math:0.1.0` to also convert embedded LaTeX equations whenever `latex-math` is enabled.
