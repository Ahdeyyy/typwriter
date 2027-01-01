// Pure, DOM-free helpers for extension edit safety, Typst cursor context
// detection, and slide element step visibility. Kept free of Svelte runes so
// they can be unit-tested directly with `bun test`.

import type { EditorState } from '@codemirror/state';
import type { SyntaxNode } from '@lezer/common';

import { completionScope, completionTree } from '#lib/codemirror/completion-context.ts';
import type { EditorEffectPayload, SlidePlanEntry } from '#lib/types.ts';

export type CursorSyntaxContext =
    | 'prose'
    | 'math-inline'
    | 'math-block'
    | 'code'
    | 'string'
    | 'raw'
    | 'comment'
    | 'unknown';

/** Determine the Typst syntactic context at `pos` using the Lezer parse tree. */
export function detectCursorContextFromState(
    state: EditorState,
    pos = state.selection.main.from,
): CursorSyntaxContext {
    const text = state.doc.toString();
    const tree = completionTree(state);
    const scope = completionScope(text, pos, tree);
    switch (scope) {
        case 'comment':
            return 'comment';
        case 'raw':
        case 'raw-language':
            return 'raw';
        case 'string':
            return 'string';
        case 'code':
            return 'code';
        case 'math': {
            for (let node: SyntaxNode | null = tree.resolve(pos, -1); node; node = node.parent) {
                if (node.name === 'Equation') {
                    const eqText = text.slice(node.from, node.to);
                    const isBlock =
                        eqText.startsWith('$ ') ||
                        eqText.startsWith('$\n') ||
                        eqText.startsWith('$\r');
                    return isBlock ? 'math-block' : 'math-inline';
                }
            }
            return 'math-inline';
        }
        case 'markup':
        case 'reference':
            return 'prose';
        default:
            return 'unknown';
    }
}

/** Convert a JS/CodeMirror UTF-16 code-unit offset into a Typst UTF-8 byte offset. */
export function utf16ToUtf8Offset(text: string, utf16Offset: number): number {
    const target = Math.max(0, Math.min(utf16Offset, text.length));
    let bytes = 0;
    let i = 0;
    while (i < target) {
        const cp = text.codePointAt(i)!;
        const unitLen = cp > 0xffff ? 2 : 1;
        if (i + unitLen > target) break;
        if (cp <= 0x7f) bytes += 1;
        else if (cp <= 0x7ff) bytes += 2;
        else if (cp <= 0xffff) bytes += 3;
        else bytes += 4;
        i += unitLen;
    }
    return bytes;
}

/** Convert a Typst UTF-8 byte offset back into a JS/CodeMirror UTF-16 code-unit offset. */
export function utf8ToUtf16Offset(text: string, utf8Offset: number): number {
    if (utf8Offset <= 0) return 0;
    let bytes = 0;
    let i = 0;
    while (i < text.length && bytes < utf8Offset) {
        const cp = text.codePointAt(i)!;
        const unitLen = cp > 0xffff ? 2 : 1;
        const byteLen = cp <= 0x7f ? 1 : cp <= 0x7ff ? 2 : cp <= 0xffff ? 3 : 4;
        if (bytes + byteLen > utf8Offset) break;
        bytes += byteLen;
        i += unitLen;
    }
    return i;
}

/** Translate UTF-8 byte offsets returned by a Typst extension into CodeMirror
 *  UTF-16 code-unit offsets, preserving exact edit & cursor placement even
 *  when the document or inserted text contains multi-byte Unicode characters. */
export function translateEffectToUtf16(
    eff: EditorEffectPayload,
    docText: string,
): EditorEffectPayload {
    const edits = eff.edits.map((e) => {
        const from = utf8ToUtf16Offset(docText, e.from);
        const to = Math.max(from, utf8ToUtf16Offset(docText, e.to));
        // CodeMirror splits `Text` on `\r\n` / `\r` and stores `\n` internally;
        // normalize inserted line endings here so `postDoc` and selection math
        // always match CodeMirror's actual document length.
        const insert = e.insert.replace(/\r\n?/g, '\n');
        return { from, to, insert };
    });

    let cursor: number | null = eff.cursor;
    if (typeof eff.cursor === 'number' && Number.isFinite(eff.cursor) && eff.cursor >= 0) {
        // Compute post-edit UTF-16 cursor by applying sorted edits to a copy
        // only when an explicit cursor was requested.
        const sorted = [...edits].sort((a, b) => a.from - b.from || a.to - b.to);
        let postDoc = '';
        let pos = 0;
        let valid = true;
        for (const c of sorted) {
            if (c.from < pos) {
                valid = false;
                break;
            }
            postDoc += docText.slice(pos, c.from) + c.insert;
            pos = c.to;
        }
        if (valid) {
            postDoc += docText.slice(pos);
            cursor = utf8ToUtf16Offset(postDoc, eff.cursor);
        }
    }

    return {
        ...eff,
        edits,
        cursor,
    };
}

/** Clamp edit ranges to `[0, docLen]`, reject overlapping ranges so CodeMirror
 *  never throws `RangeError`, and compute the exact post-edit document length. */
export function computeSafeChanges(
    edits: EditorEffectPayload['edits'],
    docLen: number,
): { changes: { from: number; to: number; insert: string }[]; newDocLen: number } | null {
    const changes = edits.map((e) => {
        const from = Math.max(0, Math.min(e.from, docLen));
        const to = Math.max(from, Math.min(e.to, docLen));
        const insert = e.insert.replace(/\r\n?/g, '\n');
        return { from, to, insert };
    });
    if (changes.length > 1) {
        const sorted = [...changes].sort((a, b) => a.from - b.from || a.to - b.to);
        for (let i = 1; i < sorted.length; i++) {
            if (sorted[i]!.from < sorted[i - 1]!.to) {
                return null;
            }
        }
    }
    let delta = 0;
    for (const c of changes) {
        delta += c.insert.length - (c.to - c.from);
    }
    return { changes, newDocLen: Math.max(0, docLen + delta) };
}

/** Collect every unique labeled SVG target referenced by a slide's animation
 *  choreography (`hidden_initially` + `step_targets`). */
export function collectSlideTargetLabels(entry: SlidePlanEntry | null): string[] {
    if (!entry) return [];
    const seen = new Set<string>();
    for (const lbl of entry.hidden_initially) {
        if (lbl) seen.add(lbl);
    }
    for (const t of entry.step_targets ?? []) {
        if (t.target) seen.add(t.target);
    }
    return [...seen];
}

export type StepTransitionPlan =
    | { kind: 'none' }
    | { kind: 'animate'; animStep: number; reverse: boolean }
    | { kind: 'snap' };

/** Plan how a slide should transition from `fromStep` to `nextStep`:
 *  - Single-step forward (`nextStep === fromStep + 1`): animate `nextStep` forward.
 *  - Single-step backward (`nextStep === fromStep - 1`): animate `fromStep` in reverse.
 *  - Multi-step jump (`|nextStep - fromStep| > 1`): snap directly to settled
 *    visibility so skipped intermediate steps never cascade or get stuck. */
export function planStepTransition(fromStep: number, nextStep: number): StepTransitionPlan {
    if (nextStep === fromStep) return { kind: 'none' };
    const delta = nextStep - fromStep;
    if (delta === 1) {
        return { kind: 'animate', animStep: nextStep, reverse: false };
    }
    if (delta === -1) {
        return { kind: 'animate', animStep: fromStep, reverse: true };
    }
    return { kind: 'snap' };
}

/** Compute whether a labeled SVG target should be visible at `step` given a
 *  slide's choreography plan (supports `enter`, `emphasis`, and `exit` modes,
 *  plus fallback to `hidden_initially` for third-party extensions). */
export function isTargetVisibleAtStep(
    entry: SlidePlanEntry | null,
    target: string,
    step: number,
): boolean {
    if (!entry) return true;
    if (entry.step_targets && entry.step_targets.length > 0) {
        const events = entry.step_targets
            .filter((t) => t.target === target)
            .sort((a, b) => a.step - b.step);
        if (events.length > 0) {
            // Start hidden only if the target's first animation is an entrance at step > 0.
            const first = events[0]!;
            let visible = !(first.mode === 'enter' && first.step > 0);
            for (const ev of events) {
                if (ev.step > step) break;
                if (ev.mode === 'enter') visible = true;
                else if (ev.mode === 'exit') visible = false;
            }
            return visible;
        }
    }
    if (entry.hidden_initially.includes(target)) {
        return step > 0;
    }
    return true;
}
