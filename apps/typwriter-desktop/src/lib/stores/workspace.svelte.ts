import { err, ResultAsync } from 'neverthrow';
import {
    createFile,
    createFolder,
    deleteFile,
    deleteFolder,
    getFileTree,
    getWorkspaceTabs,
    moveFile,
    moveFolder,
    openFolder,
    openDocument,
    closeSession,
    renameFile,
    saveWorkspaceTabs,
    setMainFile,
    triggerPreview,
} from '#lib/ipc/commands.ts';
import { onWorkspaceFilesChanged, onDocumentDependenciesChanged, type UnlistenFn } from '#lib/ipc/events.ts';
import type { FileTreeEntry, WorkspaceFileChange } from '#lib/types.ts';
import { logError } from '#lib/logger.ts';
import { bibliography } from '#lib/stores/bibliography.svelte.ts';
import { documentScope } from '#lib/stores/document-scope.svelte.ts';
import { snippets } from '#lib/stores/snippets.svelte.ts';
import { crossWindowState } from '#lib/ipc/cross-window-state.svelte.ts';
import { editor } from './editor.svelte';
import { linkUpdates } from './link-updates.svelte';
import { preview } from './preview.svelte';
import type { PathMove } from '#lib/link-updates.ts';
import { importFilesToWorkspace } from '#lib/services/workspace-file-service.ts';
import { importDroppedFiles, type DroppedFile } from '#lib/services/drop-import.ts';
import { normalize, basename, dirname } from '#lib/paths.ts';
import { SerialQueue } from '#lib/async.ts';

// Re-exported for back-compat with existing `from '#lib/stores/workspace.svelte.ts'`
// imports. New code should import from `#lib/paths.ts` directly.
export { normalize, basename, dirname };

export interface FileNode {
    name: string;
    path: string;
    is_dir: boolean;
    children: FileNode[];
    expanded: boolean;
}

function entryToNode(entry: FileTreeEntry, expandedPaths: Set<string>): FileNode {
    const path = normalize(entry.path);
    return {
        name: entry.name,
        path,
        is_dir: entry.is_dir,
        expanded: expandedPaths.has(path),
        children: entry.children.map((child) => entryToNode(child, expandedPaths)),
    };
}

function collectExpandedPaths(nodes: FileNode[], result: Set<string> = new Set()): Set<string> {
    for (const node of nodes) {
        if (node.is_dir && node.expanded) {
            result.add(node.path);
        }
        collectExpandedPaths(node.children, result);
    }
    return result;
}

export function filterTree(nodes: FileNode[], query: string): FileNode[] {
    if (!query.trim()) {
        return nodes;
    }
    const q = query.toLowerCase();
    return nodes.flatMap((node) => {
        if (node.is_dir) {
            const filteredChildren = filterTree(node.children, query);
            if (filteredChildren.length > 0) {
                return [{ ...node, expanded: true, children: filteredChildren }];
            }
            if (node.name.toLowerCase().includes(q)) {
                return [{ ...node, expanded: true }];
            }
            return [];
        }
        return node.name.toLowerCase().includes(q) ? [node] : [];
    });
}

function walkAndSetExpanded(nodes: FileNode[], value: boolean): void {
    for (const node of nodes) {
        if (node.is_dir) {
            node.expanded = value;
            walkAndSetExpanded(node.children, value);
        }
    }
}

function hasExpandedFolder(nodes: FileNode[]): boolean {
    for (const node of nodes) {
        if (node.is_dir) {
            if (node.expanded) return true;
            if (hasExpandedFolder(node.children)) return true;
        }
    }
    return false;
}

function findNode(nodes: FileNode[], path: string): FileNode | null {
    for (const node of nodes) {
        if (node.path === path) {
            return node;
        }
        const found = findNode(node.children, path);
        if (found) {
            return found;
        }
    }
    return null;
}

function rewritePath(path: string, src: string, dst: string, isDir: boolean): string | null {
    const normalizedPath = normalize(path);
    const normalizedSrc = normalize(src).replace(/\/$/, '');
    const normalizedDst = normalize(dst).replace(/\/$/, '');
    if (!isDir) {
        return normalizedPath === normalizedSrc ? normalizedDst : null;
    }
    if (normalizedPath === normalizedSrc) {
        return normalizedDst;
    }
    const prefix = `${normalizedSrc}/`;
    if (!normalizedPath.startsWith(prefix)) {
        return null;
    }
    return `${normalizedDst}/${normalizedPath.slice(prefix.length)}`;
}

class WorkspaceStore {
    // `$state.raw` means Svelte won't deep-proxy the tree (it can be large).
    // To trigger reactivity after a localized mutation like flipping
    // `node.expanded`, reassign the top-level reference (`this.tree = […this.tree]`)
    // — that's a deliberate idiom here, not a missed deep clone. Children are
    // intentionally shared between the old and new array.
    tree = $state.raw<FileNode[]>([]);
    // Cross-window: the settings and diff windows are separate webviews with
    // their own store instances, and both need to know which project is open —
    // settings so it can offer the project scope for snippets, the rest so
    // `toAbs`/`toRel` resolve. Only `_init`/`_leave` in the main window ever
    // write it; the other windows pick it up through the snapshot handshake.
    private _rootPath = crossWindowState<string | null>('workspace:rootPath', null);
    get rootPath(): string | null { return this._rootPath.value; }
    set rootPath(v: string | null) { this._rootPath.set(v); }
    private _mainFile = crossWindowState<string | null>('workspace:mainFile', null);
    get mainFile(): string | null { return this._mainFile.value; }
    set mainFile(v: string | null) { this._mainFile.set(v); }
    private _documentPath = crossWindowState<string | null>('workspace:documentPath', null);
    get documentPath(): string | null { return this._documentPath.value; }
    set documentPath(v: string | null) { this._documentPath.set(v); }
    get isStandalone(): boolean { return this.documentPath !== null; }
    get sessionKey(): string | null { return this.documentPath ?? this.rootPath; }
    activeFilePath = $state<string | null>(null);
    searchQuery = $state('');
    dragSrcPath = $state<string | null>(null);
    /// True from the moment a workspace is opened until its critical open
    /// phase settles (success or failure). The home page disables every
    /// other entry point while this is up so a slow open can't be doubled.
    opening = $state(false);
    /// True while the critical open phase (teardown, watcher listener,
    /// `open_folder`, main-file restore, tab restoration) is still running.
    /// The workspace page covers itself with a loading overlay until this
    /// clears — by which point the previously-open tabs and the active
    /// tab's content are on screen — which is what lets navigation happen
    /// optimistically on click.
    hydrating = $state(false);

    filteredTree = $derived(filterTree(this.tree, this.searchQuery));
    anyFolderExpanded = $derived(hasExpandedFolder(this.tree));

    private _filesChangedUnlisten: UnlistenFn | null = null;
    private _dependenciesUnlisten: UnlistenFn | null = null;
    private _generation = 0;
    private _refreshTimer: ReturnType<typeof setTimeout> | null = null;
    private _persistTabsTimer: ReturnType<typeof setTimeout> | null = null;
    private _opQueue = new SerialQueue();
    /** Root of the workspace the backend currently has open, set only once
     *  `open_folder` has succeeded. Lets a repeated open of that same folder
     *  be recognised as a no-op. */
    private _openedRoot: string | null = null;

    toAbs(path: string): string {
        if (!this.rootPath) {
            return path;
        }
        const normalized = normalize(path);
        if (/^([A-Za-z]:\/|\/)/.test(normalized)) {
            return normalized;
        }
        return `${this.rootPath.replace(/\/$/, '')}/${normalized}`;
    }

    toRel(absPath: string): string {
        if (!this.rootPath) {
            return absPath;
        }
        const normalized = normalize(absPath);
        const prefix = this.rootPath.endsWith('/') ? this.rootPath : `${this.rootPath}/`;
        if (/^[A-Za-z]:\//.test(prefix)) {
            return normalized.toLowerCase().startsWith(prefix.toLowerCase())
                ? normalized.slice(prefix.length)
                : normalized;
        }
        return normalized.startsWith(prefix) ? normalized.slice(prefix.length) : normalized;
    }

    init(root: string): ResultAsync<void, string> {
        this.opening = true;
        this.hydrating = true;
        return ResultAsync.fromPromise(
            this._opQueue.run(() => this._init(root)),
            (err) => String(err),
        );
    }

    leave(): ResultAsync<void, string> {
        this.hydrating = true;
        return ResultAsync.fromPromise(
            this._opQueue.run(async () => {
                this.hydrating = true;
                try { await this._leave(); }
                finally { this.hydrating = false; }
            }),
            (err) => String(err),
        );
    }

    openDocument(path: string, root?: string): ResultAsync<void, string> {
        this.opening = true;
        this.hydrating = true;
        return ResultAsync.fromPromise(this._opQueue.run(async () => {
            this.opening = true;
            this.hydrating = true;
            try {
                if (this.documentPath === normalize(path) && (!root || this.rootPath === normalize(root))) return;
                await editor.flushAllTabs();
                await this._persistTabsNow();
                const previousDocument = this.documentPath;
                const previousRoot = this.rootPath;
                const result = await openDocument(path, root);
                if (result.isErr()) throw new Error(result.error);
                this._openedRoot = null;
                await editor.reset();
                this._generation++;
                this._disposeFilesChangedListener();
                this._clearRefreshTimer();
                this._clearPersistTabsTimer();
                preview.clear();
                bibliography.clear();
                documentScope.clear();
                snippets.reset();
                this.tree = [];
                this.documentPath = normalize(result.value.path);
                this.rootPath = normalize(result.value.root);
                this.mainFile = normalize(result.value.mainFile);
                this.activeFilePath = null;
                this.searchQuery = '';
                const shouldRestoreTabs =
                    previousDocument !== this.documentPath || previousRoot === this.rootPath;
                await Promise.all([
                    this._listenForChanges(),
                    shouldRestoreTabs ? this._restoreTabs(result.value.sessionKey) : Promise.resolve(),
                ]);
                if (!editor.tabs.length && this.mainFile) {
                    const opened = await this.openFile(this.mainFile);
                    if (opened.isErr()) throw new Error(opened.error);
                }
                void this._persistTabsNow();
                void this.refreshTree();
                const compile = await triggerPreview('main_file');
                if (compile.isErr()) logError('Starting document preview failed:', compile.error);
            } finally {
                this.opening = false;
                this.hydrating = false;
            }
        }), (error) => String(error));
    }

    private async _listenForChanges(): Promise<void> {
        const generation = this._generation;
        const [filesResult, depsResult] = await Promise.all([
            onWorkspaceFilesChanged((payload) => {
                if (generation === this._generation) void this._applyExternalChanges(payload.changes);
            }),
            this.isStandalone
                ? onDocumentDependenciesChanged(() => {
                      if (generation === this._generation) this._scheduleTreeRefresh();
                  })
                : Promise.resolve(null),
        ]);
        if (filesResult.isOk()) this._filesChangedUnlisten = filesResult.value;
        else logError('onWorkspaceFilesChanged listener failed:', filesResult.error);
        if (depsResult) {
            if (depsResult.isOk()) this._dependenciesUnlisten = depsResult.value;
            else logError('document dependencies listener failed:', depsResult.error);
        }
    }

    /// Open flow, split so navigation never waits on hydration. The home
    /// page navigates optimistically on click and this runs concurrently:
    ///
    ///  * critical — everything that must be on screen before the overlay
    ///    lifts: previous-session teardown, watcher listener, `open_folder`
    ///    IPC, main-file restore, and the restored tab bar with the active
    ///    tab's content loaded.
    ///  * deferred — the file-tree walk for the sidebar. Runs immediately
    ///    after the critical phase *through the same serial queue*, so a fast
    ///    `leave()` or re-open can never interleave with it.
    private async _init(root: string): Promise<void> {
        this.opening = true;
        this.hydrating = true;
        try {
            // A second click on the same workspace (a double-click lands the
            // second one after the first open has already finished) must not
            // tear the session down and open it again: that throws away the
            // compile in flight, re-reads every file, and the new
            // `open_folder` then waits behind the very compile it obsoleted.
            if (this._openedRoot === normalize(root) && !this.isStandalone) return;
            await this._initCriticalPhase(root);
            void this._opQueue
                .run(() => this._initDeferredPhase(root))
                .catch((err) => logError('Workspace hydration failed:', err));
        } finally {
            // Cleared on both paths: success lets the workspace overlay drop;
            // failure does too before the caller bounces back home.
            this.hydrating = false;
            this.opening = false;
        }
    }

    private async _initCriticalPhase(root: string): Promise<void> {
        await editor.flushAllTabs();
        await this._persistTabsNow();
        await editor.reset();
        this._generation++;
        this._clearPersistTabsTimer();
        bibliography.clear();
        documentScope.clear();
        snippets.reset();
        preview.clear();
        this._disposeFilesChangedListener();
        this._clearRefreshTimer();

        this._openedRoot = null;
        this.documentPath = null;
        this.rootPath = normalize(root);
        this.tree = [];
        this.mainFile = null;
        this.activeFilePath = null;

        // Run watcher subscription, backend `open_folder`, and persisted tab
        // metadata lookup concurrently instead of sequentially.
        const [, openResult, tabsResult] = await Promise.all([
            this._listenForChanges(),
            openFolder(root),
            getWorkspaceTabs(root),
        ]);
        if (openResult.isErr()) {
            this._disposeFilesChangedListener();
            this._generation++;
            this.rootPath = null;
            throw new Error(openResult.error);
        }
        this._openedRoot = normalize(root);

        if (openResult.value) {
            this.mainFile = normalize(openResult.value);
        }

        // Part of the critical phase by design: when the overlay lifts, the
        // tab bar is populated and the active tab's content is already on
        // screen.
        if (tabsResult.isErr()) {
            logError('getWorkspaceTabs failed:', tabsResult.error);
        } else if (tabsResult.value) {
            const [tabPaths, activeTabId, unsaved, cursor] = tabsResult.value;
            await editor.restoreTabs(tabPaths, activeTabId, unsaved ?? {}, cursor ?? null);
            if (editor.activeTab) {
                this.activeFilePath = editor.activeTab.relPath;
            }
        }
    }

    private async _initDeferredPhase(root: string): Promise<void> {
        // The workspace may have been left again while this sat queued.
        if (this.rootPath !== normalize(root) || this.isStandalone) return;

        // Post-navigation failures are non-fatal by design: an unreadable
        // tree leaves the sidebar empty rather than bouncing the user back
        // out of a workspace that is otherwise open and usable.
        const refreshResult = await this.refreshTree();
        if (refreshResult.isErr()) {
            logError('refreshTree during open failed:', refreshResult.error);
        }
    }

    private async _restoreTabs(root: string): Promise<void> {
        const result = await getWorkspaceTabs(root);
        if (result.isErr()) {
            logError('getWorkspaceTabs failed:', result.error);
            return;
        }
        const data = result.value;
        if (!data) return;

        const [tabPaths, activeTabId, unsaved, cursor] = data;
        // Loads every tab's content concurrently, activates the saved tab and
        // restores its caret.
        await editor.restoreTabs(tabPaths, activeTabId, unsaved ?? {}, cursor ?? null);

        if (editor.activeTab) {
            this.activeFilePath = editor.activeTab.relPath;
        }
    }

    private async _leave(): Promise<void> {
        await editor.flushAllTabs();
        await this._persistTabsNow();
        this._disposeFilesChangedListener();
        this._clearRefreshTimer();
        await editor.reset();
        this._generation++;
        const closed = await closeSession();
        if (closed.isErr()) throw new Error(closed.error);
        this._openedRoot = null;
        preview.clear();
        this._clearPersistTabsTimer();
        bibliography.clear();
        documentScope.clear();
        snippets.reset();
        this.tree = [];
        this.rootPath = null;
        this.documentPath = null;
        this.mainFile = null;
        this.activeFilePath = null;
        this.searchQuery = '';
        this.dragSrcPath = null;
        this.opening = false;
        this.hydrating = false;
    }

    refreshTree(): ResultAsync<void, string> {
        const generation = this._generation;
        return getFileTree().map((entries) => {
            if (generation !== this._generation) return;
            const expandedPaths = collectExpandedPaths(this.tree);
            this.tree = entries.map((entry) => entryToNode(entry, expandedPaths));
            // A `.bib`/`.yml`, a `.typ` or `snippets.json` may have been
            // added, removed or edited outside the app. Fire-and-forget: all
            // are completion enhancements, and nothing here should wait on
            // reading them.
            void bibliography.refresh();
            void documentScope.refresh();
            void snippets.refresh();
        });
    }

    openFile(path: string): ResultAsync<void, string> {
        return editor.openFile(path).map(() => {
            this.activeFilePath = path;
        });
    }

    setMainFileAction(path: string): ResultAsync<void, string> {
        const ext = path.split('.').pop()?.toLowerCase();
        const onlyTypError = err(`Only .typ files can be set as main file, but got .${ext}`);
        if (ext !== 'typ') {
            return ResultAsync.fromPromise(Promise.reject(onlyTypError.error), () => onlyTypError.error);
        }

        return setMainFile(normalize(path))
            .andThen(() => triggerPreview('main_file'))
            .map(() => {
                this.mainFile = normalize(path);
                // Scope is derived from the main file; the file facts are
                // already cached, so this costs no IPC.
                documentScope.recompute();
                // A different document starts at its own beginning. Published
                // as a scroll target rather than a bare `visiblePage` write so
                // the pane and any popout go through the normal jump path: the
                // counter reads 1/N, the backend is told to render page 1
                // first, and the container actually snaps to the top — without
                // that, the next scroll event would stamp the old page number
                // right back. Instant, not smooth: the reader isn't travelling
                // there, the document changed under them.
                preview.scrollTarget = { page: 0, x: 0, y: 0, instant: true };
            });
    }

    createFileAction(path: string): ResultAsync<void, string> {
        return createFile(normalize(path)).andThen(() => this.refreshTree());
    }

    createFolderAction(path: string): ResultAsync<void, string> {
        return createFolder(normalize(path)).andThen(() => this.refreshTree());
    }

    deleteFileAction(path: string): ResultAsync<void, string> {
        return ResultAsync.fromPromise(this._deleteFile(path), (err) => String(err));
    }

    private async _deleteFile(path: string): Promise<void> {
        const result = await deleteFile(normalize(path));
        if (result.isErr()) {
            throw new Error(result.error);
        }

        const normalized = normalize(path);
        if (editor.tabs.find((tab) => tab.id === normalized)) {
            await editor.closeTab(normalized, { flush: false });
        }
        if (this.activeFilePath === normalized) {
            this.activeFilePath = editor.activeTab?.relPath ?? null;
        }
        if (this.mainFile === normalized) {
            this.mainFile = null;
            triggerPreview('main_file').mapErr((err) => {
                logError('preview trigger after main file delete failed:', err);
            });
        }

        const refreshResult = await this.refreshTree();
        if (refreshResult.isErr()) {
            throw new Error(refreshResult.error);
        }
    }

    deleteFolderAction(path: string): ResultAsync<void, string> {
        return ResultAsync.fromPromise(this._deleteFolder(path), (err) => String(err));
    }

    private async _deleteFolder(path: string): Promise<void> {
        const result = await deleteFolder(normalize(path));
        if (result.isErr()) {
            throw new Error(result.error);
        }

        const prefix = `${normalize(path)}/`;
        for (const tab of [...editor.tabs]) {
            if (tab.relPath.startsWith(prefix)) {
                await editor.closeTab(tab.id, { flush: false });
            }
        }

        if (this.activeFilePath?.startsWith(prefix)) {
            this.activeFilePath = editor.activeTab?.relPath ?? null;
        }
        if (this.mainFile?.startsWith(prefix)) {
            this.mainFile = null;
            triggerPreview('main_file').mapErr((err) => {
                logError('preview trigger after main folder delete failed:', err);
            });
        }

        const refreshResult = await this.refreshTree();
        if (refreshResult.isErr()) {
            throw new Error(refreshResult.error);
        }
    }

    renameAction(src: string, newName: string): ResultAsync<void, string> {
        return ResultAsync.fromPromise(this._renameAction(src, newName), (err) => String(err));
    }

    private async _renameAction(src: string, newName: string): Promise<void> {
        const dir = dirname(src);
        const dst = dir ? `${dir}/${newName}` : newName;
        // A folder rename is a folder move in place: `move_folder` claims every
        // file inside for the watcher and carries the main file along, and
        // `_moveAction` remaps the tabs beneath it. The file path below only
        // knows how to follow a single tab.
        if (findNode(this.tree, normalize(src))?.is_dir) {
            return this._moveAction(src, dst, true);
        }

        const result = await renameFile(normalize(src), normalize(dst));
        if (result.isErr()) {
            throw new Error(result.error);
        }

        const normalizedSrc = normalize(src);
        if (editor.tabs.find((tab) => tab.id === normalizedSrc)) {
            editor.updateTabPath(normalizedSrc, dst);
        }
        if (this.activeFilePath === normalizedSrc) {
            this.activeFilePath = normalize(dst);
        }
        const movedMain = this.mainFile === normalizedSrc;
        if (movedMain) {
            this.mainFile = normalize(dst);
        }

        if (movedMain) {
            triggerPreview('main_file').mapErr((err) => {
                logError('preview trigger after main file rename failed:', err);
            });
        }

        // Tabs follow above; this fixes the links in files. Not awaited — the
        // rename is done, and the link store reports on its own.
        void linkUpdates.afterMove([{ from: normalizedSrc, to: normalize(dst), isDir: false }]);

        const refreshResult = await this.refreshTree();
        if (refreshResult.isErr()) {
            throw new Error(refreshResult.error);
        }
    }

    moveAction(src: string, dst: string, is_dir: boolean): ResultAsync<void, string> {
        return ResultAsync.fromPromise(this._moveAction(src, dst, is_dir), (err) => String(err));
    }

    private async _moveAction(src: string, dst: string, is_dir: boolean): Promise<void> {
        const result = is_dir
            ? await moveFolder(normalize(src), normalize(dst))
            : await moveFile(normalize(src), normalize(dst));
        if (result.isErr()) {
            throw new Error(result.error);
        }

        if (is_dir) {
            editor.updateTabsUnderPath(src, dst);
        } else {
            const normalizedSrc = normalize(src);
            if (editor.tabs.find((tab) => tab.id === normalizedSrc)) {
                editor.updateTabPath(normalizedSrc, dst);
            }
        }

        this.activeFilePath = this.activeFilePath
            ? rewritePath(this.activeFilePath, src, dst, is_dir) ?? this.activeFilePath
            : null;
        const nextMainFile = this.mainFile
            ? rewritePath(this.mainFile, src, dst, is_dir) ?? this.mainFile
            : null;
        const movedMain = this.mainFile !== nextMainFile;
        this.mainFile = nextMainFile;

        if (movedMain) {
            triggerPreview('main_file').mapErr((err) => {
                logError('preview trigger after moving main path failed:', err);
            });
        }

        void linkUpdates.afterMove([{ from: normalize(src), to: normalize(dst), isDir: is_dir }]);

        const refreshResult = await this.refreshTree();
        if (refreshResult.isErr()) {
            throw new Error(refreshResult.error);
        }
    }

    async importFilesAction(destDir: string): Promise<void> {
        await importFilesToWorkspace(normalize(destDir));

        const refreshResult = await this.refreshTree();
        if (refreshResult.isErr()) {
            throw new Error(refreshResult.error);
        }
    }

    /** Copy files dropped from outside the app into `destDir` (`''` = the
     *  workspace root). Resolves to the workspace-relative paths written —
     *  a name that collided with an existing entry lands under a suffixed one. */
    async importDroppedAction(destDir: string, files: DroppedFile[]): Promise<string[]> {
        if (!this.rootPath) throw new Error('No workspace open');
        const written = await importDroppedFiles(normalize(destDir), files);

        const refreshResult = await this.refreshTree();
        if (refreshResult.isErr()) {
            throw new Error(refreshResult.error);
        }
        return written;
    }

    toggleFolder(path: string): void {
        const node = findNode(this.tree, path);
        if (node?.is_dir) {
            node.expanded = !node.expanded;
            this.tree = [...this.tree];
        }
    }

    expandAll(): void {
        walkAndSetExpanded(this.tree, true);
        this.tree = [...this.tree];
    }

    collapseAll(): void {
        walkAndSetExpanded(this.tree, false);
        this.tree = [...this.tree];
    }

    private async _persistTabsNow(): Promise<void> {
        this._clearPersistTabsTimer();
        if (!this.rootPath) return;
        const state = editor.getTabState();
        const result = await saveWorkspaceTabs(state.tabs, state.activeTabId, state.unsaved, state.cursor, this.sessionKey);
        if (result.isErr()) throw new Error(`Could not preserve the current session: ${result.error}`);
    }

    persistTabs(): void {
        if (this.hydrating) return;
        void this._persistTabsNow().catch((error) => logError('saveWorkspaceTabs failed:', error));
    }

    schedulePersistTabs(): void {
        if (this.hydrating) return;
        if (this._persistTabsTimer !== null) {
            clearTimeout(this._persistTabsTimer);
        }
        this._persistTabsTimer = setTimeout(() => {
            this._persistTabsTimer = null;
            this.persistTabs();
        }, 300);
    }

    /** Handle one batch from the filesystem watcher: something outside the
     *  editor created, changed, renamed, or deleted files in the workspace.
     *
     *  The tree refresh stays debounced — a checkout or an `npm install` arrives
     *  as a long series of batches, and re-walking the workspace for each would
     *  make the sidebar thrash — but the open tabs are reconciled immediately: a
     *  buffer showing text that is no longer on disk is the bug this exists to
     *  fix, and those reads are per affected file rather than per workspace.
     *
     *  The backend follows the *main file* through the same batch itself (see
     *  `WorkspaceState::reconcile_main_file`), so what happens here is only the
     *  local mirror of it. */
    private async _applyExternalChanges(changes: WorkspaceFileChange[]): Promise<void> {
        this._scheduleTreeRefresh();

        const moves: PathMove[] = [];
        for (const change of changes) {
            if (change.kind === 'renamed' && change.to) {
                const from = normalize(this.toRel(change.path));
                const to = normalize(this.toRel(change.to));
                this._followExternalRename(from, to, change.isDir);
                moves.push({ from, to, isDir: change.isDir });
            } else if (change.kind === 'removed') {
                this._forgetExternallyRemoved(this.toRel(change.path));
            }
        }

        await editor.applyExternalChanges(changes);

        // Only offered, never applied unasked: whatever moved the files may
        // have fixed the links itself. Planned after the tabs followed, so
        // the open buffers are keyed by their new paths.
        void linkUpdates.afterExternalMoves(moves);

        // The editor may have closed the tab the sidebar was highlighting, or
        // carried it to a new path; either way the active tab is the truth.
        this.activeFilePath = editor.activeTab?.relPath ?? null;
    }

    private _followExternalRename(src: string, dst: string, isDir: boolean): void {
        this.activeFilePath = this.activeFilePath
            ? (rewritePath(this.activeFilePath, src, dst, isDir) ?? this.activeFilePath)
            : null;
        this.mainFile = this.mainFile
            ? (rewritePath(this.mainFile, src, dst, isDir) ?? this.mainFile)
            : null;
    }

    /** A removed path takes everything beneath it, so descendants are matched by
     *  prefix. For a file that costs nothing: a file path can never be a prefix
     *  of another path. */
    private _forgetExternallyRemoved(rel: string): void {
        const removed = normalize(rel).replace(/\/$/, '');
        const covers = (path: string | null): boolean =>
            path !== null && (path === removed || path.startsWith(`${removed}/`));

        if (covers(this.activeFilePath)) {
            this.activeFilePath = null;
        }
        if (covers(this.mainFile) && !this.isStandalone) {
            this.mainFile = null;
            // The backend has already cleared its own pointer and dropped the
            // cached document; this repaints the pane to match.
            triggerPreview('main_file').mapErr((err) => {
                logError('preview trigger after external main file delete failed:', err);
            });
        }
    }

    private _scheduleTreeRefresh(): void {
        this._clearRefreshTimer();
        this._refreshTimer = setTimeout(() => {
            this._refreshTimer = null;
            this.refreshTree().mapErr((err) => {
                logError('refreshTree after workspace changes failed:', err);
            });
        }, 120);
    }

    private _clearRefreshTimer(): void {
        if (this._refreshTimer !== null) {
            clearTimeout(this._refreshTimer);
            this._refreshTimer = null;
        }
    }

    private _clearPersistTabsTimer(): void {
        if (this._persistTabsTimer !== null) {
            clearTimeout(this._persistTabsTimer);
            this._persistTabsTimer = null;
        }
    }

    private _disposeFilesChangedListener(): void {
        this._filesChangedUnlisten?.();
        this._filesChangedUnlisten = null;
        this._dependenciesUnlisten?.();
        this._dependenciesUnlisten = null;
    }
}

export const workspace = new WorkspaceStore();
