# Typwriter

A Typst editor (desktop + mobile) + landing page, organized as a Turborepo monorepo managed with `bun`.

## Layout

```
apps/
  typwriter-desktop/   Tauri 2 desktop app (Windows, macOS, Linux) — the editor
  typwriter-mobile/    Tauri 2 Android app — standalone mobile editor
  typwriter-web/       SvelteKit landing page (download + marketing)
packages/
  eslint-config/       shared ESLint config
  typescript-config/   shared tsconfig presets
```

Each app has its own `AGENTS.md` with details specific to that app. `CLAUDE.md`
is a one-line `@AGENTS.md` import everywhere — put content in `AGENTS.md` only,
so the two can't drift.

## Tooling

- **Package manager:** `bun` (workspaces declared in root `package.json`)
- **Task runner:** `turbo` — `bun run dev`, `bun run build`, `bun run check-types` fan out across workspaces. `bun run lint` runs ESLint 10 in all three apps.
- **Formatter:** `prettier` at the root (`bun run format`). There is no prettier config, so `--write` reflows files to 80 columns — match surrounding style by hand instead of formatting files you didn't otherwise touch.

## Targets

- `typwriter-desktop` builds for Windows / macOS / Linux via Tauri 2. It is desktop-only: Android support moved to `typwriter-mobile`. Don't add mobile/SAF code paths to it.
- `typwriter-mobile` is the independent Android app (Tauri 2 + `tauri-plugin-android-fs` for SAF storage).
- `typwriter-web` is a static SvelteKit site whose only job is to advertise the app and link to GitHub releases.

## Release channels

- **Stable** (`publish.yml`, on push to `release`): versioned `typwriter-v*` release; the desktop updater reads `releases/latest/download/latest.json`.
- **Nightly** (`nightly.yml`, on push to `master`): a *separate app*, "Typwriter Nightly", that installs alongside stable. Each app's `src-tauri/tauri.nightly.conf.json` (identifier, name, nightly icons, updater endpoint) is merged in with `--config`, plus a per-run version (`<version>-nightly.<run>` while `typwriter-v<version>` is unreleased, or `<next patch>-nightly.<run>` once tagged) and Android `versionCode` from `.github/scripts/nightly.cjs`. Builds land on the rolling `nightly` prerelease; `latest.json` there is only swapped after every platform built. Stable files and configs are never touched by nightly — keep it that way.
- Nightly is a secondary `.typ` handler and never takes the default from stable: its association has its own name (Windows keys the ProgID on it), `rank: Alternate` (macOS), installer hooks that hand `.typ` back (`src-tauri/windows/nightly-file-association.nsh`), and a Linux `.desktop` template without `MimeType`. `.github/scripts/nightly.test.cjs` keeps these in sync.
- Nightly icons are the stable ones on a dark blue background: `app-icon-nightly.png` in each app, `src-tauri/icons-nightly/` (desktop, `bunx tauri icon app-icon-nightly.png -o src-tauri/icons-nightly`), and `src-tauri/android-icon-nightly/` (mobile, `bun run icons:nightly`). Redo them when the logo changes.

## Extension Documentation

Whenever you change how desktop extensions work (manifest schema, permissions, `@typwriter/ext:0.1.0` SDK, hooks, sandbox/limits, GitHub URL installer, or UI workflows), keep all three documentation surfaces in sync in the same change:

1. **Markdown docs:** `docs/extensions/` (and `docs/extensions/extension.schema.json`)
2. **Web app docs:** `apps/typwriter-web/src/routes/docs/extensions/`
3. **Agent skill:** `.agents/skills/typwriter-extension-author/` and its mirror `.claude/skills/typwriter-extension-author/`

Do not add automated tests trying to assert prose parity between the Markdown docs and the web app; update them directly when changing extension behavior.

