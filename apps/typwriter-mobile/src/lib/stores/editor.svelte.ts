// Single open document. Keystrokes never cross IPC — they stay in CodeMirror.
// `flush()` is the only writer: it runs on the autosave timer, on blur, on
// preview-open, on file switch, on leaving the editor, and on app backgrounding.

import { ResultAsync, errAsync, okAsync } from "neverthrow";
import type { EditorView } from "@codemirror/view";
import * as ipc from "#lib/ipc/commands.ts";
import type { WorkspaceFileChange } from "#lib/ipc/types.ts";
import { basename, remapPath } from "#lib/paths.ts";
import { minimalChange } from "#lib/editor/minimal-change.ts";
import { settings } from "./settings.svelte";
import { compileStore } from "./compile.svelte";

export type FileKind = "text" | "image" | "unsupported";

/** Debounce before a live diagnostics compile (after typing pauses). */
const LIVE_COMPILE_MS = 400;

class EditorStore {
  relPath = $state<string | null>(null);
  fileKind = $state<FileKind | null>(null);
  imageDataUrl = $state<string | null>(null);
  dirty = $state(false);
  saving = $state(false);
  saveError = $state<string | null>(null);
  /** The active file was rewritten on disk while this buffer had unsaved edits.
   *  The buffer is untouched — the user picks between it and disk (see
   *  `reloadActiveFromDisk` / `keepMyChanges`). Cleared by any load or save. */
  externallyChanged = $state(false);
  loading = $state(false);

  /** Open editor tabs (workspace-relative file paths), Obsidian-style. */
  tabs = $state.raw<string[]>([]);
  /** True when the active tab is an empty "new tab" (no file selected yet). */
  newTabOpen = $state(false);

  /** Text most recently loaded from disk; the editor screen seeds CM with it. */
  loadedText = $state("");
  /** Incremented whenever a new file is loaded into the editor (drives in-place
   *  EditorView state swaps without destroying and recreating the view). */
  docLoadSeq = $state(0);
  /** Set by the screen component once the EditorView exists. */
  view = $state.raw<EditorView | null>(null);

  /** Caret to place once the restored file's text reaches CodeMirror (UTF-16
   *  code units), tagged with the file it belongs to. Set by `seedTabs` on
   *  workspace open and consumed by the editor host — deliberately not
   *  reactive: it's a one-shot hand-off, not rendered state. */
  private pendingCursor: { relPath: string; offset: number } | null = null;
  /** Whether `pendingCursor` may be claimed yet. The editor host is mounted
   *  inside the screen's loading branch, so it mounts once against the *old*
   *  buffer before `loadFile` flips `loading`, and again once the new text has
   *  landed. Only that second mount may take the caret — otherwise the restore
   *  is spent on a document that is about to be replaced. */
  private pendingCursorReady = false;

  private saveTimer: ReturnType<typeof setTimeout> | null = null;
  private liveTimer: ReturnType<typeof setTimeout> | null = null;
  private tabsTimer: ReturnType<typeof setTimeout> | null = null;
  private inflight: ResultAsync<void, string> | null = null;
  private overwriteOnNextSave = false;
  /** Suppresses the dirty flag while we replace the doc programmatically. */
  private suppressChange = false;
  private loadRequest = 0;
  private editVersion = 0;
  // Saves can finish after the screen has unmounted its CodeMirror view.
  // Retain the latest immutable CM Text rope (O(1) ref, no per-keystroke
  // toString flattening) plus fallback string so coalesced saves still drain.
  private lastDoc: EditorView["state"]["doc"] | null = null;
  private buffer = "";
  private documentVersion = 0;

  /** Precomputed set of basenames shared by 2+ open tabs for O(1) tabLabel. */
  private duplicateBasenames = $derived.by(() => {
    // Ephemeral lookup tables built inside $derived.by — never mutated externally.
    // eslint-disable-next-line svelte/prefer-svelte-reactivity
    const counts = new Map<string, number>();
    for (const tab of this.tabs) {
      const name = basename(tab);
      counts.set(name, (counts.get(name) ?? 0) + 1);
    }
    // eslint-disable-next-line svelte/prefer-svelte-reactivity
    const dupes = new Set<string>();
    for (const [name, count] of counts) {
      if (count > 1) dupes.add(name);
    }
    return dupes;
  });

  /** Run a programmatic CM mutation (e.g. loading a file) without marking the
   *  buffer dirty — `setState`/`dispatch` fire the updateListener synchronously. */
  programmatic(fn: () => void) {
    this.suppressChange = true;
    try {
      fn();
    } finally {
      this.suppressChange = false;
    }
  }

  /** Derived display name (last path segment) for the top bar. */
  get fileName(): string | null {
    if (!this.relPath) return null;
    return basename(this.relPath);
  }

  /**
   * Title for the top bar: the file's basename, disambiguated by a parent-folder
   * prefix when another open tab shares the same basename (the scheme the desktop
   * tab bar uses). Null on an empty new tab.
   */
  get displayName(): string | null {
    if (this.newTabOpen || !this.relPath) return null;
    return this.tabLabel(this.relPath);
  }

  /** Label for any open tab, disambiguated the same way as `displayName`. */
  tabLabel(relPath: string): string {
    const name = basename(relPath);
    if (!this.duplicateBasenames.has(name)) return name;
    const parts = relPath.split("/");
    return parts.length > 1 ? `${parts[parts.length - 2]}/${name}` : name;
  }

  loadFile(relPath: string): ResultAsync<void, string> {
    const request = ++this.loadRequest;
    return this.flush().andThen(() => {
      if (request !== this.loadRequest) return okAsync(undefined);
      // Keep the previous identity until the read succeeds. The host unmounts
      // while loading, so also retain the saved text for a failed switch.
      if (this.fileKind === "text") {
        this.buffer = this.view?.state.doc.toString() ?? this.lastDoc?.toString() ?? this.buffer;
        this.loadedText = this.buffer;
      }
      this.loading = true;
      return ipc
        .readFile(relPath)
        .map((content) => {
          if (request !== this.loadRequest) return;
          this.documentVersion++;
          this.newTabOpen = false;
          this.relPath = relPath;
          this.saveError = null;
          this.imageDataUrl = null;
          if (content.type === "text") {
            this.fileKind = "text";
            this.loadedText = content.content;
            this.buffer = content.content;
            this.lastDoc = null;
            this.dirty = false;
            this.externallyChanged = false;
            // The buffer this caret was recorded against is now the one the
            // host will seed; anything else means the user navigated away
            // mid-restore, so the caret no longer applies.
            if (this.pendingCursor?.relPath === relPath) {
              this.pendingCursorReady = true;
            } else {
              this.pendingCursor = null;
            }
            this.docLoadSeq++;
          } else if (content.type === "image") {
            this.fileKind = "image";
            this.imageDataUrl = content.data;
          } else {
            this.fileKind = "unsupported";
          }
          this.loading = false;
          // Ensure this file has a tab and is the active one.
          if (!this.tabs.includes(relPath)) this.tabs = [...this.tabs, relPath];
          void ipc.setLastFile(relPath);
          this.persistTabs();
        })
        .mapErr((e) => {
          if (request === this.loadRequest) this.loading = false;
          return e;
        });
    });
  }

  // ─── Tabs ─────────────────────────────────────────────────────────────────

  /** Restore tabs for a freshly opened workspace and activate one (or none).
   *  `cursor` is the caret the active file was left at; pass null when the
   *  activated file isn't the one the caret was recorded in. */
  seedTabs(tabs: string[], active: string | null, cursor: number | null = null) {
    this.tabs = [...tabs];
    this.pendingCursor =
      active && cursor !== null && cursor >= 0 ? { relPath: active, offset: cursor } : null;
    this.pendingCursorReady = false;
    if (active) {
      void this.loadFile(active);
    } else if (tabs.length) {
      void this.loadFile(tabs[0]);
    } else {
      this.newTabOpen = true;
      this.clearFile();
    }
  }

  /** Claim the restored caret for `relPath`, once its text has been read and
   *  only for the file it was recorded in. One-shot: a second call returns
   *  null, so a later re-seed of the same buffer doesn't yank the caret back. */
  takePendingCursor(relPath: string): number | null {
    const pending = this.pendingCursor;
    if (!pending || !this.pendingCursorReady || pending.relPath !== relPath) return null;
    this.pendingCursor = null;
    this.pendingCursorReady = false;
    return pending.offset;
  }

  /**
   * Open `relPath` and put the caret at `offset` (UTF-16 code units), scrolling
   * it into view. Used by the preview's tap-to-source jump.
   *
   * When the file is already the active buffer the caret moves directly;
   * otherwise the offset rides the same one-shot hand-off the workspace restore
   * uses (`pendingCursor`), because the editor host is torn down and remounted
   * around every load — dispatching into the outgoing view would be lost, and
   * the new one seeds itself from `loadedText`.
   *
   * Deliberately does not focus the editor: the jump already swaps screens, and
   * popping the soft keyboard on arrival would hide the line the user asked to
   * see.
   */
  jumpTo(relPath: string, offset: number): ResultAsync<void, string> {
    const view = this.view;
    if (view && this.isActiveTab(relPath) && this.fileKind === "text") {
      const pos = Math.max(0, Math.min(offset, view.state.doc.length));
      view.dispatch({ selection: { anchor: pos }, scrollIntoView: true });
      this.handleCursorMoved();
      return okAsync(undefined);
    }
    this.pendingCursor = { relPath, offset };
    this.pendingCursorReady = false;
    return this.loadFile(relPath).mapErr((e) => {
      this.pendingCursor = null;
      return e;
    });
  }

  /** Open an empty "new tab" — the editor shows the open/create/switch options. */
  openNewTab() {
    const request = ++this.loadRequest;
    return this.flush().map(() => {
      if (request !== this.loadRequest) return;
      this.newTabOpen = true;
      this.clearFile();
      this.persistTabs();
    });
  }

  /** Close a tab; activate a neighbour, or fall back to an empty new tab. */
  closeTab(relPath: string): ResultAsync<void, string> {
    const idx = this.tabs.indexOf(relPath);
    if (idx < 0) return okAsync(undefined);
    const wasActive = !this.newTabOpen && this.relPath === relPath;
    const next = this.tabs.filter((t) => t !== relPath);
    if (wasActive) {
      // Commit the close only after the save and replacement load succeed.
      // A save error or unresolved disk conflict must leave the tab reachable.
      const switching = next.length
        ? this.loadFile(next[Math.min(idx, next.length - 1)]) : this.openNewTab();
      const version = this.documentVersion;
      return switching.map(() => {
        if (this.documentVersion !== version + 1 || this.isActiveTab(relPath)) return;
        this.tabs = this.tabs.filter((t) => t !== relPath);
        this.persistTabs();
      });
    }
    this.tabs = next;
    this.persistTabs();
    return okAsync(undefined);
  }

  /** Close every tab but `relPath`, which becomes the active one. */
  closeOtherTabs(relPath: string): ResultAsync<void, string> {
    if (!this.tabs.includes(relPath)) return okAsync(undefined);
    const loading = this.isActiveTab(relPath) ? okAsync(undefined) : this.loadFile(relPath);
    const request = this.loadRequest;
    return loading.map(() => {
      if (request !== this.loadRequest) return;
      this.tabs = [relPath];
      this.persistTabs();
    });
  }

  /** Close every tab, leaving an empty new tab. */
  closeAllTabs() {
    const request = ++this.loadRequest;
    return this.flush().map(() => {
      if (request !== this.loadRequest) return;
      this.tabs = [];
      this.newTabOpen = true;
      this.clearFile();
      this.persistTabs();
    });
  }

  /** Whether `relPath` is the active tab's file. */
  isActiveTab(relPath: string): boolean {
    return !this.newTabOpen && this.relPath === relPath;
  }

  /**
   * Carry the open tabs — and the active buffer — across a file or folder
   * rename, move, or delete. `to` is null when the entry was deleted.
   *
   * Tabs hold workspace-relative paths, so without this an entry changing its
   * name on disk leaves every tab that references it pointing at a path that no
   * longer exists: the tab bar shows the old name, reopening it fails, and — the
   * damaging one — the next autosave writes the buffer back to the *old* path,
   * recreating the file the user just renamed away.
   *
   * A renamed active file keeps its buffer, caret and dirty flag untouched; only
   * where it saves to changes. The paths on disk have already moved by the time
   * this runs, so nothing is re-read.
   */
  applyEntryChange(from: string, to: string | null) {
    const active = this.newTabOpen ? null : this.relPath;

    const remapped: string[] = [];
    // Where the active tab sits among the *survivors* — the index to fall back
    // to if it was the one deleted. Counting its old index instead would be
    // wrong whenever the same delete took tabs ahead of it (a folder holding
    // several open files), because those shift everything left.
    let survivorsBeforeActive = 0;
    let reachedActive = false;
    for (const tab of this.tabs) {
      if (tab === active) reachedActive = true;
      const change = remapPath(tab, from, to);
      if (change.kind === "gone") continue;
      const next = change.kind === "moved" ? change.to : tab;
      // A move can land on a path another tab already holds open.
      if (remapped.includes(next)) continue;
      remapped.push(next);
      if (!reachedActive) survivorsBeforeActive++;
    }
    this.tabs = remapped;

    // A caret waiting to be restored is addressed by path too.
    if (this.pendingCursor) {
      const change = remapPath(this.pendingCursor.relPath, from, to);
      if (change.kind === "gone") {
        this.pendingCursor = null;
        this.pendingCursorReady = false;
      } else if (change.kind === "moved") {
        this.pendingCursor = { relPath: change.to, offset: this.pendingCursor.offset };
      }
    }

    if (active) {
      const change = remapPath(active, from, to);
      if (change.kind === "moved") {
        this.relPath = change.to;
        void ipc.setLastFile(change.to);
      } else if (change.kind === "gone") {
        // Never write a deleted file back out: drop the buffer and everything
        // scheduled against it, then fall back the way closing its tab would.
        this.discardPendingWrites();
        if (this.tabs.length) {
          // Deliberately no `persistTabsNow()` on this path. `loadFile` moves
          // `relPath` in a microtask, so a persist here would still see the
          // *deleted* path and write it out as the active tab — over the
          // metadata the backend just remapped correctly. That metadata is
          // already right; `loadFile` refreshes it once the switch lands.
          const fallback = this.tabs[Math.min(survivorsBeforeActive, this.tabs.length - 1)]!;
          void this.loadFile(fallback).mapErr(() => {
            if (this.relPath === active) {
              this.newTabOpen = true;
              this.clearFile();
              this.persistTabsNow();
            }
          });
          return;
        }
        this.newTabOpen = true;
        this.clearFile();
      }
    }

    this.persistTabsNow();
  }

  // ─── External (on-disk) changes ───────────────────────────────────────────

  /**
   * Reconcile the open tabs with files that changed on disk without the app
   * doing it — a laptop writing over USB, a file manager, a sync client.
   *
   * Only the *active* buffer can be stale, because it is the only one this app
   * holds text for; the rest are just paths, and the tree refresh alongside this
   * already covers them. So the work here is narrow: reload the active file when
   * it changed underneath us, and let go of it when it is gone.
   *
   * A **clean** buffer reloads silently — there is nothing to lose, and text on
   * screen that no longer exists on disk is the bug this fixes. A **dirty** one
   * is left alone and flagged instead: autosave means dirty is a window of a few
   * seconds, and silently discarding what the user typed inside it would be far
   * worse than showing a slightly old file with a warning on it.
   */
  applyExternalChanges(changes: WorkspaceFileChange[]) {
    const active = this.newTabOpen ? null : this.relPath;
    const removedPaths = changes
      .filter((c) => c.kind === "removed")
      .map((c) => c.relPath);

    // Process every removal in a single pass before loading a fallback tab so a
    // batch deleting both the active file and its neighbor never starts a
    // doomed `loadFile` or persists the deleted path as active.
    if (removedPaths.length > 0) {
      const isRemoved = (path: string) =>
        removedPaths.some((rem) => remapPath(path, rem, null).kind === "gone");
      let survivorsBeforeActive = 0;
      let reachedActive = false;
      const kept: string[] = [];
      let tabsChanged = false;
      for (const tab of this.tabs) {
        if (tab === active) reachedActive = true;
        if (isRemoved(tab)) {
          tabsChanged = true;
          continue;
        }
        kept.push(tab);
        if (!reachedActive) survivorsBeforeActive++;
      }
      if (this.pendingCursor && isRemoved(this.pendingCursor.relPath)) {
        this.pendingCursor = null;
        this.pendingCursorReady = false;
      }
      const activeGone = active !== null && isRemoved(active);
      if (tabsChanged || activeGone) {
        this.tabs = kept;
        if (activeGone) {
          this.discardPendingWrites();
          if (this.tabs.length) {
            const fallback = this.tabs[Math.min(survivorsBeforeActive, this.tabs.length - 1)]!;
            void this.loadFile(fallback).mapErr(() => {
              if (this.relPath === active) {
                this.newTabOpen = true;
                this.clearFile();
                this.persistTabsNow();
              }
            });
          } else {
            this.newTabOpen = true;
            this.clearFile();
            this.persistTabsNow();
          }
        } else {
          this.persistTabsNow();
        }
      }
      if (activeGone) return;
    }

    for (const change of changes) {
      if (change.kind === "removed") continue;
      if (change.isDir || change.relPath !== active) {
        // Nothing to reload: a folder has no buffer, and an inactive tab holds
        // no text to go stale.
        continue;
      }
      if (this.dirty) {
        this.externallyChanged = true;
        continue;
      }
      void this.reloadActiveFromDisk(false);
    }
  }

  /** Re-read the active file, replacing the buffer. Discards unsaved edits, so
   *  it is only reached automatically for a clean buffer — a dirty one goes
   *  through `externallyChanged` and waits for the user. */
  reloadActiveFromDisk(discardEdits = true): ResultAsync<void, string> {
    const relPath = this.newTabOpen ? null : this.relPath;
    if (!relPath) return okAsync(undefined);
    if (!discardEdits && this.dirty) {
      this.externallyChanged = true;
      return okAsync(undefined);
    }
    const request = ++this.loadRequest;
    const version = this.editVersion;
    if (discardEdits) this.cancelSaveTimers();
    // A write already crossing IPC must settle before we read its replacement.
    // Keep the dirty buffer until the read succeeds, so a failure is retryable.
    const waiting = discardEdits && this.inflight
      ? this.inflight.orElse(() => okAsync(undefined)) : okAsync(undefined);
    return waiting.andThen(() => {
      if (request !== this.loadRequest || !this.isActiveTab(relPath)) return okAsync(null);
      return ipc.readFile(relPath);
    }).map((content) => {
      if (!content) return;
      // The user may have navigated away across the read.
      if (request !== this.loadRequest || !this.isActiveTab(relPath)) return;
      if (version !== this.editVersion) {
        this.externallyChanged = true;
        return;
      }
      this.externallyChanged = false;
      this.saveError = null;
      if (content.type === "text") {
        this.fileKind = "text";
        this.applyTextFromDisk(content.content);
      } else if (content.type === "image") {
        this.fileKind = "image";
        this.imageDataUrl = content.data;
      } else {
        this.fileKind = "unsupported";
      }
      compileStore.onSaved();
    });
  }

  /** Push text read from disk into the live editor without marking it dirty.
   *
   *  Dispatched as the *minimal* change rather than a whole-document swap:
   *  everything inside a deleted range collapses to its edge, so replacing the
   *  document wholesale would throw the reader to the top of the file. Narrowed
   *  to the span that actually differs, CodeMirror maps the caret through it and
   *  they keep their place. `loadedText` is kept in step for the case where the
   *  host remounts and re-seeds from it. */
  private applyTextFromDisk(text: string) {
    this.loadedText = text;
    this.buffer = text;
    this.lastDoc = null;
    this.dirty = false;
    const view = this.view;
    if (!view) return;
    const change = minimalChange(view.state.doc.toString(), text);
    if (!change) return;
    this.programmatic(() => {
      view.dispatch({ changes: change, scrollIntoView: true });
    });
  }

  /** Keep the unsaved buffer and stop warning about it. The next save
   *  overwrites what is on disk. */
  keepMyChanges() {
    this.externallyChanged = false;
    this.overwriteOnNextSave = true;
    return this.flush();
  }

  /**
   * Give up on writing the active buffer when `relPath` is about to be deleted,
   * and resolve once nothing is still being written.
   *
   * Cancelling the timers is not enough on its own: a `flush()` already crossing
   * IPC has no ordering guarantee against `delete_entry`, so its write can land
   * *after* the unlink and put the file back on disk — the resurrection this
   * whole path exists to prevent. Waiting for the in-flight write to settle
   * before deleting is what actually orders the two.
   *
   * A pending write to some *other* file keeps its autosave; we only wait.
   */
  abandonWrites(relPath: string): ResultAsync<void, string> {
    const active = this.newTabOpen ? null : this.relPath;
    if (active && remapPath(active, relPath, null).kind === "gone") {
      this.discardPendingWrites();
    }
    // A failed save must not block the delete — the user asked for the file to
    // go away either way.
    return (this.inflight ?? okAsync(undefined)).orElse(() => okAsync(undefined));
  }

  /** Forget the pending buffer: no autosave, no live compile, nothing dirty.
   *  Used when the open file has been deleted out from under the editor. */
  private discardPendingWrites() {
    this.cancelSaveTimers();
    this.dirty = false;
  }

  private cancelSaveTimers() {
    if (this.saveTimer) clearTimeout(this.saveTimer);
    if (this.liveTimer) clearTimeout(this.liveTimer);
    this.saveTimer = null;
    this.liveTimer = null;
  }

  /** Drop the active document (empty-tab / closed-workspace state). */
  private clearFile() {
    this.overwriteOnNextSave = false;
    this.saveError = null;
    this.documentVersion++;
    this.loadRequest++;
    this.loading = false;
    this.discardPendingWrites();
    this.relPath = null;
    this.fileKind = null;
    this.loadedText = "";
    this.buffer = "";
    this.lastDoc = null;
    this.imageDataUrl = null;
    this.dirty = false;
    this.externallyChanged = false;
  }

  /**
   * Reset all tab state (e.g. on closing or switching workspace), along with
   * every debounced follow-up still scheduled against the workspace we're
   * leaving: the tab persist (its tabs would land in the next workspace), the
   * autosave and the live compile (both would run against the wrong root — the
   * compile would clobber the fresh `onWorkspaceOpened` state with a compile of
   * the new workspace). `clearFile()` below already makes a late autosave a
   * no-op, but leaving live timers armed across a root swap is a trap.
   */
  resetTabs() {
    this.saveError = null;
    for (const timer of [this.tabsTimer, this.saveTimer, this.liveTimer]) {
      if (timer) clearTimeout(timer);
    }
    this.tabsTimer = null;
    this.saveTimer = null;
    this.liveTimer = null;
    this.pendingCursor = null;
    this.pendingCursorReady = false;
    this.tabs = [];
    this.newTabOpen = false;
    this.clearFile();
  }

  private persistTabs() {
    if (this.tabsTimer) clearTimeout(this.tabsTimer);
    this.tabsTimer = setTimeout(() => this.persistTabsNow(), 400);
  }

  /** Write the tab state (and the active buffer's caret) out immediately.
   *  Used when the app is about to be backgrounded, where a debounced write
   *  may never fire. */
  persistTabsNow() {
    if (this.tabsTimer) {
      clearTimeout(this.tabsTimer);
      this.tabsTimer = null;
    }
    const active = this.newTabOpen ? null : this.relPath;
    // Caret only travels with a text buffer — an image or unsupported file has
    // none, and neither does an empty new tab.
    const cursor =
      active && this.fileKind === "text" ? (this.view?.state.selection.main.head ?? null) : null;
    void ipc.setOpenTabs([...this.tabs], active, cursor);
  }

  /** Called from CM's updateListener whenever the caret moves — by a tap, an
   *  arrow key or a keystroke. Keeps the persisted caret current: every other
   *  persist trigger is a tab operation, so without this the stored offset
   *  would only ever be the one from the last tab switch. Debounced like the
   *  rest of the tab persist, so a burst of typing writes once. */
  handleCursorMoved() {
    this.persistTabs();
  }

  /** Called from CM's updateListener on every doc change. NO IPC here. */
  handleDocChanged() {
    if (this.suppressChange) return;
    this.editVersion++;
    // Store O(1) reference to CodeMirror's immutable Text rope instead of
    // flattening the whole document to a JS string on every keystroke.
    if (this.view) this.lastDoc = this.view.state.doc;
    this.dirty = true;
    if (this.saveTimer) clearTimeout(this.saveTimer);
    this.saveTimer = setTimeout(() => void this.flush(), settings.autosaveMs);
    // Keep diagnostics live: debounce a compile that follows a save without
    // overriding the user's autosave delay or firing a duplicate compile when
    // `flush()` → `compileStore.onSaved()` already started one.
    if (this.liveTimer) clearTimeout(this.liveTimer);
    const liveDelay = Math.max(LIVE_COMPILE_MS, settings.autosaveMs);
    this.liveTimer = setTimeout(() => {
      void this.flush().andThen(() => compileStore.ensureFresh());
    }, liveDelay);
  }

  /**
   * Format the active `.typ` buffer with typstyle, preserving the caret.
   * No-op for image / unsupported / non-`.typ` files or an empty new tab.
   * Cursor maintenance happens in Rust (UTF-8 bytes); the IPC boundary is the
   * only place we deal in UTF-16 code units.
   */
  formatActive(): ResultAsync<void, string> {
    const view = this.view;
    if (this.fileKind !== "text" || !this.relPath || !view) return okAsync(undefined);
    if (!/\.typ$/i.test(this.relPath)) return okAsync(undefined);

    const original = view.state.doc.toString();
    const cursor = view.state.selection.main.head;
    return ipc.formatTypstSourceWithCursor(original, cursor).map((res) => {
      // The format ran across an IPC await: if the user typed in the meantime,
      // or the document was already formatted, leave the buffer untouched.
      if (this.view !== view || view.state.doc.toString() !== original) return;
      if (res.formatted === original) return;
      view.dispatch({
        changes: { from: 0, to: view.state.doc.length, insert: res.formatted },
        selection: { anchor: Math.min(res.cursor, res.formatted.length) },
        scrollIntoView: true,
      });
      // The dispatch fires CM's updateListener (handleDocChanged), marking the
      // buffer dirty and scheduling autosave; flush now so the change persists
      // and diagnostics/preview refresh promptly.
      void this.flush();
    });
  }

  /** Persist now. Single-flight: concurrent calls coalesce. */
  flush(): ResultAsync<void, string> {
    if (this.inflight) return this.inflight;
    if (!this.dirty || this.fileKind !== "text" || !this.relPath) {
      return okAsync(undefined);
    }
    if (this.externallyChanged) {
      return errAsync("File changed on disk. Choose Keep mine or Reload before saving.");
    }
    if (this.saveTimer) {
      clearTimeout(this.saveTimer);
      this.saveTimer = null;
    }
    const relPath = this.relPath;
    const version = this.documentVersion;
    const savedDoc = this.view?.state.doc ?? null;
    const content = savedDoc ? savedDoc.toString() : (this.lastDoc ? this.lastDoc.toString() : this.buffer);
    this.buffer = content;
    this.saving = true;
    this.saveError = null;
    const overwrite = this.overwriteOnNextSave;
    this.overwriteOnNextSave = false;
    const saving = overwrite ? ipc.saveFile(relPath, content, true) : ipc.saveFile(relPath, content);
    const run = saving
      .map(() => {
        // A save acknowledges only the bytes it sent. Keep newer edits dirty
        // and drain them before file/workspace switches are allowed to finish.
        // Fast path: for real CodeMirror immutable `Text` ropes, reference
        // equality proves no edits landed without re-flattening to a string.
        const currentDoc = this.view?.state.doc ?? null;
        const unchanged =
          savedDoc && currentDoc === savedDoc && typeof savedDoc.eq === "function"
            ? true
            : (currentDoc?.toString() ?? this.lastDoc?.toString() ?? this.buffer) === content;
        if (version === this.documentVersion && !this.externallyChanged && unchanged) {
          this.dirty = false;
          this.externallyChanged = false;
        }
        this.saving = false;
        this.inflight = null;
        if (version === this.documentVersion) compileStore.onSaved();
      })
      .mapErr((e) => {
        this.saving = false;
        this.inflight = null;
        if (version === this.documentVersion) {
          this.saveError = e;
          if (e.startsWith("File changed on disk.")) this.externallyChanged = true;
        }
        return e;
      })
      .andThen(() =>
        version === this.documentVersion ? this.flush() : okAsync(undefined),
      );
    this.inflight = run;
    return run;
  }
}

export const editor = new EditorStore();
