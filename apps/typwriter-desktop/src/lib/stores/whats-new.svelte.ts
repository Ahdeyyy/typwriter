// Post-update "What's New" state. Detects when the app launched on a newer
// version than the user last saw, resolves the release notes (from the local
// pre-update cache when updated in-app, otherwise via `get_release_notes`),
// and lets Settings reopen the current version's notes on demand.

import { getVersion } from "@tauri-apps/api/app";
import {
  getLastSeenVersion,
  getOnboardingCompleted,
  getReleaseNotes,
  setLastSeenVersion,
  type ReleaseNotes,
} from "#lib/ipc/commands.ts";
import { logError } from "#lib/logger.ts";
import {
  detectVersionChange,
  isPlaceholderReleaseBody,
  normalizeVersion,
  releaseUrlForVersion,
} from "#lib/release-notes.ts";

const PENDING_NOTES_KEY = "typwriter:pending-release-notes:v1";

interface CachedPendingNotes {
  version: string;
  notes: string;
  publishedAt: string | null;
}

function readPendingNotes(): CachedPendingNotes | null {
  if (typeof globalThis.localStorage === "undefined") return null;
  try {
    const raw = globalThis.localStorage.getItem(PENDING_NOTES_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as Partial<CachedPendingNotes>;
    if (typeof parsed.version !== "string" || typeof parsed.notes !== "string") return null;
    return {
      version: normalizeVersion(parsed.version),
      notes: parsed.notes.trim(),
      publishedAt: typeof parsed.publishedAt === "string" ? parsed.publishedAt : null,
    };
  } catch {
    return null;
  }
}

function clearPendingNotes() {
  if (typeof globalThis.localStorage === "undefined") return;
  try {
    globalThis.localStorage.removeItem(PENDING_NOTES_KEY);
  } catch {
    // ignore storage errors
  }
}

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

  /** Save release notes right before installing an update so the post-restart
   *  dialog renders immediately — even when the user restarts offline. */
  cachePendingNotes(version: string, notes: string | null, publishedAt?: string | null) {
    if (typeof globalThis.localStorage === "undefined") return;
    const clean = normalizeVersion(version);
    const trimmed = notes?.trim() ?? "";
    if (!clean || !trimmed) return;
    try {
      const payload: CachedPendingNotes = {
        version: clean,
        notes: trimmed,
        publishedAt: publishedAt ?? null,
      };
      globalThis.localStorage.setItem(PENDING_NOTES_KEY, JSON.stringify(payload));
    } catch {
      // non-fatal — post-update launch will fetch from GitHub instead
    }
  }

  /** Run once on main-window startup to surface release notes after an update. */
  async checkAfterLaunch() {
    if (this.#checked) return;
    this.#checked = true;

    let currentVersion: string;
    try {
      currentVersion = normalizeVersion(await getVersion());
    } catch (err) {
      logError("whatsNew: failed to read app version:", err);
      return;
    }
    if (!currentVersion) return;

    const [lastSeenRes, onboardingRes] = await Promise.all([
      getLastSeenVersion(),
      getOnboardingCompleted(),
    ]);

    const lastSeen = lastSeenRes.isOk() ? lastSeenRes.value : null;
    const isExistingUser = onboardingRes.isOk() && onboardingRes.value;
    const change = detectVersionChange(currentVersion, lastSeen, isExistingUser);

    if (change.kind === "fresh-install" || change.kind === "downgraded") {
      void setLastSeenVersion(change.to);
      return;
    }
    if (change.kind !== "updated") return;

    // Record immediately so a crash or forced quit won't repeatedly re-show it;
    // the user can always reopen the notes from Settings.
    void setLastSeenVersion(change.to);

    this.mode = "updated";
    this.version = change.to;
    this.fromVersion = change.from;
    this.open = true;

    await this.#loadNotes(change.to, { consumePendingCache: true });
  }

  /** Open the What's New dialog manually (e.g. from Settings › General). */
  async showForCurrentVersion(knownVersion?: string) {
    let target = knownVersion ? normalizeVersion(knownVersion) : "";
    if (!target) {
      try {
        target = normalizeVersion(await getVersion());
      } catch (err) {
        logError("whatsNew: failed to read app version:", err);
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
      const pending = readPendingNotes();
      if (pending && pending.version === version) {
        clearPendingNotes();
        if (!isPlaceholderReleaseBody(pending.notes, version)) {
          const resolved: ReleaseNotes = {
            version,
            title: null,
            body: pending.notes,
            publishedAt: pending.publishedAt,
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
        logError("whatsNew: failed to load release notes:", err);
        this.error = "Couldn't load release notes right now.";
        this.loading = false;
      },
    );
  }
}

export const whatsNew = new WhatsNewStore();
