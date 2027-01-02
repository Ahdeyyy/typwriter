# Distributing Extensions on GitHub

Typwriter extensions are designed to be distributed directly as **GitHub repositories** — no central registry account, build step, or packaging pipeline required.

---

## 1. Repository Layout

The simplest layout places the extension directly at the repository root:

```text
https://github.com/<owner>/<repo>
├── extension.toml    # Required — manifest at repo root
├── main.typ          # Required — entry file matching `entry` in extension.toml
├── helpers.typ       # Optional — additional local .typ modules
├── README.md         # Recommended — features, screenshots, usage, settings
├── LICENSE           # Recommended — e.g. MIT or Apache-2.0
└── examples/         # Optional — sample .typ files users can open in Typwriter
```

If you keep multiple extensions in one monorepo, place each in its own subdirectory with its own `extension.toml`:

```text
https://github.com/<owner>/<repo>/tree/main/extensions/<id>
└── extensions/
    ├── my-first-ext/
    │   ├── extension.toml
    │   └── main.typ
    └── my-second-ext/
        ├── extension.toml
        └── main.typ
```

Keeping a **single extension per repository** is recommended because it gives users the cleanest URL to share and install (`https://github.com/<owner>/<repo>`).

---

## 2. How Users Install from a GitHub URL

### In the app (recommended)

1. Open **Settings → Extensions** and click **Install from GitHub…**.
2. Paste the public GitHub URL containing the extension:
   - Repository root: `https://github.com/<owner>/<repo>` (`.git` suffix also accepted)
   - Subdirectory / branch / tag: `https://github.com/<owner>/<repo>/tree/<ref>/<subdir>`
   - Direct manifest link: `https://github.com/<owner>/<repo>/blob/<ref>/<subdir>/extension.toml`
3. Choose the install location:
   - **Global (all projects)** — installs into `<app_data_dir>/extensions/<id>/` and activates immediately.
   - **Workspace (`.typwriter`)** — installs into `<workspace>/.typwriter/extensions/<id>/` and prompts for one-click **Trust** (SHA-256 pinned).
4. Check **Replace existing extension if the same ID is installed** when updating an already-installed extension.
5. Click **Install**. Typwriter downloads the files via the GitHub API, enforces all bundle limits (no `.wasm` / `\0asm`, max depth `8`, max `256` files, max `2 MiB` per file, max `8 MiB` total), validates `extension.toml`, writes the folder atomically, and reloads extensions automatically.

### Manual install (alternative)

1. Open **Settings → Extensions → Open folder** to reveal `<app_data_dir>/extensions/`.
2. Clone (or download & extract) the extension into a subfolder named after its `id`:

   ```bash
   cd "<app_data_dir>/extensions"
   git clone https://github.com/<owner>/<repo>.git <id>
   ```

   For a workspace-only extension, place it in `<workspace>/.typwriter/extensions/<id>/` instead, then click **Trust** in **Settings → Extensions**.
3. Click **Reload** in **Settings → Extensions** (or run `Reload extensions` from the Command Palette).

---

## 3. Versioning & Releases

- Keep `version` in `extension.toml` as valid SemVer (e.g. `"0.1.0"`, `"1.2.0"`).
- Tag matching releases on GitHub (e.g. `v0.1.0`) and write a short changelog in the GitHub release notes.
- Keep `api_version = 1` until Typwriter introduces a new manifest API version.
- Never commit `.wasm` binaries or dependencies on `@preview/*` packages — `ExtensionWorld` blocks them at runtime.

---

## 4. Recommended `README.md` for Extension Repos

Include:

- A one-sentence summary of what the extension does.
- Which commands, paste hooks, or presentation features it adds (plus any `default_shortcut`).
- Any `[[settings]]` users can configure in **Settings → Extensions**.
- Permissions requested and why (e.g. `editor.edit`, `paste.transform`, `presentation.animate`, `preview.svg`).
- Installation instructions with your GitHub repository URL.
- For presentation extensions, a minimal copy-pasteable Typst example.

Consider adding the `typwriter-extension` topic to your GitHub repository so other Typwriter users can discover it.

---

## 5. Pre-Publish Checklist

- [ ] `extension.toml` is valid against [`extension.schema.json`](./extension.schema.json).
- [ ] `id` is a unique lowercase slug (`^[a-z0-9][a-z0-9_-]{0,47}$`) and doesn't shadow `powertyp`, `latex-math`, or `markdown-typst` unless intentionally overriding a built-in.
- [ ] `permissions` lists only the capabilities the extension actually uses (`paste.transform` requires `editor.edit`; `requires_renderer = "svg"` requires `preview.svg`).
- [ ] `entry` points to an existing relative `.typ` file inside the extension folder (default `"main.typ"`).
- [ ] No `.wasm` files, symlinks, or `@preview/*` imports are included.
- [ ] Handlers stay well under the timeout budgets (`350 ms` for passive hooks, `2000 ms` for commands/`slide_plan`).
- [ ] Extension has been tested with **multi-byte Unicode / emoji** text if it manipulates offsets.
- [ ] `LICENSE` and `README.md` are present at the repo root.
