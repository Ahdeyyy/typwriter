import { dirname } from '#lib/paths.ts';

export function stripSlash(path: string): string {
    return path.endsWith('/') ? path.slice(0, -1) : path;
}

/** Deduplicate dragged paths and drop descendants whose ancestor folder is
 *  already in the selection, matching `@pierre/trees`'s internal drag set. */
export function normalizeDraggedPaths(paths: readonly string[]): string[] {
    const unique: string[] = [];
    const seen = new Set<string>();
    for (const p of paths) {
        if (seen.has(p)) continue;
        seen.add(p);
        unique.push(p);
    }
    const kept = new Set<string>();
    const sorted = [...unique].sort((a, b) =>
        a.length !== b.length ? a.length - b.length : a.localeCompare(b),
    );
    for (const p of sorted) {
        const segments = stripSlash(p).split('/');
        let hasSelectedAncestor = false;
        for (let i = 0; i < segments.length - 1; i++) {
            const ancestor = `${segments.slice(0, i + 1).join('/')}/`;
            if (kept.has(ancestor)) {
                hasSelectedAncestor = true;
                break;
            }
        }
        if (!hasSelectedAncestor) kept.add(p);
    }
    return unique.filter((p) => kept.has(p));
}

/** True when at least one dragged path lives inside a subfolder and can
 *  therefore move up to the workspace root. */
export function canMoveAnyToRoot(paths: readonly string[] | null): boolean {
    if (!paths || paths.length === 0) return false;
    return paths.some((p) => dirname(stripSlash(p)) !== '');
}

type ElementLike = {
    tagName?: string;
    hasAttribute?: (name: string) => boolean;
    getAttribute?: (name: string) => string | null;
    dataset?: Record<string, string | undefined>;
};

function asElementLike(node: unknown): ElementLike | null {
    if (!node || typeof node !== 'object') return null;
    if (typeof HTMLElement !== 'undefined') {
        return node instanceof HTMLElement ? node : null;
    }
    return 'hasAttribute' in node ? (node as ElementLike) : null;
}

export function findRowInPath(composedPath: readonly unknown[]): HTMLElement | null {
    for (const node of composedPath) {
        const el = asElementLike(node);
        if (el?.hasAttribute?.('data-item-path')) return node as HTMLElement;
    }
    return null;
}

export function isInteractiveChromeInPath(composedPath: readonly unknown[]): boolean {
    for (const node of composedPath) {
        const el = asElementLike(node);
        if (!el) continue;
        if (
            el.hasAttribute?.('data-file-tree-search-container') ||
            el.hasAttribute?.('data-file-tree-search-input') ||
            el.hasAttribute?.('data-item-rename-input') ||
            el.dataset?.type === 'context-menu-anchor' ||
            el.dataset?.type === 'context-menu-trigger' ||
            el.dataset?.type === 'context-menu-wash' ||
            el.dataset?.fileTreeContextMenuRoot === 'true' ||
            el.tagName === 'INPUT' ||
            el.tagName === 'TEXTAREA'
        ) {
            return true;
        }
    }
    return false;
}

export function isEmptySpacePath(composedPath: readonly unknown[]): boolean {
    return findRowInPath(composedPath) === null && !isInteractiveChromeInPath(composedPath);
}

export function isRootFileRow(row: ElementLike | null): boolean {
    if (!row) return false;
    return (
        row.getAttribute?.('data-item-type') === 'file' &&
        !row.getAttribute?.('data-item-parent-path')
    );
}

export function clampMenuPosition(
    rect: { x: number; y: number; height: number },
    menuSize: { width: number; height: number },
    viewport: { width: number; height: number },
    margin = 8,
): { top: number; left: number } {
    const rawTop = rect.y + rect.height;
    const rawLeft = rect.x;
    const maxTop =
        menuSize.height > 0 ? Math.max(margin, viewport.height - menuSize.height - margin) : rawTop;
    const maxLeft =
        menuSize.width > 0 ? Math.max(margin, viewport.width - menuSize.width - margin) : rawLeft;
    return {
        top: Math.max(margin, Math.min(rawTop, maxTop)),
        left: Math.max(margin, Math.min(rawLeft, maxLeft)),
    };
}
