// Shared logic for the file tree component. `filetree.svelte` wires this
// controller up and supplies its own rendering — context menu, create-flow,
// toolbar.
//
// The controller owns the Pierre tree instance, the menu state, and all
// workspace action handlers.

import { tick } from 'svelte';
import { FILE_TREE_DEFAULT_ITEM_HEIGHT, FileTree } from '@pierre/trees';
import type {
    ContextMenuAnchorRect,
    ContextMenuItem,
    FileTreeDirectoryHandle,
    FileTreeDropResult,
    FileTreeItemHandle,
    FileTreeRenameEvent,
} from '@pierre/trees';
import { toast } from 'svelte-sonner';

import { workspace, type FileNode } from '#lib/stores/workspace.svelte.ts';
import { basename, dirname, ensureTypExtension, normalize } from '#lib/paths.ts';
import { editor } from '#lib/stores/editor.svelte.ts';
import { exportWorkspaceWithPicker } from '#lib/services/export-service.ts';
import {
    collectDroppedFiles,
    hasExternalFiles,
    type DroppedFile,
} from '#lib/services/drop-import.ts';
import {
    canMoveAnyToRoot,
    findRowInPath,
    isEmptySpacePath,
    isRootFileRow,
    normalizeDraggedPaths,
    stripSlash,
} from './filetree-root.ts';

export type MenuState =
    | {
          kind: 'item';
          item: ContextMenuItem;
          rect: ContextMenuAnchorRect;
          close: (options?: { restoreFocus?: boolean }) => void;
      }
    | {
          kind: 'root';
          rect: ContextMenuAnchorRect;
          close: (options?: { restoreFocus?: boolean }) => void;
      };

export type ContextMenuTriggerMode = 'right-click' | 'both';
export type ContextMenuButtonVisibility = 'always' | 'when-needed';

export interface FiletreeControllerOptions {
    contextMenuTriggerMode: ContextMenuTriggerMode;
    contextMenuButtonVisibility: ContextMenuButtonVisibility;
    /** Called when a new item is being created and the caller should
     *  collect a name from the user (e.g. a dialog flow). When
     *  `null`, the controller falls back to Pierre's inline rename. */
    onRequestCreate?: ((parent: string, kind: 'file' | 'folder') => void) | null;
}

function asDir(item: FileTreeItemHandle | null): FileTreeDirectoryHandle | null {
    return item && item.isDirectory() ? (item as FileTreeDirectoryHandle) : null;
}

function flattenPaths(nodes: FileNode[], out: string[] = []): string[] {
    for (const n of nodes) {
        if (n.is_dir) {
            out.push(`${n.path}/`);
            flattenPaths(n.children, out);
        } else {
            out.push(n.path);
        }
    }
    return out;
}

function dirPaths(paths: readonly string[]): string[] {
    return paths.filter((p) => p.endsWith('/'));
}

function pathIsDir(path: string): boolean {
    function walk(nodes: FileNode[]): boolean {
        for (const n of nodes) {
            if (n.path === path) return n.is_dir;
            if (walk(n.children)) return true;
        }
        return false;
    }
    return walk(workspace.tree);
}

function ancestorDirsOf(path: string): string[] {
    const out: string[] = [];
    const norm = normalize(path);
    let i = norm.indexOf('/');
    while (i !== -1) {
        out.push(`${norm.slice(0, i)}/`);
        i = norm.indexOf('/', i + 1);
    }
    return out;
}

function initialExpandedFromTabs(): string[] {
    const set = new Set<string>();
    for (const tab of editor.tabs) {
        for (const dir of ancestorDirsOf(tab.relPath)) set.add(dir);
    }
    if (workspace.activeFilePath) {
        for (const dir of ancestorDirsOf(workspace.activeFilePath)) set.add(dir);
    }
    return [...set];
}

function pathsEqual(a: readonly string[], b: readonly string[]): boolean {
    if (a.length !== b.length) return false;
    for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false;
    return true;
}

export class FiletreeController {
    private tree: FileTree | null = null;
    private currentPaths: string[] = [];
    // Placeholder paths created via `tree.add()` so `onRename` can route
    // them to `createFile/Folder` instead of `rename`.
    private pendingCreatePaths = new Set<string>();

    expandedDirs = $state(new Set<string>());
    menuState = $state<MenuState | null>(null);
    exportingWorkspace = $state(false);

    /** True while files from outside the app hover over the tree — the mount
     *  paints a ring so it's clear the whole panel is a drop target. */
    externalDropActive = $state(false);
    /** True while an internal tree drag hovers over the root drop area (empty
     *  space or a root-level file) with at least one nested item being moved. */
    rootDropActive = $state(false);
    /** True while a dropped batch is being copied in. */
    importingDrop = $state(false);

    /** Paths currently being dragged inside the tree, captured on dragstart
     *  because Pierre clears its drag session before `drop` bubbles out of
     *  the shadow root. */
    private internalDraggedPaths: string[] | null = null;
    /** The row currently marked as the external-drop target, so the marker can
     *  be taken off again when the pointer moves on. */
    private externalDropRow: HTMLElement | null = null;
    private treeMount: HTMLElement | null = null;

    private options: FiletreeControllerOptions;

    constructor(options: FiletreeControllerOptions) {
        this.options = options;
    }

    // ─── Tree lifecycle ──────────────────────────────────────────────────

    /** `scale` is the interface font size relative to the 16px the layout was
     *  designed at. Pierre virtualizes on a fixed pixel row height, so the
     *  tree has to be told the size up front and remounted when it changes. */
    mount(container: HTMLDivElement, scale = 1): void {
        const initialPaths = flattenPaths(workspace.tree);
        this.currentPaths = initialPaths;

        this.tree = new FileTree({
            paths: initialPaths,
            icons: { set: 'complete', colored: true },
            density: scale,
            itemHeight: Math.round(FILE_TREE_DEFAULT_ITEM_HEIGHT * scale),
            search: true,
            initialSelectedPaths: workspace.activeFilePath ? [workspace.activeFilePath] : [],
            initialExpandedPaths: initialExpandedFromTabs(),
            renderRowDecoration: ({ item }) => {
                if (item.kind === 'directory') return null;
                if (workspace.mainFile === stripSlash(item.path)) {
                    return { text: '●', title: 'Main file' };
                }
                return null;
            },
            dragAndDrop: {
                canDrop: ({ target }) => target.kind === 'directory' || target.kind === 'root',
                onDropComplete: (event) => this.handleDropComplete(event),
                onDropError: (error) => toast.error(`Move failed: ${error}`),
            },
            renaming: {
                onRename: (event) => this.handleRenameOrCreate(event),
                onError: (error) => toast.error(`Rename failed: ${error}`),
            },
            composition: {
                contextMenu: {
                    enabled: true,
                    triggerMode: this.options.contextMenuTriggerMode,
                    buttonVisibility: this.options.contextMenuButtonVisibility,
                    onOpen: (item, ctx) => {
                        this.menuState = { kind: 'item', item, rect: ctx.anchorRect, close: ctx.close };
                    },
                    onClose: () => {
                        if (this.menuState?.kind === 'item') {
                            this.menuState = null;
                        }
                    },
                },
            },
            unsafeCSS: `
                /* The truncation "…" marker masks the cut-off character beneath
                   it. On translucent surfaces (glass theme) the package default
                   (--trees-bg) lets that character bleed through, so glass
                   supplies an opaque --trees-marker-bg; other themes fall back
                   to --trees-bg. Set on the container so the marker and its
                   fade edges (which derive from --truncate-marker-background-color)
                   both pick it up. */
                [data-truncate-container] {
                    --truncate-marker-background-color: var(--trees-marker-bg, var(--trees-bg));
                }
                [data-item-section="decoration"] span {
                    display: inline-flex;
                    align-items: center;
                    justify-content: center;
                    font-size: 1rem;
                    line-height: 1;
                    color: #f59e0b;
                }
                [data-file-tree-search-container] {
                    padding-bottom: var(--trees-item-row-gap);
                    border-bottom: 1px solid var(--trees-border-color);
                }
            `,
            onSelectionChange: (paths) => {
                if (paths.length !== 1) return;
                const p = paths[0];
                if (p.endsWith('/')) return;
                if (this.pendingCreatePaths.has(p)) return;
                if (p === workspace.activeFilePath) return;
                workspace
                    .openFile(p)
                    .mapErr((err) => toast.error(`Failed to open file: ${err}`));
            },
        });

        this.tree.render({ containerWrapper: container });
        this.tree.subscribe(() => this.refreshExpandedDirs());

        this.treeMount = container;
        container.addEventListener('contextmenu', this.onEmptySpaceContextMenu);
        container.addEventListener('dragstart', this.onInternalDragStart);
        container.addEventListener('dragenter', this.onInternalDragOver);
        container.addEventListener('dragover', this.onInternalDragOver);
        container.addEventListener('dragleave', this.onInternalDragLeave);
        container.addEventListener('drop', this.onInternalDrop);
        container.addEventListener('dragenter', this.onExternalDragOver);
        container.addEventListener('dragover', this.onExternalDragOver);
        container.addEventListener('dragleave', this.onExternalDragLeave);
        container.addEventListener('drop', this.onExternalDrop);
        window.addEventListener('dragend', this.onWindowDragEnd);
    }

    destroy(): void {
        if (this.treeMount) {
            this.treeMount.removeEventListener('contextmenu', this.onEmptySpaceContextMenu);
            this.treeMount.removeEventListener('dragstart', this.onInternalDragStart);
            this.treeMount.removeEventListener('dragenter', this.onInternalDragOver);
            this.treeMount.removeEventListener('dragover', this.onInternalDragOver);
            this.treeMount.removeEventListener('dragleave', this.onInternalDragLeave);
            this.treeMount.removeEventListener('drop', this.onInternalDrop);
            this.treeMount.removeEventListener('dragenter', this.onExternalDragOver);
            this.treeMount.removeEventListener('dragover', this.onExternalDragOver);
            this.treeMount.removeEventListener('dragleave', this.onExternalDragLeave);
            this.treeMount.removeEventListener('drop', this.onExternalDrop);
        }
        window.removeEventListener('dragend', this.onWindowDragEnd);
        this.clearInternalDrag();
        this.clearExternalDropTarget();
        this.tree?.cleanUp();
        this.tree = null;
        // Pierre leaves its host element behind; a remount would stack a second.
        this.treeMount?.replaceChildren();
        this.treeMount = null;
    }

    // ─── Reactive sync ───────────────────────────────────────────────────

    syncPaths(): void {
        if (!this.tree) return;
        const newPaths = flattenPaths(workspace.tree);
        if (pathsEqual(newPaths, this.currentPaths)) return;
        const expanded = this.captureExpandedFromTree();
        this.currentPaths = newPaths;
        this.tree.resetPaths(newPaths, { initialExpandedPaths: expanded });
        if (workspace.activeFilePath) {
            this.tree.getItem(workspace.activeFilePath)?.select();
        }
        this.refreshExpandedDirs();
    }

    syncActiveSelection(): void {
        const active = workspace.activeFilePath;
        if (!this.tree || !active) return;
        const selected = this.tree.getSelectedPaths();
        if (selected.length === 1 && selected[0] === active) return;
        // Pierre's per-item `.select()` is additive — clear existing selection first
        // so switching the active file doesn't stack highlights.
        for (const p of selected) {
            if (p !== active) this.tree.getItem(p)?.deselect();
        }
        this.tree.getItem(active)?.select();
    }

    syncMainFileDecoration(): void {
        if (!this.tree) return;
        this.tree.setComposition(this.tree.getComposition());
    }

    setContextMenuMode(
        triggerMode: ContextMenuTriggerMode,
        buttonVisibility: ContextMenuButtonVisibility,
    ): void {
        this.options.contextMenuTriggerMode = triggerMode;
        this.options.contextMenuButtonVisibility = buttonVisibility;
        if (!this.tree) return;
        const current = this.tree.getComposition() ?? {};
        this.tree.setComposition({
            ...current,
            contextMenu: {
                ...(current.contextMenu ?? {}),
                triggerMode,
                buttonVisibility,
            },
        });
    }

    // ─── Toolbar: expand / collapse all ──────────────────────────────────

    get anyFolderExpanded(): boolean {
        return this.expandedDirs.size > 0;
    }

    expandAll(): void {
        if (!this.tree) return;
        for (const p of dirPaths(this.currentPaths)) {
            asDir(this.tree.getItem(p))?.expand();
        }
    }

    collapseAll(): void {
        if (!this.tree) return;
        for (const p of dirPaths(this.currentPaths)) {
            asDir(this.tree.getItem(p))?.collapse();
        }
    }

    // ─── Drag & drop ─────────────────────────────────────────────────────

    private async handleDropComplete(event: FileTreeDropResult): Promise<void> {
        // Clear internal drag state synchronously so the bubbling `drop`
        // listener on `treeMount` never double-handles a drop Pierre already
        // processed.
        this.clearInternalDrag();
        const { draggedPaths, target } = event;
        if (!draggedPaths.length) return;

        const targetDir =
            target.kind === 'root' ? '' : stripSlash(target.directoryPath ?? '');
        await this.movePathsToDir(draggedPaths, targetDir);
    }

    private async movePathsToDir(
        draggedPaths: readonly string[],
        targetDir: string,
    ): Promise<void> {
        for (const dragged of draggedPaths) {
            const src = stripSlash(dragged);
            const isDir = pathIsDir(src);
            if (isDir && targetDir && (targetDir === src || targetDir.startsWith(`${src}/`))) {
                continue;
            }
            const dst = targetDir ? `${targetDir}/${basename(src)}` : basename(src);
            if (src === dst) continue;
            const result = await workspace.moveAction(src, dst, isDir);
            result.mapErr((err) => toast.error(`Move failed: ${err}`));
        }
    }

    // ─── Empty-space root interactions (context menu + internal drop) ────
    //
    // `@pierre/trees` only attaches context-menu handlers to individual item
    // rows and resolves drop targets via `closest('[data-type="item"]')`, so
    // empty space below or around the rows produces a `null` target. Treating
    // that empty space as the workspace root lets users right-click to create
    // or import at root and drag nested files/folders out to root even when no
    // root-level file row exists.

    private isEmptySpaceEvent(event: Event): boolean {
        return isEmptySpacePath(event.composedPath());
    }

    private containsNode(node: EventTarget | null): boolean {
        if (!(node instanceof Node) || !this.treeMount) return false;
        if (this.treeMount.contains(node)) return true;
        const root = node.getRootNode();
        return root instanceof ShadowRoot && this.treeMount.contains(root.host);
    }

    private onEmptySpaceContextMenu = (event: MouseEvent): void => {
        if (!workspace.rootPath) return;
        if (!this.isEmptySpaceEvent(event)) return;
        event.preventDefault();
        if (this.menuState?.kind === 'item') {
            this.menuState.close({ restoreFocus: false });
        }
        this.openRootContextMenu(event.clientX, event.clientY);
    };

    openRootContextMenu(x: number, y: number): void {
        const rect: ContextMenuAnchorRect = {
            x,
            y,
            top: y,
            left: x,
            right: x,
            bottom: y,
            width: 0,
            height: 0,
        };
        this.menuState = {
            kind: 'root',
            rect,
            close: () => {
                if (this.menuState?.kind === 'root') {
                    this.menuState = null;
                }
            },
        };
    }

    private clearInternalDrag(): void {
        this.internalDraggedPaths = null;
        this.rootDropActive = false;
    }

    private onInternalDragStart = (event: DragEvent): void => {
        if (event.defaultPrevented || !workspace.rootPath) return;
        const row = this.rowAt(event);
        const path = row?.getAttribute('data-item-path');
        if (!path) return;
        const selected = this.tree?.getSelectedPaths() ?? [];
        this.internalDraggedPaths = selected.includes(path)
            ? normalizeDraggedPaths(selected)
            : [path];
        this.rootDropActive = false;
    };

    private onInternalDragOver = (event: DragEvent): void => {
        if (hasExternalFiles(event.dataTransfer)) return;
        if (!this.internalDraggedPaths || !workspace.rootPath) return;

        const path = event.composedPath();
        const isEmptySpace = isEmptySpacePath(path);
        const isRootFile = isRootFileRow(findRowInPath(path));

        if ((isEmptySpace || isRootFile) && canMoveAnyToRoot(this.internalDraggedPaths)) {
            if (isEmptySpace) {
                event.preventDefault();
                if (event.dataTransfer) event.dataTransfer.dropEffect = 'move';
            }
            this.rootDropActive = true;
        } else {
            this.rootDropActive = false;
        }
    };

    private onInternalDragLeave = (event: DragEvent): void => {
        if (hasExternalFiles(event.dataTransfer) || !this.internalDraggedPaths) return;
        if (this.containsNode(event.relatedTarget)) return;
        this.rootDropActive = false;
    };

    private onInternalDrop = (event: DragEvent): void => {
        if (hasExternalFiles(event.dataTransfer)) return;
        const draggedPaths = this.internalDraggedPaths;
        this.clearInternalDrag();
        if (!draggedPaths || draggedPaths.length === 0 || !workspace.rootPath) return;
        if (!this.isEmptySpaceEvent(event)) return;
        event.preventDefault();
        if (!canMoveAnyToRoot(draggedPaths)) return;
        void this.movePathsToDir(draggedPaths, '');
    };

    private onWindowDragEnd = (): void => {
        this.clearInternalDrag();
    };

    // ─── External drag & drop (files from outside the app) ───────────────
    //
    // Pierre owns drags that start inside the tree; these handlers only take
    // over when the drag carries OS files, which its own handlers ignore (they
    // bail without a drag session). Rows live in a shadow root, so the hovered
    // one is found via `composedPath()` rather than `event.target`.

    private rowAt(event: Event): HTMLElement | null {
        return findRowInPath(event.composedPath());
    }

    /** Destination directory for a drop over `row`: the folder itself, the
     *  parent of a file, or the workspace root when the pointer is over empty
     *  space below the tree. */
    private dropDirFor(row: HTMLElement | null): string {
        const path = row?.getAttribute('data-item-path');
        if (!path) return '';
        const clean = stripSlash(normalize(path));
        return row?.getAttribute('data-item-type') === 'folder' ? clean : dirname(clean);
    }

    private markExternalDropTarget(row: HTMLElement | null): void {
        if (this.externalDropRow === row) return;
        // `data-item-drag-target` is Pierre's own marker, so the row picks up
        // the same styling an internal move would give it. React never set the
        // attribute here, so it won't be reconciled away underneath us.
        this.externalDropRow?.removeAttribute('data-item-drag-target');
        this.externalDropRow = row;
        row?.setAttribute('data-item-drag-target', 'true');
    }

    private clearExternalDropTarget(): void {
        this.markExternalDropTarget(null);
        this.externalDropActive = false;
    }

    private onExternalDragOver = (event: DragEvent): void => {
        if (!hasExternalFiles(event.dataTransfer) || !workspace.rootPath) return;
        event.preventDefault();
        event.stopPropagation();
        if (event.dataTransfer) event.dataTransfer.dropEffect = 'copy';
        this.externalDropActive = true;
        const row = this.rowAt(event);
        // Files land in a folder, so a file row highlights nothing — the
        // panel-level ring already says the drop will be taken.
        this.markExternalDropTarget(
            row?.getAttribute('data-item-type') === 'folder' ? row : null
        );
    };

    private onExternalDragLeave = (event: DragEvent): void => {
        if (!hasExternalFiles(event.dataTransfer)) return;
        // Moving between rows fires dragleave on the one being left; only a
        // pointer that has actually left the panel should clear the state.
        if (this.containsNode(event.relatedTarget)) return;
        this.clearExternalDropTarget();
    };

    private onExternalDrop = (event: DragEvent): void => {
        if (!hasExternalFiles(event.dataTransfer) || !workspace.rootPath) return;
        event.preventDefault();
        event.stopPropagation();

        const destDir = this.dropDirFor(this.rowAt(event));
        this.clearExternalDropTarget();
        if (this.importingDrop) return;
        // `DataTransfer` is emptied the moment this handler returns, so the
        // entries have to be taken out before anything awaits.
        const collected = collectDroppedFiles(event.dataTransfer!);
        void this.runExternalDrop(destDir, collected);
    };

    private async runExternalDrop(
        destDir: string,
        collected: Promise<DroppedFile[]>,
    ): Promise<void> {
        this.importingDrop = true;
        const label = destDir ? basename(destDir) : 'the workspace root';
        // Expand up front: `syncPaths` rebuilds the tree once the import lands
        // and carries the expanded set over, so expanding afterwards would be
        // thrown away by that reset.
        const dirHandle = destDir ? asDir(this.tree?.getItem(`${destDir}/`) ?? null) : null;
        if (dirHandle && !dirHandle.isExpanded()) dirHandle.expand();

        const toastId = toast.loading(`Importing into ${label}…`);
        try {
            const files = await collected;
            if (files.length === 0) {
                toast.dismiss(toastId);
                return;
            }
            const written = await workspace.importDroppedAction(destDir, files);
            toast.success(
                `Imported ${written.length} file${written.length === 1 ? '' : 's'} into ${label}`,
                { id: toastId },
            );
        } catch (err) {
            toast.error(`Import failed: ${err instanceof Error ? err.message : String(err)}`, {
                id: toastId,
            });
        } finally {
            this.importingDrop = false;
        }
    }

    // ─── Rename & create-via-rename ──────────────────────────────────────

    private async handleRenameOrCreate(event: FileTreeRenameEvent): Promise<void> {
        const sourcePath = event.sourcePath;
        const destPath = event.destinationPath;
        const newName = basename(stripSlash(destPath));
        if (!newName) return;

        if (this.pendingCreatePaths.has(sourcePath)) {
            this.pendingCreatePaths.delete(sourcePath);
            const parent = dirname(stripSlash(sourcePath));
            const leaf = event.isFolder ? newName : ensureTypExtension(newName);
            const targetPath = parent ? `${parent}/${leaf}` : leaf;
            const result = await (event.isFolder
                ? workspace.createFolderAction(targetPath)
                : workspace.createFileAction(targetPath));
            result.mapErr((err) => toast.error(`Create failed: ${err}`));
            return;
        }

        const src = stripSlash(sourcePath);
        if (basename(src) === newName) return;
        const result = await workspace.renameAction(src, newName);
        result.mapErr((err) => toast.error(`Rename failed: ${err}`));
    }

    // ─── Context menu derived helpers ────────────────────────────────────

    get menuIsRoot(): boolean {
        return this.menuState?.kind === 'root';
    }

    get menuPath(): string {
        return this.menuState?.kind === 'item' ? stripSlash(this.menuState.item.path) : '';
    }

    get menuIsDir(): boolean {
        return this.menuState?.kind === 'item' && this.menuState.item.kind === 'directory';
    }

    get menuIsMain(): boolean {
        return (
            this.menuState?.kind === 'item' &&
            !this.menuIsDir &&
            workspace.mainFile === this.menuPath
        );
    }

    get menuIsTyp(): boolean {
        return this.menuState?.kind === 'item' && !this.menuIsDir && this.menuPath.endsWith('.typ');
    }

    closeMenu(restoreFocus = true): void {
        this.menuState?.close({ restoreFocus });
        this.menuState = null;
    }

    // ─── Context menu actions ────────────────────────────────────────────

    menuOpen(): void {
        if (this.menuState?.kind !== 'item' || this.menuIsDir) return;
        const path = this.menuPath;
        this.closeMenu();
        workspace
            .openFile(path)
            .mapErr((err) => toast.error(`Failed to open file: ${err}`));
    }

    menuRename(): void {
        if (this.menuState?.kind !== 'item' || !this.tree) return;
        const path = this.menuState.item.path;
        this.closeMenu(false);
        this.tree.startRenaming(path);
    }

    async menuDelete(): Promise<void> {
        if (this.menuState?.kind !== 'item') return;
        const isDir = this.menuIsDir;
        const path = this.menuPath;
        this.closeMenu();
        const result = await (isDir
            ? workspace.deleteFolderAction(path)
            : workspace.deleteFileAction(path));
        result.mapErr((err) => toast.error(`Delete failed: ${err}`));
    }

    async menuSetMain(): Promise<void> {
        if (this.menuState?.kind !== 'item' || this.menuIsDir) return;
        const path = this.menuPath;
        this.closeMenu();
        const result = await workspace.setMainFileAction(path);
        result.mapErr((err) => toast.error(`Set main file failed: ${err}`));
    }

    async menuFormat(): Promise<void> {
        if (this.menuState?.kind !== 'item' || this.menuIsDir) return;
        const path = this.menuPath;
        this.closeMenu();
        if (!path.endsWith('.typ')) return;
        const openResult = await workspace.openFile(path);
        if (openResult.isErr()) {
            toast.error(`Failed to open file: ${openResult.error}`);
            return;
        }
        const tabId = editor.activeTabId;
        if (!tabId) return;
        const result = await editor.formatTabById(tabId);
        result.mapErr((err) => toast.error(`Format failed: ${err}`));
    }

    async menuSave(): Promise<void> {
        if (this.menuState?.kind !== 'item' || this.menuIsDir) return;
        const path = this.menuPath;
        this.closeMenu();
        const openResult = await workspace.openFile(path);
        if (openResult.isErr()) {
            toast.error(`Failed to open file: ${openResult.error}`);
            return;
        }
        const tabId = editor.activeTabId;
        if (!tabId) return;
        const result = await editor.saveTabById(tabId);
        result.mapErr((err) => toast.error(`Save failed: ${err}`));
    }

    menuCreateChild(kind: 'file' | 'folder'): void {
        if (this.menuState?.kind !== 'item' || !this.menuIsDir || !this.tree) return;
        const dir = this.menuPath;
        this.closeMenu(false);
        this.startCreateInDir(dir, kind);
    }

    async menuImport(): Promise<void> {
        if (!this.menuState || (!this.menuIsDir && !this.menuIsRoot)) return;
        const dir = this.menuPath;
        this.closeMenu();
        try {
            await workspace.importFilesAction(dir);
        } catch (err) {
            toast.error(`Import failed: ${err}`);
        }
    }

    // ─── Create-in-dir ───────────────────────────────────────────────────
    //
    // By default this uses Pierre's inline rename via a placeholder path. A
    // caller can instead collect the name in a Dialog (`onRequestCreate` hook).

    startCreateInDir(dir: string, kind: 'file' | 'folder'): void {
        if (!this.tree) return;
        const dirHandle = asDir(this.tree.getItem(`${dir}/`));
        if (dirHandle && !dirHandle.isExpanded()) dirHandle.expand();

        if (this.options.onRequestCreate) {
            this.options.onRequestCreate(dir, kind);
            return;
        }

        const placeholderName = kind === 'folder' ? 'new-folder' : 'new-file';
        let placeholder = `${dir}/${placeholderName}${kind === 'folder' ? '/' : ''}`;
        let i = 1;
        while (this.tree.getItem(placeholder)) {
            placeholder = `${dir}/${placeholderName}-${i}${kind === 'folder' ? '/' : ''}`;
            i++;
        }

        this.pendingCreatePaths.add(placeholder);
        this.tree.add(placeholder);
        const started = this.tree.startRenaming(placeholder, { removeIfCanceled: true });
        if (!started) {
            this.pendingCreatePaths.delete(placeholder);
            this.tree.remove(placeholder, { recursive: true });
        }
    }

    // ─── Import to root ──────────────────────────────────────────────────

    async importToRoot(): Promise<void> {
        try {
            await workspace.importFilesAction('');
        } catch (err) {
            toast.error(`Import failed: ${err}`);
        }
    }

    // ─── Export workspace ────────────────────────────────────────────────

    async exportWorkspace(): Promise<void> {
        if (this.exportingWorkspace) return;
        this.exportingWorkspace = true;
        try {
            const toastId = toast.loading('Exporting workspace…');
            const result = await exportWorkspaceWithPicker();
            toast.dismiss(toastId);
            if (!result) return;
            result.match(
                (count) =>
                    toast.success(
                        `Exported ${count} file${count === 1 ? '' : 's'} to selected folder`,
                    ),
                (err) => toast.error(`Export failed: ${err}`),
            );
        } catch (err) {
            toast.error(`Export failed: ${err}`);
        } finally {
            this.exportingWorkspace = false;
        }
    }

    // ─── Workspace root inline create (desktop only) ────────────────────

    async startCreateAtRoot(name: string, kind: 'file' | 'folder'): Promise<void> {
        if (!name || !workspace.rootPath) return;
        const result = await (kind === 'folder'
            ? workspace.createFolderAction(name)
            : workspace.createFileAction(ensureTypExtension(name)));
        result.mapErr((err) => toast.error(`Create failed: ${err}`));
    }

    // ─── Dialog create submit ───────────────────────────────────────────

    async submitDialogCreate(parent: string, name: string, kind: 'file' | 'folder') {
        const trimmed = name.trim();
        if (!trimmed || !workspace.rootPath) return null;
        const leaf = kind === 'folder' ? trimmed : ensureTypExtension(trimmed);
        const targetPath = parent ? `${parent}/${leaf}` : leaf;
        const result = await (kind === 'folder'
            ? workspace.createFolderAction(targetPath)
            : workspace.createFileAction(targetPath));
        return result;
    }

    // ─── Internals ───────────────────────────────────────────────────────

    private captureExpandedFromTree(): string[] {
        if (!this.tree) return [];
        const result: string[] = [];
        for (const p of dirPaths(this.currentPaths)) {
            const dir = asDir(this.tree.getItem(p));
            if (dir?.isExpanded()) result.push(p);
        }
        return result;
    }

    private refreshExpandedDirs(): void {
        if (!this.tree) return;
        const set = new Set<string>();
        for (const p of dirPaths(this.currentPaths)) {
            const dir = asDir(this.tree.getItem(p));
            if (dir?.isExpanded()) set.add(p);
        }
        this.expandedDirs = set;
    }
}

// Re-export for variant use
export { tick };
