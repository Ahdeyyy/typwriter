# How Extensions Work

Typwriter's extension system runs **pure-functional Typst scripts** inside a dedicated, sandboxed `typst::World`. It intentionally avoids embedding a second scripting runtime (JavaScript/Lua/WASM) so extension authors can stay in Typst and Typwriter can enforce strong structural security guarantees.

```mermaid
flowchart LR
  Manifest["extension.toml"] --> Mgr["ExtensionManager"]
  Script["main.typ (+ helper .typ)"] --> World["ExtensionWorld (sandbox)"]
  SDK["@typwriter/ext:0.1.0"] --> World
  Mgr --> Worker["Worker thread (timeout + catch_unwind)"]
  Worker --> World
  Worker --> Validate["effects.rs validator"]
  Validate --> UI["CodeMirror / Presentation Stage"]
```

---

## 1. Static Manifest Discovery

Metadata, permissions, commands, hooks, and declarative settings live in `extension.toml` — separate from Typst code. Because everything is declared statically in TOML, Typwriter can:

- List installed extensions without evaluating any user code at startup.
- Display requested permissions in **Settings → Extensions** before an extension runs.
- Decide which extensions should handle a paste event or presentation hook up front.
- Surface invalid `extension.toml` files as red error cards with the exact parse/validation error message instead of silently skipping them.

---

## 2. Scopes & Precedence

Extensions are discovered from three scopes, ordered from lowest to highest priority:

| Scope | Location | Trust | Override rule |
|---|---|---|---|
| **Built-in** | Embedded in the app binary (`powertyp`, `latex-math`, `markdown-typst`) | Always trusted | Base layer |
| **User** | `<app_data_dir>/extensions/<id>/` | Always trusted | Overrides Built-in with the same `id` |
| **Workspace** | `<workspace>/.typwriter/extensions/<id>/` | Explicit user **Trust** required | Overrides User and Built-in with the same `id` |

- Within the same directory scope, folders are scanned in deterministic sorted order. If two folders declare the same `id`, the first one wins and the duplicate is ignored with a warning log.
- **Built-in overrides:** Clicking **Fork to user** in **Settings → Extensions** copies a built-in extension into `<app_data_dir>/extensions/<id>/`, where your edits automatically override the built-in version.
- **Live script iteration:** User extensions are backed by `ExtensionSource::Directory`, so Typwriter re-reads `main.typ` on every invocation. Edit `.typ` files and run the command again — no reload required. Only changes to `extension.toml` require clicking **Reload**.
- **In-memory caching:** Built-in and trusted workspace extensions are backed by `ExtensionSource::Memory`, which lazily caches the evaluated Typst module across invocations for fast repeat calls.

---

## 3. Workspace Trust & Snapshot Pinning

Workspace extensions come from arbitrary repositories (e.g., cloned project folders), so they are **never active by default**:

1. On discovery, Typwriter scans the workspace extension folder (ignoring symlinks) and computes a deterministic **SHA-256 hash** over every `(relative_path, file_bytes)` pair.
2. The extension appears in **Settings → Extensions** with a trust prompt showing its permissions and content hash.
3. When you click **Trust**, Typwriter re-hashes the directory to verify nothing changed since inspection, **snapshots the verified bytes into memory**, and stores the hash in `app_data.json` keyed by `<canonical_workspace>::<ext_id>`.
4. Subsequent evaluations run against the immutable in-memory snapshot — eliminating time-of-check/time-of-use (TOCTOU) disk mutation after trust.
5. If any file in the workspace extension changes later, the hash no longer matches and Typwriter requires re-trusting.

Limits enforced when snapshotting workspace extensions:

| Limit | Value |
|---|---|
| Max directory depth | `8` |
| Max files per extension | `256` |
| Max single file size | `2 MiB` |
| Max total bundle size | `8 MiB` |

---

## 4. The `ExtensionWorld` Sandbox

Every extension runs in an isolated `typst::World` (`apps/typwriter-desktop/src-tauri/src/extensions/world.rs`) that enforces these boundaries structurally:

- **Filesystem isolation:** Only files inside the extension's own bundle can be read. Directory roots are canonicalized and checked with `starts_with(root)` so `..` segments and symlinks cannot escape.
- **No Typst Universe / network packages:** `VirtualRoot::Package(_)` is denied for every package **except** the embedded virtual SDK `@typwriter/ext:0.1.0` and explicitly declared peer extensions `@ext/<id>:0.1.0`.
- **Secure extension-to-extension calls (`@ext/<id>:0.1.0`):** An extension can opt in to exporting pure helper functions via `[api].exports = [...]`, and a consumer can declare `uses = ["<id>"]` in its `extension.toml` (visible in Settings before trusting). Typwriter mounts `@ext/<id>:0.1.0` only when the peer is active, trusted, non-quarantined, and acyclic — exposing solely its declared exports, `available: true`, and its resolved `settings`. Disabled, untrusted, or missing peers resolve to a minimal stub (`available: false`, `settings: (:)`) so callers degrade gracefully without bypassing user opt-out or gaining extra permissions.
- **No WebAssembly plugins:** `plugin` is stripped from `global`, `std`, and `math` in the shared extension `Library`. In addition, `.wasm` file paths and any file starting with the `\0asm` magic header are rejected.
- **Zero system font scanning:** Extensions share a single static empty `FontStore` because they return data structures (edits, animations, plans), never rendered pages.
- **Pure evaluation:** Handlers run with `EmptyIntrospector` and `Context::none()` — they cannot inspect the user's filesystem, environment variables, or other documents beyond the JSON context passed in.

---

## 5. Worker Isolation, Timeouts & Quarantine

Extension calls run on dedicated worker threads (`ext-eval-<handler>`) so they never block Tauri's IPC/UI thread or Typwriter's `PreviewPipeline` compile worker:

- **Panic containment:** Evaluations run inside `catch_unwind`.
- **Bounded concurrency:** At most `8` concurrent extension worker threads can run at once (extra calls fail fast with `busy`).
- **Return payload cap:** Serialized JSON return values are capped at `4 MiB`.
- **Wall-clock timeouts:**
  - **2000 ms** for user-triggered commands and `slide_plan`
  - **350 ms** for passive hooks (`on_paste`, `transition`, `animate_element`)
- **Circuit-breaker quarantine:** After **3 consecutive timeouts**, the extension is automatically quarantined until the user explicitly reloads or re-enables it in **Settings → Extensions**. Switching workspaces does *not* silently un-quarantine a broken user extension.

---

## 6. Offset & Value Translation

### UTF-8 Byte Offsets vs. CodeMirror UTF-16 Offsets

Typst strings are **UTF-8 byte-indexed** (`str.len()`, `str.slice()`, `regex.matches()`), while CodeMirror uses **UTF-16 code units**. Typwriter handles the conversion transparently at the boundary:

- Before calling your handler, `ctx.selection.from` and `ctx.selection.to` are converted from UTF-16 to **UTF-8 byte offsets**.
- After your handler returns, every `edit.from`, `edit.to`, and `cursor` is translated back to UTF-16 before dispatching to CodeMirror.

Inside Typst code, always treat all indices as standard Typst UTF-8 byte offsets.

### Effect Validation

Before edits touch CodeMirror, `effects.rs` validates:

- At most `500` edits per call, and at most `2 MiB` total inserted text.
- `to >= from` for every edit.
- No overlapping edit ranges (preventing CodeMirror `RangeError`).
- Toast messages are truncated to `400` characters and clamped to `"info" | "success" | "warning" | "error"`.

### Composable Paste Pipeline & Safe Abort

Multiple active `on_paste` extensions run in sequence as a **pipeline** rather than blocking one another. Each stage receives the previous stage's transformed `paste_text` and a `transformed_by` list of earlier extension IDs; returning `stop: true` ends the pipeline early. Users can customize the run order in **Settings → Extensions → Paste pipeline order** (defaulting to `hooks.paste_priority`, lower runs first).

For `on_paste` hooks, Typwriter snapshots the CodeMirror document and selection before invoking the pipeline. If the user types or moves the cursor while hooks are running, the paste result is cleanly aborted instead of applying stale edits.

When the paste pipeline produces a single replacement edit and shows a toast, Typwriter automatically attaches a **Keep raw** action button to the toast that swaps the transformed output back to the verbatim clipboard text.

---

## 7. Presentation Pipeline

Presentation extensions (`permissions = ["presentation.animate", "preview.svg"]`, `requires_renderer = "svg"`) inspect a compiled document's read-only `DeckSnapshot`:

- **Single active presentation extension:** Typwriter picks the single highest-priority active presentation extension (`Workspace > User > Builtin`) so `slide_plan`, `transition`, and `animate_element` always come from one coherent extension.
- **Cached `DeckSnapshot`:** Extracted once per compiled `PagedDocument` revision (keyed by weak `Arc` pointer + `metadata_labels`), so stepping through animations or slide transitions never re-walks the frame tree.
- **Metadata flattening:** `#metadata(...) <label>` values convert `Value::Content` to plain text and `Value::Duration` (e.g. `400ms`) to integer milliseconds, so deck authors can write idiomatic Typst `[content]` blocks and durations.
- **SVG auto-switching:** When presenting a deck whose `slide_plan` returns `requires_svg: true`, Typwriter temporarily overrides the preview renderer to SVG so `<g data-typst-label="...">` groups are crisp and directly animatable.
- **Strict WAAPI validation:** Keyframes may only animate compositor-safe properties (`opacity`, `transform`, `clipPath` / `clip-path`, `filter`, `transformOrigin` / `transform-origin`). Dangerous CSS functions (`url()`, `expression()`, `var()`, `attr()`, `image-set()`) and disallowed characters are rejected. Durations are clamped to `0..=5000 ms`, and Typst's Unicode minus `−` (U+2212) is normalized to ASCII `-`.
- **Cross-window sync:** The active reveal step (`slideStep`) is synchronized across the presenter console and audience stage windows.
