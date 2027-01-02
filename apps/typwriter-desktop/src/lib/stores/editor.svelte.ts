import { ResultAsync } from 'neverthrow';
import { convertFileSrc } from '@tauri-apps/api/core';
import {
    discardShadow,
    formatTypstSource,
    formatTypstSourceWithCursor,
    readFile,
    saveFile,
    triggerPreview,
    updateFileContent,
} from '#lib/ipc/commands.ts';
import { emitSnippetsChanged } from '#lib/ipc/events.ts';
import { SNIPPETS_REL_PATH } from '#lib/snippets.ts';
import { applyLinkEdits, type LinkEdit } from '#lib/link-updates.ts';
import type {
    CompileReason,
    FileContentResponse,
    FileMeta,
    WorkspaceFileChange
} from '#lib/types.ts';
import { workspace } from './workspace.svelte';
import { bibliography } from './bibliography.svelte';
import { settings } from './settings.svelte';
import { grammar } from './grammar.svelte';
import { normalize, basename } from '#lib/paths.ts';
import { logError } from '#lib/logger.ts';
import { toast } from 'svelte-sonner';

export type ViewMode = 'text' | 'image' | 'unsupported';

function imageAssetSrc(path: string): string {
    return convertFileSrc(normalize(path));
}

/** How a `read_file` response wants to be rendered. The backend's classification
 *  is the only authority on this (see `_loadTabContent`); naming the mapping is
 *  what lets an external change notice a file that changed *type*. */
function viewModeFor(res: FileContentResponse): ViewMode {
    switch (res.type) {
        case 'text':
            return 'text';
        case 'image':
            return 'image';
        case 'unsupported':
            return 'unsupported';
    }
}

export interface TabInfo {
    id: string;
    relPath: string;
    absPath: string;
    name: string;
    viewMode: ViewMode;
    isEditable: boolean;
    content: string;
    imageSrc: string | null;
    /** Filesystem details for an `unsupported` tab — the file-info card it
     *  shows in place of the editor is built from these. Null for every other
     *  view mode. */
    fileMeta: FileMeta | null;
    hasUnsavedChanges: boolean;
    isLoading: boolean;
    /** Something outside the editor rewrote this file while the tab held
     *  unsaved edits, so the two have diverged. The buffer is left alone — the
     *  user decides — and the tab bar marks it until they do. Never set for a
     *  clean tab: those adopt the new bytes silently. */
    externalContent: string | null;
    /** Something outside the editor deleted this file while the tab held
     *  unsaved edits. The buffer is kept so saving puts the file back; a clean
     *  tab is simply closed. */
    externallyRemoved: boolean;
}

// Small enough to feel instant (~half a frame at 60Hz), large enough to
// swallow same-frame keystroke bursts so we don't fire one IPC per key.
const TYPING_PREVIEW_INTERVAL = 8;

class EditorStore {
    tabs = $state<TabInfo[]>([]);
    activeTabId = $state<string | null>(null);

    activeTab = $derived(
        this.activeTabId !== null
            ? (this.tabs.find((t) => t.id === this.activeTabId) ?? null)
            : null
    );

    cursorJumpRequest = $state<{ tabId: string; offset: number } | null>(null);

    /** Live selection in the active tab, mirrored out of CodeMirror so panes
     *  can derive from it — the outline highlights the section the caret is in,
     *  the status bar counts the selected words. Display only; anything needing
     *  an exact, current offset should still read the view.
     *
     *  Collapsed selections have `from === to`. */
    selection = $state<{ from: number; to: number }>({ from: 0, to: 0 });

    get cursorOffset(): number {
        return this.selection.to;
    }
    contentSyncSeq = $state(0);
    private _pendingContentSyncs = new Map<
        string,
        { tabId: string; content: string; version: number; cursor?: number }
    >();
    private _contentSyncVersion = 0;

    /** Enqueue a programmatic content sync for `tabId`. Keyed per tab so
     *  multi-tab reloads (VCS restore, Replace All, batch watcher writes)
     *  never overwrite earlier tabs' pending updates before Svelte flushes. */
    private _queueContentSync(tabId: string, content: string, cursor?: number): void {
        const version = ++this._contentSyncVersion;
        this._pendingContentSyncs.set(tabId, { tabId, content, version, cursor });
        this.contentSyncSeq = version;
    }

    /** Consume a pending sync request for `tabId`, if any. */
    takeContentSync(tabId: string): { tabId: string; content: string; version: number; cursor?: number } | null {
        const req = this._pendingContentSyncs.get(tabId) ?? null;
        if (req) this._pendingContentSyncs.delete(tabId);
        return req;
    }

    /** Live cursor lookup registered by the editor component (maps a tab id to
     *  the head of its CodeMirror selection, in UTF-16 code units). Lets format
     *  paths that receive no explicit cursor — format-on-save, idle-save,
     *  menu actions — still run cursor maintenance instead of letting the
     *  content sync's coarse fallback yank the caret. Deliberately not
     *  reactive state: it's a callback, not data. */
    cursorProvider: ((tabId: string) => number | undefined) | null = null;

    /** Applies link edits to a tab's live CodeMirror view, registered by the
     *  editor component. `no-view` means the tab has never been mounted, so
     *  its buffer is only `tab.content`. Not reactive state: a callback. */
    linkEditApplier:
        | ((tabId: string, edits: LinkEdit[]) => 'applied' | 'stale' | 'no-view')
        | null = null;

    private _shadowWriteVersions = new Map<string, number>();
    private _idleSaveTimers = new Map<string, ReturnType<typeof setTimeout>>();
    private _typingPreviewTimers = new Map<string, ReturnType<typeof setTimeout>>();
    private _saves = new WeakMap<TabInfo, Promise<void>>();
    private _diskReads = new WeakMap<TabInfo, number>();
    private _navigationRequest = 0;

    requestCursorJump(tabId: string, offset: number): void {
        this.cursorJumpRequest = { tabId, offset };
    }

    openFile(relPath: string, unsavedContent?: string): ResultAsync<void, string> {
        return ResultAsync.fromPromise(this._openFile(relPath, unsavedContent), (err) => String(err));
    }

    private async _openFile(relPath: string, unsavedContent?: string): Promise<void> {
        const request = ++this._navigationRequest;
        const id = normalize(relPath);
        if (this.activeTabId && this.activeTabId !== id) {
            await this.flushActiveTab();
        }
        if (request !== this._navigationRequest) return;

        const existing = this.tabs.find((t) => t.id === id);
        if (existing) {
            this.activeTabId = id;
            workspace.schedulePersistTabs();
            return;
        }

        const tab = this._createLoadingTab(id);
        this.tabs.push(tab);
        this.activeTabId = id;
        workspace.schedulePersistTabs();

        // Hot-exit restore: if durable unsaved content was captured before the
        // app was torn down (e.g. the OS killed the WebView while backgrounded),
        // seed the buffer from it instead of the now-stale disk copy, and mark
        // the tab dirty so it still needs an explicit save. Also re-seed the
        // Rust shadow so the next compile renders the restored buffer. Unsaved
        // buffers are only ever captured for editable text tabs, so it's safe
        // to treat the override as text without consulting the backend.
        if (typeof unsavedContent === 'string') {
            await this._seedUnsavedText(tab, unsavedContent);
            return;
        }

        await this._loadTabContent(id);
    }

    async activateTab(tabId: string): Promise<void> {
        if (this.activeTabId === tabId) {
            return;
        }
        const tab = this.tabs.find((t) => t.id === tabId);
        if (!tab) return;
        const previousTabId = this.activeTabId;
        // Switch immediately so clicking another tab never stalls behind
        // formatting + disk I/O + VCS snapshot queueing; flush the previous
        // dirty tab asynchronously in the background.
        this.activeTabId = tab.id;
        workspace.schedulePersistTabs();
        if (previousTabId) {
            void this.flushTab(previousTabId);
        }
    }

    /** Restore a set of tabs at workspace-open time.
     *
     *  Tab descriptors are created synchronously so the tab-bar order matches
     *  the persisted order, then every tab's on-disk content is loaded
     *  *concurrently*. Reading each file is an IPC round-trip; doing them one
     *  after another (the previous per-tab `openFile` loop) made workspace open
     *  scale linearly with tab count — painfully so on mobile where IPC latency
     *  dominates. Unsaved (hot-exit) buffers are seeded without a disk read.
     *
     *  Assumes the editor was just reset (no existing tabs) — the workspace
     *  open path calls `reset()` before this. */
    async restoreTabs(
        tabPaths: string[],
        activeTabId: string | null,
        unsaved: Record<string, string>,
        cursor: number | null = null,
    ): Promise<void> {
        const request = ++this._navigationRequest;
        const loads: Promise<void>[] = [];

        for (const relPath of tabPaths) {
            const id = normalize(relPath);
            if (this.tabs.find((t) => t.id === id)) {
                continue;
            }

            const tab = this._createLoadingTab(id);
            this.tabs.push(tab);

            // Hot-exit restore: seed from the durable unsaved buffer instead of
            // the now-stale disk copy, mark the tab dirty, and re-seed the Rust
            // shadow so the next compile renders the restored buffer. Mirrors
            // the unsaved-content branch in `_openFile`.
            const override = unsaved[relPath] ?? unsaved[id];
            if (typeof override === 'string') {
                loads.push(this._seedUnsavedText(tab, override));
                continue;
            }

            loads.push(
                this._loadTabContent(id).catch((err) =>
                    logError(`restore tab failed for ${relPath}:`, err)
                )
            );
        }

        await Promise.all(loads);
        if (request !== this._navigationRequest) return;

        // Activate the previously-active tab, falling back to the first one.
        const restoredActive =
            activeTabId && this.tabs.some((t) => t.id === activeTabId) ? activeTabId : null;
        this.activeTabId = restoredActive ?? this.tabs[0]?.id ?? null;

        // Put the caret back where the user left it. Only the tab that was
        // active when the state was written has a stored offset, so a fallback
        // activation opens at the top as before. The jump goes through the
        // regular request channel, which already waits for the tab's view to
        // mount and clamps the offset against the loaded document.
        if (restoredActive !== null && cursor !== null && cursor >= 0) {
            this.requestCursorJump(restoredActive, cursor);
        }
        workspace.schedulePersistTabs();
    }

    /** Build a tab in its provisional loading state. The backend's `read_file`
     *  response is the single authority on `viewMode`/`isEditable` (see
     *  `_loadTabContent`); until it resolves we assume text so the tab bar and
     *  editor pane (which gate on `isLoading`) show a loading skeleton rather
     *  than flashing the wrong viewer. */
    private _createLoadingTab(id: string): TabInfo {
        // Keep the same proxy both in the array and in hot-exit seeding code.
        // Mutating the plain object after push bypasses Svelte's signals.
        const tab = $state<TabInfo>({
            id,
            relPath: id,
            absPath: workspace.toAbs(id),
            name: basename(id),
            viewMode: 'text',
            isEditable: false,
            content: '',
            imageSrc: null,
            fileMeta: null,
            hasUnsavedChanges: false,
            isLoading: true,
            externalContent: null,
            externallyRemoved: false,
        });
        return tab;
    }

    /** Seed a tab from a durable unsaved (hot-exit) buffer. Such buffers are
     *  only ever captured for editable text tabs, so we render as text without
     *  a backend round-trip and re-seed the Rust shadow so the next compile
     *  sees the restored content. */
    private async _seedUnsavedText(tab: TabInfo, content: string): Promise<void> {
        tab.viewMode = 'text';
        tab.isEditable = true;
        tab.content = content;
        tab.hasUnsavedChanges = true;
        tab.isLoading = false;
        await updateFileContent(tab.absPath, content).mapErr((err) =>
            logError('restore unsaved shadow write failed:', err)
        );
        void grammar.checkNow(tab.relPath, content);
    }

    /** Load a tab's content from disk and let the backend response decide how to
     *  render it. `read_file` classifies by extension and returns `unsupported`
     *  without reading bytes for unknown types, so this is the single source of
     *  truth for `viewMode` — the frontend no longer keeps its own allowlist. */
    private async _loadTabContent(tabId: string): Promise<void> {
        const tab = this.tabs.find((t) => t.id === tabId);
        if (!tab) {
            return;
        }
        const response = await this._readTab(tab);
        if (!response) return;
        const liveTab = tab;
        if (response.isErr()) {
            liveTab.isLoading = false;
            throw new Error(response.error);
        }

        const res = response.value;
        switch (res.type) {
            case 'text':
                liveTab.viewMode = 'text';
                liveTab.isEditable = true;
                liveTab.content = res.content;
                liveTab.imageSrc = null;
                liveTab.fileMeta = null;
                void grammar.checkNow(liveTab.relPath, res.content);
                break;
            case 'image':
                liveTab.viewMode = 'image';
                liveTab.isEditable = false;
                liveTab.imageSrc = imageAssetSrc(res.path);
                liveTab.content = '';
                liveTab.fileMeta = null;
                break;
            case 'unsupported':
                liveTab.viewMode = 'unsupported';
                liveTab.isEditable = false;
                liveTab.content = '';
                liveTab.imageSrc = null;
                liveTab.fileMeta = res.meta;
                break;
        }

        liveTab.isLoading = false;
    }

    async closeTab(id: string, options: { flush?: boolean } = {}): Promise<boolean> {
        const { flush = true } = options;
        let idx = this.tabs.findIndex((t) => t.id === id);
        if (idx === -1) {
            return true;
        }

        const tab = this.tabs[idx];
        if (flush && tab.isEditable && tab.hasUnsavedChanges) {
            try {
                await this.flushTab(id);
            } catch {
                return false;
            }
        }

        // Other closes or a workspace reset may have changed the array while
        // saving. Close only this tab object, including after a rename.
        idx = this.tabs.indexOf(tab);
        if (idx === -1) return true;
        id = tab.id;

        this._clearTimers(id);
        this._pendingContentSyncs.delete(id);
        grammar.forget(tab.relPath);
        if (tab.viewMode === 'text') {
            discardShadow(tab.absPath).mapErr((err) =>
                logError('discardShadow error on close:', err)
            );
        }

        this.tabs.splice(idx, 1);

        if (this.activeTabId === id) {
            if (this.tabs.length === 0) {
                this.activeTabId = null;
            } else {
                const newIdx = Math.min(idx, this.tabs.length - 1);
                this.activeTabId = this.tabs[newIdx].id;
            }
        }

        workspace.schedulePersistTabs();
        return true;
    }

    async closeOtherTabs(keepId: string): Promise<void> {
        const toClose = this.tabs.filter((t) => t.id !== keepId).map((t) => t.id);
        for (const id of toClose) {
            await this.closeTab(id);
        }
    }

    async closeTabsToLeft(pivotId: string): Promise<void> {
        const idx = this.tabs.findIndex((t) => t.id === pivotId);
        if (idx <= 0) return;
        const toClose = this.tabs.slice(0, idx).map((t) => t.id);
        for (const id of toClose) {
            await this.closeTab(id);
        }
    }

    async closeTabsToRight(pivotId: string): Promise<void> {
        const idx = this.tabs.findIndex((t) => t.id === pivotId);
        if (idx === -1 || idx === this.tabs.length - 1) return;
        const toClose = this.tabs.slice(idx + 1).map((t) => t.id);
        for (const id of toClose) {
            await this.closeTab(id);
        }
    }

    handleTabContentChange(tabId: string, content: string): void {
        const tab = this.tabs.find((t) => t.id === tabId);
        if (!tab || !tab.isEditable) {
            return;
        }

        tab.content = content;
        tab.hasUnsavedChanges = true;

        // Refresh the live preview as the user types.
        this._scheduleTypingPreview(tab);
        this._scheduleIdleSave(tab);
        // Grammar runs on its own, much lazier timer — a full Harper pass is
        // far heavier than a preview compile, and mid-word suggestions are
        // noise.
        grammar.schedule(tab.relPath, content);
        // Persist the unsaved buffer to durable storage (debounced) so it
        // survives a non-graceful teardown — see getTabState / hot-exit restore.
        workspace.schedulePersistTabs();
    }

    // ─── Link updates (rename / move) ────────────────────────────────────────

    /** The open tab whose buffer is the truth for `relPath`, if any — a loaded
     *  text tab. A tab still loading will read disk once it's done, so for link
     *  updates it counts as not open. */
    linkTab(relPath: string): TabInfo | null {
        const id = normalize(relPath);
        const tab = this.tabs.find((t) => t.id === id);
        return tab && tab.viewMode === 'text' && tab.isEditable && !tab.isLoading ? tab : null;
    }

    /** Every open `.typ` buffer by workspace-relative path, so a link plan
     *  reads what the user is looking at — unsaved edits included. */
    linkBuffers(): Record<string, string> {
        const out: Record<string, string> = {};
        for (const tab of this.tabs) {
            if (tab.relPath.endsWith('.typ') && this.linkTab(tab.relPath) === tab) {
                out[tab.relPath] = tab.content;
            }
        }
        return out;
    }

    /** Patch link edits into the open tab at `relPath`. Goes through the
     *  editor like typing would, so the tab turns dirty, auto-save and the
     *  preview pick it up, and Ctrl+Z reverts it. False when the tab is gone
     *  or its text no longer matches the edits. */
    applyLinkEdits(relPath: string, edits: LinkEdit[]): boolean {
        const tab = this.linkTab(relPath);
        if (!tab) return false;
        const next = applyLinkEdits(tab.content, edits);
        if (next === null) return false;
        const result = this.linkEditApplier?.(tab.id, edits) ?? 'no-view';
        if (result === 'stale') return false;
        if (result === 'no-view') {
            // Never mounted: the view seeds from tab.content when it is.
            this.handleTabContentChange(tab.id, next);
        }
        return true;
    }

    formatActiveFile(): ResultAsync<void, string> {
        const tab = this.activeTab;
        if (!tab) {
            return ResultAsync.fromSafePromise(Promise.resolve());
        }
        return this.formatTabById(tab.id);
    }

    formatTabById(tabId: string, cursor?: number): ResultAsync<void, string> {
        const tab = this.tabs.find((t) => t.id === tabId);
        if (!tab || !tab.isEditable || !tab.relPath.endsWith('.typ')) {
            return ResultAsync.fromSafePromise(Promise.resolve());
        }
        const original = tab.content;
        const applyResult = (formatted: string, newCursor: number | undefined) => {
            // If the user typed while format was running, don't clobber
            // their newer keystrokes with a stale formatted result.
            if (!this.tabs.includes(tab) || tab.content !== original) return;
            if (formatted === original) return;
            tab.content = formatted;
            tab.hasUnsavedChanges = true;
            this._queueContentSync(tab.id, formatted, newCursor);
            void this._writeShadowNow(tab);
        };

        // Cursor maintenance runs in Rust on UTF-8 bytes; the IPC boundary
        // is the only place we deal in UTF-16. Callers that don't know the
        // cursor (format-on-save, menu actions) fall back to the live view's
        // selection via the registered provider.
        const effectiveCursor =
            typeof cursor === 'number' && cursor >= 0
                ? cursor
                : this.cursorProvider?.(tabId);
        if (typeof effectiveCursor === 'number' && effectiveCursor >= 0) {
            // Clamp against the buffer we're actually sending: a cursor read
            // from a view that is mid-sync could be momentarily out of range,
            // and Rust rejects out-of-range offsets outright.
            const clamped = Math.min(effectiveCursor, original.length);
            return formatTypstSourceWithCursor(original, clamped).map((res) => {
                applyResult(res.formatted, res.cursor);
            });
        }
        return formatTypstSource(original).map((formatted) => {
            applyResult(formatted, undefined);
        });
    }

    saveTabById(tabId: string): ResultAsync<void, string> {
        return ResultAsync.fromPromise(this.flushTab(tabId), (err) => String(err));
    }

    saveCurrentFile(): ResultAsync<void, string> {
        const tab = this.activeTab;
        if (!tab) {
            return ResultAsync.fromSafePromise(Promise.resolve());
        }
        return this.saveTabById(tab.id);
    }

    flushTab(tabId: string): Promise<void> {
        const tab = this.tabs.find((t) => t.id === tabId);
        if (!tab) return Promise.resolve();
        const saving = this._saves.get(tab);
        if (saving) return saving;
        if (!tab.isEditable || !tab.hasUnsavedChanges) return Promise.resolve();

        // Serialize writes per tab and drain keystrokes received during IPC.
        // Callers closing tabs or switching workspaces await the entire drain.
        const run = Promise.resolve().then(async () => {
            while (this.tabs.includes(tab) && tab.isEditable && tab.hasUnsavedChanges) {
                await this._flushTabOnce(tab);
            }
        }).finally(() => this._saves.delete(tab));
        this._saves.set(tab, run);
        return run;
    }

    private async _flushTabOnce(tab: TabInfo): Promise<void> {
        if (!tab || !tab.isEditable || !tab.hasUnsavedChanges) {
            return;
        }

        this._clearIdleSave(tab.id);

        // Optional format-on-save for .typ files. Errors are logged and
        // swallowed — a failed format must not block the user's save.
        if (settings.formatBeforeSave && tab.relPath.endsWith('.typ')) {
            const result = await this.formatTabById(tab.id);
            if (result.isErr()) {
                logError('format-on-save failed:', result.error);
            }
        }

        await this._flushShadowWrite(tab);
        if (!this.tabs.includes(tab) || !tab.hasUnsavedChanges) return;

        const contentToSave = tab.content;
        const pathToSave = tab.absPath;
        this._diskReads.set(tab, (this._diskReads.get(tab) ?? 0) + 1);
        const saveResult = await saveFile(pathToSave, contentToSave);
        if (saveResult.isErr()) {
            const message = `Failed to save ${tab.name}: ${saveResult.error}`;
            toast.error(message);
            throw new Error(message);
        }
        if (!this.tabs.includes(tab)) return;
        this._diskReads.set(tab, (this._diskReads.get(tab) ?? 0) + 1);

        // A saved bibliography changes citation completions, but nothing else
        // would notice: self-writes are suppressed for the watcher, and the
        // file tree does not refresh on every save. Re-parse directly — the
        // store caps its work and refreshes are rare.
        if (/\.(bib|ya?ml)$/i.test(tab.relPath)) {
            void bibliography.refresh();
        }

        // Hand-editing `.typwriter/snippets.json` is a supported way to author
        // project snippets, but nothing else would notice: the workspace
        // watcher ignores `.typwriter/`, and this save never goes through the
        // snippet store. Announce it instead of reloading directly — the
        // broadcast reaches this window's own store *and* the settings window's
        // list, and it keeps `editor → snippets → workspace → editor` off the
        // import graph.
        if (tab.relPath === SNIPPETS_REL_PATH) {
            emitSnippetsChanged('project').mapErr((err) =>
                logError('snippets: announcing a tab save failed:', err)
            );
        }

        // Don't clear the dirty flag if the user typed during the save —
        // their newer content still needs to be persisted on the next pass.
        if (tab.absPath === pathToSave && tab.content === contentToSave) {
            tab.hasUnsavedChanges = false;
            // The tab is clean now; re-persist so it drops out of the durable
            // unsaved map and a later restore doesn't resurrect stale edits.
            workspace.schedulePersistTabs();
        }
    }

    /** Reads belong to a tab lifetime, path and request. A closed/reopened or
     *  renamed tab, a newer read, or a save makes the old snapshot obsolete. */
    private async _readTab(tab: TabInfo) {
        const request = (this._diskReads.get(tab) ?? 0) + 1;
        this._diskReads.set(tab, request);
        const path = tab.absPath;
        const response = await readFile(path);
        if (!this.tabs.includes(tab) || tab.absPath !== path || this._diskReads.get(tab) !== request) {
            return null;
        }
        return response;
    }

    async flushActiveTab(): Promise<void> {
        if (!this.activeTabId) {
            return;
        }
        await this.flushTab(this.activeTabId);
    }

    async flushAllTabs(): Promise<void> {
        await Promise.all([...this.tabs].map((tab) => this.flushTab(tab.id)));
    }

    /** Force every open tab to re-read its content from disk and replay that
     *  content into CodeMirror. Runs disk reads concurrently across all open
     *  tabs instead of sequentially. */
    async reloadAllTabsFromDisk(): Promise<void> {
        await Promise.all(
            [...this.tabs].map(async (tab) => {
                this._clearTimers(tab.id);
                if (tab.viewMode === 'text') {
                    discardShadow(tab.absPath).mapErr((err) =>
                        logError('reloadAllTabsFromDisk: discardShadow:', err)
                    );
                }
                const response = await this._readTab(tab);
                if (!response) return;
                if (response.isErr()) {
                    await this.closeTab(tab.id, { flush: false });
                    return;
                }

                if (tab.viewMode === 'unsupported') {
                    if (response.value.type === 'unsupported') {
                        tab.fileMeta = response.value.meta;
                    }
                    return;
                }

                if (tab.viewMode === 'image') {
                    if (response.value.type === 'image') {
                        tab.imageSrc = imageAssetSrc(response.value.path);
                    }
                    tab.hasUnsavedChanges = false;
                    return;
                }

                if (response.value.type !== 'text') {
                    return;
                }
                const content = response.value.content;
                tab.content = content;
                tab.hasUnsavedChanges = false;
                this._queueContentSync(tab.id, content);
            })
        );
    }

    // ─── External (on-disk) changes ──────────────────────────────────────────

    /** Reconcile the open tabs with a batch of changes the filesystem watcher
     *  saw — an external editor's save, a `git checkout`, a file manager's
     *  rename, an asset pipeline writing into the workspace.
     *
     *  The rule is that unsaved work is neither destroyed nor silently kept: a
     *  **clean** tab adopts the new bytes without ceremony (there is nothing to
     *  lose, and stale text on screen is the actual bug), while a **dirty** one
     *  is flagged and the user is offered the reload. The same split governs
     *  deletions — a clean tab closes, a dirty one stays so saving puts the
     *  file back.
     *
     *  Changes the app caused itself never reach here: the Rust side claims
     *  every path it writes before touching disk (see `workspace/self_writes`).
     */
    async applyExternalChanges(changes: WorkspaceFileChange[]): Promise<void> {
        for (const change of changes) {
            const rel = normalize(workspace.toRel(change.path));
            switch (change.kind) {
                case 'renamed': {
                    // `to` is always present for a rename; guard anyway rather
                    // than corrupt a tab's path with `undefined`.
                    if (!change.to) break;
                    const to = normalize(workspace.toRel(change.to));
                    if (change.isDir) {
                        this.updateTabsUnderPath(rel, to);
                    } else {
                        this.updateTabPath(rel, to);
                    }
                    break;
                }
                case 'removed':
                    await this._applyExternalRemoval(rel);
                    break;
                case 'created':
                case 'modified':
                    await this._applyExternalWrite(rel);
                    break;
            }
        }
    }

    /** Drop the tabs a deleted path took with it. A removed directory is
     *  reported as the directory alone, so descendants are matched by prefix —
     *  and a removed *file* can never be a prefix of another path, which is why
     *  one pass covers both. */
    private async _applyExternalRemoval(rel: string): Promise<void> {
        const prefix = `${rel}/`;
        const affected = this.tabs.filter(
            (tab) => tab.relPath === rel || tab.relPath.startsWith(prefix)
        );
        for (const tab of affected) {
            if (tab.isEditable && tab.hasUnsavedChanges) {
                // One prompt per divergence: re-reporting the same removal must
                // not stack another toast on a tab already marked.
                const alreadyFlagged = tab.externallyRemoved;
                tab.externallyRemoved = true;
                tab.externalContent = null;
                if (!alreadyFlagged) {
                    toast.warning(`${tab.name} was deleted outside the editor`, {
                        description: 'Your unsaved changes are still here — save to write it back.'
                    });
                }
                continue;
            }
            await this.closeTab(tab.id, { flush: false });
        }
    }

    /** Bring the tab at `rel` — if there is one — back in line with disk. */
    private async _applyExternalWrite(rel: string): Promise<void> {
        const tab = this.tabs.find((t) => t.relPath === rel);
        // A tab still loading is about to read the file anyway, and racing it
        // would only let the older of the two reads win.
        if (!tab || tab.isLoading) {
            return;
        }

        const response = await this._readTab(tab);
        if (!response) return;
        const live = tab;
        if (response.isErr()) {
            // Written and removed again before we got to it. The removal branch
            // is the honest description of where the file now stands.
            await this._applyExternalRemoval(live.relPath);
            return;
        }

        const res = response.value;
        // A file can change *type* out from under a tab — an image replaced by
        // a text file, a `.typ` swapped for something binary. The viewer has to
        // follow, so re-open rather than keep rendering it the old way.
        if (viewModeFor(res) !== live.viewMode) {
            if (live.isEditable && live.hasUnsavedChanges) {
                // The file the user is editing is gone as *text*, even though
                // something now occupies its path. Marking it removed is the
                // honest state, and it keeps the buffer saveable.
                const alreadyFlagged = live.externallyRemoved;
                live.externallyRemoved = true;
                live.externalContent = null;
                if (!alreadyFlagged) {
                    toast.warning(`${live.name} was replaced outside the editor`, {
                        description: 'Reopen the tab to see the new file.'
                    });
                }
                return;
            }
            await this._loadTabContent(live.id);
            return;
        }

        switch (res.type) {
            case 'image':
                // Same URL, new bytes: the webview would serve the cached image,
                // so the src has to change for the element to re-fetch.
                live.imageSrc = `${imageAssetSrc(res.path)}?v=${Date.now()}`;
                return;
            case 'unsupported':
                // Nothing to render, but the info card's size and timestamps
                // describe the file that was just rewritten.
                live.fileMeta = res.meta;
                return;
            case 'text':
                break;
        }

        const content = res.content;
        if (content === live.content) {
            // Identical bytes — a write that changed nothing, or one of ours on
            // a path the self-write log didn't recognise. Either way the tab and
            // disk agree, so clear any standing divergence.
            live.externalContent = null;
            live.externallyRemoved = false;
            return;
        }

        if (live.hasUnsavedChanges) {
            const alreadyFlagged = live.externalContent !== null;
            live.externalContent = content;
            live.externallyRemoved = false;
            // One prompt per divergence: a tool that rewrites the file in a loop
            // must not bury the screen in toasts. Re-flagging silently keeps the
            // stored copy current, so "Reload" always applies the newest bytes.
            if (!alreadyFlagged) {
                toast.warning(`${live.name} changed on disk`, {
                    description: 'This tab has unsaved changes.',
                    duration: 10_000,
                    action: {
                        label: 'Reload',
                        onClick: () => {
                            void this.reloadTabFromDisk(live.id);
                        }
                    }
                });
            }
            return;
        }

        this._adoptDiskContent(live, content);
    }

    /** Replace a clean tab's buffer with what is now on disk. */
    private _adoptDiskContent(tab: TabInfo, content: string): void {
        this._clearTimers(tab.id);
        // The Rust shadow (if any) still holds the pre-change text — the watcher
        // deliberately leaves an open buffer's shadow alone. Dropping it here is
        // what makes disk the authority again for the compile it queued.
        discardShadow(tab.absPath).mapErr((err) =>
            logError('discardShadow after external change failed:', err)
        );
        tab.content = content;
        tab.hasUnsavedChanges = false;
        tab.externalContent = null;
        tab.externallyRemoved = false;
        // The sync channel diffs against the live document and applies a
        // minimal changeset, so CodeMirror maps the caret through the edit
        // instead of dropping it at the top of the file.
        this._queueContentSync(tab.id, content);
        void grammar.checkNow(tab.relPath, content);
    }

    /** Discard a tab's unsaved edits in favour of what is on disk. Backs the
     *  "Reload" action on the divergence toast and the tab's own affordance. */
    async reloadTabFromDisk(tabId: string): Promise<void> {
        const tab = this.tabs.find((t) => t.id === tabId);
        if (!tab) {
            return;
        }
        const original = tab.content;
        const saving = this._saves.get(tab);
        if (saving) await saving;
        if (!this.tabs.includes(tab) || tab.content !== original) return;
        const response = await this._readTab(tab);
        if (!response || tab.content !== original) return;
        const live = tab;
        if (response.isErr()) {
            toast.error(`Could not read ${live.name}: ${response.error}`);
            return;
        }
        if (response.value.type !== 'text') {
            await this._loadTabContent(live.id);
            return;
        }
        this._adoptDiskContent(live, response.value.content);
        triggerPreview('watcher').mapErr((err) =>
            logError('preview trigger after reload from disk failed:', err)
        );
    }

    /** Forget a tab's divergence without touching its buffer: the user chose to
     *  keep what they have. Saving from here overwrites the file. */
    keepTabChanges(tabId: string): void {
        const tab = this.tabs.find((t) => t.id === tabId);
        if (!tab) {
            return;
        }
        tab.externalContent = null;
        tab.externallyRemoved = false;
    }

    async reset(): Promise<void> {
        this._navigationRequest++;
        for (const tab of [...this.tabs]) {
            await this.closeTab(tab.id, { flush: false });
        }
        this.activeTabId = null;
        this.cursorJumpRequest = null;
        this._pendingContentSyncs.clear();
    }

    updateTabPath(oldId: string, newRelPath: string): void {
        const tab = this.tabs.find((t) => t.id === oldId);
        if (!tab) {
            return;
        }

        const newId = normalize(newRelPath);
        if (newId === oldId) {
            return;
        }

        const collidingIdx = this.tabs.findIndex((t) => t.id === newId && t.id !== oldId);
        if (collidingIdx !== -1) {
            const colliding = this.tabs[collidingIdx];
            this._clearTimers(colliding.id);
            if (colliding.viewMode === 'text') {
                discardShadow(colliding.absPath).mapErr((err) =>
                    logError('discardShadow error on collision close:', err)
                );
            }
            this.tabs.splice(collidingIdx, 1);
            if (this.activeTabId === colliding.id) {
                this.activeTabId = oldId;
            }
        }

        this._moveTimerKey(this._idleSaveTimers, oldId, newId);
        this._moveTimerKey(this._typingPreviewTimers, oldId, newId);
        const shadowVersion = this._shadowWriteVersions.get(oldId);
        if (shadowVersion !== undefined) {
            this._shadowWriteVersions.delete(oldId);
            this._shadowWriteVersions.set(newId, shadowVersion);
        }
        const pendingSync = this._pendingContentSyncs.get(oldId);
        if (pendingSync !== undefined) {
            this._pendingContentSyncs.delete(oldId);
            this._pendingContentSyncs.set(newId, { ...pendingSync, tabId: newId });
        }

        tab.id = newId;
        tab.relPath = newId;
        tab.absPath = workspace.toAbs(newId);
        tab.name = basename(newId);

        if (this.activeTabId === oldId) {
            this.activeTabId = newId;
        }

        workspace.schedulePersistTabs();
    }

    updateTabsUnderPath(oldPrefix: string, newPrefix: string): void {
        const normalizedOld = normalize(oldPrefix).replace(/\/$/, '');
        const normalizedNew = normalize(newPrefix).replace(/\/$/, '');
        const prefix = `${normalizedOld}/`;

        for (const tab of [...this.tabs]) {
            if (tab.relPath === normalizedOld) {
                this.updateTabPath(tab.id, normalizedNew);
            } else if (tab.relPath.startsWith(prefix)) {
                const suffix = tab.relPath.slice(prefix.length);
                this.updateTabPath(tab.id, `${normalizedNew}/${suffix}`);
            }
        }
    }

    // Note: closures below read `tab.id` at fire time (not a captured string)
    // so a rename via updateTabPath — which mutates tab.id and re-keys the
    // timer maps — still resolves to the live tab. Capturing tabId as a
    // string would silently break auto-save and typing preview after rename.
    private _scheduleTypingPreview(tab: TabInfo): void {
        // Throttle: if a fire is already scheduled, the latest content will
        // be picked up when it runs — no need to reset the timer (which
        // would push the fire further out and slow the trailing edge).
        if (this._typingPreviewTimers.has(tab.id)) return;
        this._typingPreviewTimers.set(tab.id, setTimeout(() => {
            this._typingPreviewTimers.delete(tab.id);
            this._fireTypingPreview(tab);
        }, TYPING_PREVIEW_INTERVAL));
    }

    private _fireTypingPreview(tab: TabInfo): void {
        if (!this.tabs.includes(tab) || !tab.isEditable || !tab.hasUnsavedChanges) {
            return;
        }
        const version = (this._shadowWriteVersions.get(tab.id) ?? 0) + 1;
        this._shadowWriteVersions.set(tab.id, version);
        void this._writeShadow(tab, version)
            .then(() => this._requestPreview('typing'))
            .catch((err) => logError('shadow write before preview failed:', err));
    }

    private _scheduleIdleSave(tab: TabInfo): void {
        this._clearIdleSave(tab.id);
        if (!settings.autoSaveEnabled) return;
        this._idleSaveTimers.set(tab.id, setTimeout(() => {
            void this.flushTab(tab.id).catch(() => {});
        }, settings.autoSaveDelayMs));
    }

    private _requestPreview(reason: CompileReason): void {
        triggerPreview(reason).mapErr((err) => {
            logError('preview trigger error:', err);
        });
    }

    private async _writeShadowNow(tab: TabInfo): Promise<void> {
        const version = (this._shadowWriteVersions.get(tab.id) ?? 0) + 1;
        this._shadowWriteVersions.set(tab.id, version);
        await this._writeShadow(tab, version);
    }

    private async _flushShadowWrite(tab: TabInfo): Promise<void> {
        const version = this._shadowWriteVersions.get(tab.id);
        if (version === undefined) return;
        await this._writeShadow(tab, version);
    }

    private async _writeShadow(tab: TabInfo, version: number): Promise<void> {
        if (!this.tabs.includes(tab) || !tab.isEditable) return;
        if (this._shadowWriteVersions.get(tab.id) !== version) return;

        const result = await updateFileContent(tab.absPath, tab.content);
        if (result.isErr()) {
            logError('shadow write error:', result.error);
            toast.error(`Shadow update failed for ${tab.name}: ${result.error}`);
            throw new Error(result.error);
        }
        if (this._shadowWriteVersions.get(tab.id) === version) {
            this._shadowWriteVersions.delete(tab.id);
        }
    }

    private _clearIdleSave(id: string): void {
        const timer = this._idleSaveTimers.get(id);
        if (timer !== undefined) {
            clearTimeout(timer);
            this._idleSaveTimers.delete(id);
        }
    }

    private _clearTimers(id: string): void {
        this._shadowWriteVersions.delete(id);
        const typingTimer = this._typingPreviewTimers.get(id);
        if (typingTimer !== undefined) {
            clearTimeout(typingTimer);
            this._typingPreviewTimers.delete(id);
        }
        this._clearIdleSave(id);
    }

    private _moveTimerKey(
        map: Map<string, ReturnType<typeof setTimeout>>,
        oldId: string,
        newId: string,
    ): void {
        const timer = map.get(oldId);
        if (timer === undefined) {
            return;
        }
        map.delete(oldId);
        map.set(newId, timer);
    }

    /** Called by the editor view when the caret moves without the document
     *  changing (click, arrow key, selection). Document changes already
     *  schedule a persist via `handleTabContentChange`, so this only covers the
     *  pure-caret case — without it the stored offset would lag behind wherever
     *  the user last typed. */
    /** Mirror a CodeMirror selection into reactive state.
     *
     *  Separate from `noteCursorMoved`, which exists to schedule a persist and
     *  deliberately only runs for pure caret moves. Panes need the selection on
     *  *every* change, or the outline marker stops tracking the caret as soon
     *  as the user starts typing. */
    noteSelection(tabId: string, from: number, to: number): void {
        if (tabId !== this.activeTabId) return;
        if (this.selection.from === from && this.selection.to === to) return;
        this.selection = { from, to };
    }

    noteCursorMoved(tabId: string): void {
        if (tabId !== this.activeTabId) return;
        workspace.schedulePersistTabs();
    }

    getTabState(): {
        tabs: string[];
        activeTabId: string | null;
        unsaved: Record<string, string>;
        cursor: number | null;
    } {
        // Capture the live buffer of every dirty, editable text tab so it can be
        // restored verbatim after a teardown (hot exit). Clean tabs are omitted
        // — their content is already on disk.
        const unsaved: Record<string, string> = {};
        for (const t of this.tabs) {
            if (t.isEditable && t.hasUnsavedChanges) {
                unsaved[t.relPath] = t.content;
            }
        }
        // Caret of the active tab, read live from its CodeMirror view. Null for
        // an image / unsupported / not-yet-mounted tab — those have no caret to
        // restore.
        const cursor =
            this.activeTabId !== null ? (this.cursorProvider?.(this.activeTabId) ?? null) : null;

        return {
            tabs: this.tabs.map((t) => t.relPath),
            activeTabId: this.activeTabId,
            unsaved,
            cursor,
        };
    }

    get filePath(): string | null { return this.activeTab?.absPath ?? null; }
    get viewMode(): ViewMode { return this.activeTab?.viewMode ?? 'text'; }
    get isEditable(): boolean { return this.activeTab?.isEditable ?? false; }
    get isLoading(): boolean { return this.activeTab?.isLoading ?? false; }
    get hasUnsavedChanges(): boolean { return this.activeTab?.hasUnsavedChanges ?? false; }
    get imageSrc(): string | null { return this.activeTab?.imageSrc ?? null; }
    get fileContent(): string { return this.activeTab?.content ?? ''; }
}

export const editor = new EditorStore();
