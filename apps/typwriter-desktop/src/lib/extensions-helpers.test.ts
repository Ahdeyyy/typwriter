import { describe, expect, it } from 'bun:test';
import { EditorState } from '@codemirror/state';

import { typst } from '#lib/typst-codemirror-lang/index.ts';
import {
    collectSlideTargetLabels,
    computeSafeChanges,
    detectCursorContextFromState,
    isTargetVisibleAtStep,
    planStepTransition,
    translateEffectToUtf16,
    utf16ToUtf8Offset,
    utf8ToUtf16Offset,
} from '#lib/extensions-helpers.ts';
import type { SlidePlanEntry } from '#lib/types.ts';

describe('detectCursorContextFromState', () => {
    const makeState = (doc: string, pos: number) =>
        EditorState.create({
            doc,
            selection: { anchor: pos },
            extensions: [typst()],
        });

    it('detects prose, inline math, block math, raw blocks, and comments', () => {
        const prose = 'Hello world';
        expect(detectCursorContextFromState(makeState(prose, 5))).toBe('prose');

        const inlineMath = 'Let $x + 1$ be';
        expect(detectCursorContextFromState(makeState(inlineMath, 7))).toBe('math-inline');

        const blockMath = '$ x + 1 $';
        expect(detectCursorContextFromState(makeState(blockMath, 4))).toBe('math-block');

        const raw = '```tex\n\\frac{1}{2}\n```';
        expect(detectCursorContextFromState(makeState(raw, 10))).toBe('raw');

        const comment = '// \\frac{1}{2}';
        expect(detectCursorContextFromState(makeState(comment, 8))).toBe('comment');

        const strLit = '#let s = "$$\\\\frac{1}{2}$$"';
        expect(detectCursorContextFromState(makeState(strLit, 14))).toBe('string');
    });
});

describe('UTF-16 <-> UTF-8 offset translation', () => {
    it('roundtrips ASCII, 2-byte, 3-byte, and 4-byte surrogate pairs accurately', () => {
        // `—` = 3 UTF-8 bytes / 1 UTF-16 unit; `🎉` = 4 UTF-8 bytes / 2 UTF-16 units
        const text = 'a—α🎉z';
        const zUtf16 = text.indexOf('z'); // 1 + 1 + 1 + 2 = 5
        const zUtf8 = utf16ToUtf8Offset(text, zUtf16); // 1 + 3 + 2 + 4 = 10
        expect(zUtf8).toBe(10);
        expect(utf8ToUtf16Offset(text, zUtf8)).toBe(zUtf16);

        const eff = translateEffectToUtf16(
            {
                handled: true,
                edits: [{ from: zUtf8, to: zUtf8 + 1, insert: '—ok' }],
                cursor: zUtf8 + 5, // 3 bytes for `—` + 2 bytes for `ok`
                toast: null,
            },
            text,
        );
        expect(eff.edits).toEqual([{ from: 5, to: 6, insert: '—ok' }]);
        expect(eff.cursor).toBe(8); // 5 + 3 UTF-16 units
    });
});

describe('computeSafeChanges', () => {
    it('clamps bounds and computes post-edit document length', () => {
        const res = computeSafeChanges([{ from: 2, to: 100, insert: 'alpha' }], 6);
        expect(res).toEqual({
            changes: [{ from: 2, to: 6, insert: 'alpha' }],
            newDocLen: 7,
        });
    });

    it('rejects overlapping edit ranges', () => {
        const res = computeSafeChanges(
            [
                { from: 0, to: 5, insert: 'a' },
                { from: 3, to: 8, insert: 'b' },
            ],
            10,
        );
        expect(res).toBeNull();
    });

    it('accepts adjacent non-overlapping edits', () => {
        const res = computeSafeChanges(
            [
                { from: 5, to: 8, insert: 'xy' },
                { from: 0, to: 5, insert: 'z' },
            ],
            10,
        );
        expect(res?.newDocLen).toBe(5);
    });

    it('normalizes CRLF line endings so selection stays within CodeMirror doc bounds', () => {
        const state = EditorState.create({ doc: 'start ' });
        const inserted = 'line 1\r\nline 2\r\nline 3';
        const eff = translateEffectToUtf16(
            {
                handled: true,
                edits: [{ from: 6, to: 6, insert: inserted }],
                cursor: null,
                toast: null,
            },
            state.doc.toString(),
        );
        const safe = computeSafeChanges(eff.edits, state.doc.length);
        expect(safe).not.toBeNull();
        const c = safe!.changes[0]!;
        const tr = state.update({
            changes: safe!.changes,
            selection: { anchor: Math.min(c.from + c.insert.length, safe!.newDocLen) },
        });
        expect(tr.state.doc.length).toBe(safe!.newDocLen);
        expect(tr.state.selection.main.anchor).toBe(tr.state.doc.length);
    });
});

describe('isTargetVisibleAtStep', () => {
    const entry: SlidePlanEntry = {
        page: 0,
        notes: null,
        steps: 3,
        hidden_initially: ['a', 'b'],
        has_enter_animations: false,
        transition_hint: null,
        step_targets: [
            { target: 'a', step: 1, mode: 'enter' },
            { target: 'a', step: 2, mode: 'emphasis' },
            { target: 'b', step: 2, mode: 'enter' },
            { target: 'c', step: 3, mode: 'exit' },
        ],
    };

    it('tracks enter, emphasis, and exit targets accurately across all steps', () => {
        // Step 0: `a` and `b` hidden; `c` (exit-only) starts visible
        expect(isTargetVisibleAtStep(entry, 'a', 0)).toBe(false);
        expect(isTargetVisibleAtStep(entry, 'b', 0)).toBe(false);
        expect(isTargetVisibleAtStep(entry, 'c', 0)).toBe(true);

        // Step 1: `a` visible, `b` STILL hidden (survives live recompiles!)
        expect(isTargetVisibleAtStep(entry, 'a', 1)).toBe(true);
        expect(isTargetVisibleAtStep(entry, 'b', 1)).toBe(false);
        expect(isTargetVisibleAtStep(entry, 'c', 1)).toBe(true);

        // Step 2: `a` remains visible after emphasis, `b` revealed, `c` still visible
        expect(isTargetVisibleAtStep(entry, 'a', 2)).toBe(true);
        expect(isTargetVisibleAtStep(entry, 'b', 2)).toBe(true);
        expect(isTargetVisibleAtStep(entry, 'c', 2)).toBe(true);

        // Step 3: `c` exits (hidden), `a` and `b` remain visible
        expect(isTargetVisibleAtStep(entry, 'a', 3)).toBe(true);
        expect(isTargetVisibleAtStep(entry, 'b', 3)).toBe(true);
        expect(isTargetVisibleAtStep(entry, 'c', 3)).toBe(false);
    });

    it('keeps target visible when stepping backward from emphasis step 2 to step 1', () => {
        expect(isTargetVisibleAtStep(entry, 'a', 1)).toBe(true);
    });

    it('falls back to hidden_initially for targets absent from step_targets', () => {
        const mixed: SlidePlanEntry = {
            ...entry,
            hidden_initially: ['a', 'b', 'legacy-hidden'],
        };
        expect(isTargetVisibleAtStep(mixed, 'legacy-hidden', 0)).toBe(false);
        expect(isTargetVisibleAtStep(mixed, 'legacy-hidden', 1)).toBe(true);
    });
});

describe('collectSlideTargetLabels', () => {
    it('deduplicates targets across hidden_initially and step_targets', () => {
        const entry: SlidePlanEntry = {
            page: 0,
            notes: null,
            steps: 2,
            hidden_initially: ['a', 'b'],
            has_enter_animations: false,
            transition_hint: null,
            step_targets: [
                { target: 'a', step: 1, mode: 'enter' },
                { target: 'a', step: 2, mode: 'emphasis' },
                { target: 'c', step: 2, mode: 'exit' },
            ],
        };
        expect(collectSlideTargetLabels(entry)).toEqual(['a', 'b', 'c']);
        expect(collectSlideTargetLabels(null)).toEqual([]);
    });
});

describe('planStepTransition', () => {
    it('plans single-step forward, single-step reverse, no-op, and multi-step snaps', () => {
        expect(planStepTransition(1, 1)).toEqual({ kind: 'none' });
        expect(planStepTransition(0, 1)).toEqual({ kind: 'animate', animStep: 1, reverse: false });
        expect(planStepTransition(2, 1)).toEqual({ kind: 'animate', animStep: 2, reverse: true });
        expect(planStepTransition(0, 3)).toEqual({ kind: 'snap' });
        expect(planStepTransition(3, 0)).toEqual({ kind: 'snap' });
    });
});
