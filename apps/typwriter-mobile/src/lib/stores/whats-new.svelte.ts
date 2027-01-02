// Post-update "What's New" state. Detects when the app launched on a newer
// version than the user last saw, resolves release notes from the pre-download
// cache or `get_release_notes`, and lets Settings reopen the current version's
// changelog on demand.

import { getVersion } from "@tauri-apps/api/app";
import { getReleaseNotes } from "#lib/ipc/commands.ts";
import type { ReleaseNotes } from "#lib/ipc/types.ts";
import {
  detectVersionChange,
  isPlaceholderReleaseBody,
  normalizeVersion,
  releaseUrlForVersion,
} from "#lib/release-notes.ts";
import { settings } from "./settings.svelte.ts";

class WhatsNewStore {
  open = $state(false);
  mode = $state<"updated" | "manual">("manual");
  version = $state("");
  fromVersion = $state<string | null>(null);
  notes = $state<ReleaseNotes | null>(null);
  loading = $state(false);
  error = $state<string | null>(null);

  #checked = false;
  #requestSeq = 0;
  #cache = new Map<string, ReleaseNotes>();

  /** Run once on app startup (after `settings.init()`) to surface release
   *  notes when the user launches an updated version. */
  async checkAfterLaunch() {
    if (this.#checked) return;
    this.#checked = true;

    await settings.init();

    let currentVersion: string;
    try {
      currentVersion = normalizeVersion(await getVersion());
    } catch (err) {
      console.error("whatsNew: failed to read app version", err);
      return;
    }
    if (!currentVersion) return;

    const change = detectVersionChange(
      currentVersion,
      settings.lastSeenVersion,
      settings.hadSavedSettings,
    );

    if (change.kind === "fresh-install" || change.kind === "downgraded") {
      settings.setLastSeenVersion(change.to);
      return;
    }
    if (change.kind !== "updated") return;

    settings.setLastSeenVersion(change.to);

    this.mode = "updated";
    this.version = change.to;
    this.fromVersion = change.from;
    this.open = true;

    await this.#loadNotes(change.to, { consumePendingCache: true });
  }

  /** Open the What's New sheet manually from Settings. */
  async showForCurrentVersion(knownVersion?: string) {
    let target = knownVersion ? normalizeVersion(knownVersion) : "";
    if (!target) {
      try {
        target = normalizeVersion(await getVersion());
      } catch (err) {
        console.error("whatsNew: failed to read app version", err);
        return;
      }
    }
    if (!target) return;

    this.mode = "manual";
    this.version = target;
    this.fromVersion = null;
    this.open = true;

    await this.#loadNotes(target, { consumePendingCache: false });
  }

  async retry() {
    if (!this.version) return;
    this.#cache.delete(this.version);
    await this.#loadNotes(this.version, { consumePendingCache: false });
  }

  dismiss() {
    this.open = false;
  }

  async #loadNotes(version: string, options: { consumePendingCache: boolean }) {
    const seq = ++this.#requestSeq;
    this.error = null;

    if (options.consumePendingCache) {
      const pending = settings.pendingReleaseNotes;
      if (pending && normalizeVersion(pending.version) === version) {
        settings.setPendingReleaseNotes(null);
        if (!isPlaceholderReleaseBody(pending.notes, version)) {
          const resolved: ReleaseNotes = {
            version,
            title: null,
            body: pending.notes.trim(),
            publishedAt: pending.publishedAt ?? null,
            url: releaseUrlForVersion(version),
            isNightly: version.includes("-nightly."),
          };
          this.#cache.set(version, resolved);
          this.notes = resolved;
          this.loading = false;
          return;
        }
      }
    }

    const cached = this.#cache.get(version);
    if (cached) {
      this.notes = cached;
      this.loading = false;
      return;
    }

    this.notes = null;
    this.loading = true;

    const result = await getReleaseNotes(version);
    if (seq !== this.#requestSeq) return;

    result.match(
      (fetched) => {
        this.#cache.set(version, fetched);
        this.notes = fetched;
        this.loading = false;
      },
      (err) => {
        console.error("whatsNew: failed to load release notes", err);
        this.error = "Couldn't load release notes right now.";
        this.loading = false;
      },
    );
  }
}

export const whatsNew = new WhatsNewStore();
