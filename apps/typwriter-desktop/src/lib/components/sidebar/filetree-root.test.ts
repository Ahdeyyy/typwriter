import { describe, expect, it } from 'bun:test';
import {
    canMoveAnyToRoot,
    clampMenuPosition,
    findRowInPath,
    isEmptySpacePath,
    isRootFileRow,
    normalizeDraggedPaths,
} from './filetree-root.ts';

function fakeEl(options: {
    tagName?: string;
    attrs?: Record<string, string>;
    dataset?: Record<string, string>;
} = {}) {
    const attrs = options.attrs ?? {};
    return {
        tagName: options.tagName ?? 'DIV',
        dataset: options.dataset ?? {},
        hasAttribute: (name: string) => name in attrs,
        getAttribute: (name: string) => attrs[name] ?? null,
    };
}

describe('normalizeDraggedPaths', () => {
    it('deduplicates paths while preserving order', () => {
        expect(normalizeDraggedPaths(['a/one.typ', 'b/two.typ', 'a/one.typ'])).toEqual([
            'a/one.typ',
            'b/two.typ',
        ]);
    });

    it('drops descendants when an ancestor directory is already selected', () => {
        expect(
            normalizeDraggedPaths([
                'chapters/part1/intro.typ',
                'chapters/',
                'chapters/part1/',
                'notes/todo.typ',
            ]),
        ).toEqual(['chapters/', 'notes/todo.typ']);
    });

    it('does not confuse sibling directories sharing a prefix', () => {
        expect(normalizeDraggedPaths(['fig/', 'figures/plot.png'])).toEqual([
            'fig/',
            'figures/plot.png',
        ]);
    });
});

describe('canMoveAnyToRoot', () => {
    it('returns false for empty or root-only selections', () => {
        expect(canMoveAnyToRoot(null)).toBe(false);
        expect(canMoveAnyToRoot([])).toBe(false);
        expect(canMoveAnyToRoot(['main.typ'])).toBe(false);
        expect(canMoveAnyToRoot(['chapters/'])).toBe(false);
        expect(canMoveAnyToRoot(['main.typ', 'chapters/'])).toBe(false);
    });

    it('returns true when a nested file or nested folder is dragged', () => {
        expect(canMoveAnyToRoot(['chapters/intro.typ'])).toBe(true);
        expect(canMoveAnyToRoot(['chapters/sub/'])).toBe(true);
        expect(canMoveAnyToRoot(['main.typ', 'chapters/intro.typ'])).toBe(true);
    });
});

describe('empty-space and row path classification', () => {
    it('treats empty list / scroll areas as workspace root empty space', () => {
        const listEl = fakeEl({ attrs: { 'data-file-tree-virtualized-list': 'true' } });
        const scrollEl = fakeEl({ attrs: { 'data-file-tree-virtualized-scroll': 'true' } });
        const rootEl = fakeEl({ attrs: { 'data-file-tree-virtualized-root': 'true' } });
        expect(isEmptySpacePath([listEl, scrollEl, rootEl])).toBe(true);
        expect(findRowInPath([listEl, scrollEl, rootEl])).toBeNull();
    });

    it('excludes item rows from empty space', () => {
        const label = fakeEl({ tagName: 'SPAN' });
        const row = fakeEl({
            tagName: 'BUTTON',
            attrs: { 'data-item-path': 'chapters/intro.typ', 'data-item-type': 'file' },
        });
        const listEl = fakeEl({ attrs: { 'data-file-tree-virtualized-list': 'true' } });
        expect(isEmptySpacePath([label, row, listEl])).toBe(false);
        expect(findRowInPath([label, row, listEl])).toBe(row as unknown as HTMLElement);
    });

    it('excludes search inputs, rename inputs, and context menu chrome from empty space', () => {
        const searchInput = fakeEl({
            tagName: 'INPUT',
            attrs: { 'data-file-tree-search-input': 'true' },
        });
        const searchContainer = fakeEl({
            attrs: { 'data-file-tree-search-container': 'true' },
        });
        const contextWash = fakeEl({ dataset: { type: 'context-menu-wash' } });
        expect(isEmptySpacePath([searchInput, searchContainer])).toBe(false);
        expect(isEmptySpacePath([searchContainer])).toBe(false);
        expect(isEmptySpacePath([contextWash])).toBe(false);
    });

    it('identifies root-level file rows vs nested files and folders', () => {
        const rootFile = fakeEl({
            attrs: { 'data-item-path': 'main.typ', 'data-item-type': 'file' },
        });
        const nestedFile = fakeEl({
            attrs: {
                'data-item-path': 'chapters/intro.typ',
                'data-item-type': 'file',
                'data-item-parent-path': 'chapters/',
            },
        });
        const rootFolder = fakeEl({
            attrs: { 'data-item-path': 'chapters/', 'data-item-type': 'folder' },
        });
        expect(isRootFileRow(rootFile)).toBe(true);
        expect(isRootFileRow(nestedFile)).toBe(false);
        expect(isRootFileRow(rootFolder)).toBe(false);
        expect(isRootFileRow(null)).toBe(false);
    });
});

describe('clampMenuPosition', () => {
    it('keeps the menu at the pointer when it fits inside the viewport', () => {
        expect(
            clampMenuPosition(
                { x: 120, y: 200, height: 0 },
                { width: 160, height: 110 },
                { width: 1200, height: 800 },
            ),
        ).toEqual({ top: 200, left: 120 });
    });

    it('clamps menus opened near the bottom or right edge of the empty space', () => {
        expect(
            clampMenuPosition(
                { x: 1150, y: 760, height: 0 },
                { width: 160, height: 110 },
                { width: 1200, height: 800 },
            ),
        ).toEqual({ top: 682, left: 1032 });
    });
});
