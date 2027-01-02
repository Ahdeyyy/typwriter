// Spell checking for Typst buffers, underlined in the editor.
//
// Cheap by construction, because the phone's CPU budget is the constraint:
//   - nothing runs while typing: a check waits for the buffer to sit idle.
//     It does run while the keyboard is composing — Android keyboards keep
//     the word at the caret composing for as long as the caret sits in it, so
//     waiting for composition to end meant never checking at all — but the
//     word being typed is left un-underlined until it's finished, as a
//     keyboard would;
//   - only the prose near the viewport is looked at, a paragraph at a time
//     (`prose.ts`), and each paragraph's answer is cached by its text, so an
//     edit re-checks one paragraph and scrolling back costs nothing;
//   - the checking itself happens in Rust, behind one async command: the
//     bundled dictionary for spelling, the keyboard's spellchecker service
//     for grammar when it has one — see `src-tauri/src/spell.rs`;
//   - one request in flight at a time.
//
// The caret sitting in a flagged word publishes it to the spell store; the
// completion strip turns that into suggestion chips.

import { RangeSetBuilder, StateEffect, StateField, type Extension, type EditorState } from "@codemirror/state";
import { Decoration, type DecorationSet, EditorView, ViewPlugin, type ViewUpdate } from "@codemirror/view";
import { syntaxTree } from "@codemirror/language";
import { spellCheck } from "#lib/ipc/commands.ts";
import type { SpellIssue } from "#lib/ipc/types.ts";
import { settings } from "#lib/stores/settings.svelte.ts";
import { spell } from "#lib/stores/spell.svelte.ts";
import { chunkRangeToDoc, extractProse, type ProseChunk } from "./prose";

/** A flagged range in the document. */
export interface DocSpellIssue {
  from: number;
  to: number;
  kind: SpellIssue["kind"];
  /** The flagged source text. */
  word: string;
  suggestions: string[] | null;
}

/** Re-derive the underlines now — after the ignored words change. */
export const refreshSpell = StateEffect.define<null>();
const setIssues = StateEffect.define<DocSpellIssue[]>();

/** Quiet time after an edit before a check. */
const IDLE_DELAY_MS = 800;
/** After a scroll or a parse catching up: only cache misses cost anything. */
const SETTLE_DELAY_MS = 250;
const ERROR_RETRY_MS = 5000;
/** How far past the viewport to look, in characters, before widening to the
 *  enclosing paragraphs. */
const VIEWPORT_MARGIN = 3000;
const MAX_PARAGRAPH_SCAN_LINES = 200;
/** One request's share — well under the backend's own cap. */
const BATCH_TEXTS = 40;
const BATCH_UTF16 = 12_000;

// ─── Result cache ───────────────────────────────────────────────────────────
// Keyed by chunk text, shared by every file: the same paragraph needs the same
// answer wherever it is. Oldest-first eviction (Map keeps insertion order).

const CACHE_LIMIT = 4000;
const cache = new Map<string, SpellIssue[]>();

function cached(text: string): SpellIssue[] | undefined {
  const hit = cache.get(text);
  if (hit) {
    cache.delete(text);
    cache.set(text, hit);
  }
  return hit;
}

function remember(text: string, issues: SpellIssue[]) {
  cache.delete(text);
  cache.set(text, issues);
  while (cache.size > CACHE_LIMIT) cache.delete(cache.keys().next().value!);
}

// ─── Underlines ─────────────────────────────────────────────────────────────

interface SpellFieldValue {
  issues: DocSpellIssue[];
  decorations: DecorationSet;
}

const spellingMark = Decoration.mark({ class: "cm-spell cm-spell-spelling" });
const grammarMark = Decoration.mark({ class: "cm-spell cm-spell-grammar" });

function withDecorations(issues: DocSpellIssue[]): SpellFieldValue {
  if (issues.length === 0) {
    return { issues, decorations: Decoration.none };
  }
  let sorted = true;
  for (let i = 1; i < issues.length; i++) {
    const prev = issues[i - 1]!;
    const cur = issues[i]!;
    if (cur.from < prev.from || (cur.from === prev.from && cur.to < prev.to)) {
      sorted = false;
      break;
    }
  }
  const sortedIssues = sorted
    ? issues
    : [...issues].sort((a, b) => a.from - b.from || a.to - b.to);
  const builder = new RangeSetBuilder<Decoration>();
  for (const issue of sortedIssues) {
    builder.add(issue.from, issue.to, issue.kind === "grammar" ? grammarMark : spellingMark);
  }
  return { issues: sortedIssues, decorations: builder.finish() };
}

function sameIssues(a: readonly DocSpellIssue[], b: readonly DocSpellIssue[]): boolean {
  if (a === b) return true;
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    const ai = a[i]!;
    const bi = b[i]!;
    if (
      ai.from !== bi.from ||
      ai.to !== bi.to ||
      ai.kind !== bi.kind ||
      ai.word !== bi.word ||
      ai.suggestions !== bi.suggestions
    ) {
      return false;
    }
  }
  return true;
}

const spellField = StateField.define<SpellFieldValue>({
  create: () => withDecorations([]),
  update(value, tr) {
    for (const e of tr.effects) if (e.is(setIssues)) return withDecorations(e.value);
    if (!tr.docChanged || !value.issues.length) return value;
    // An edit inside a flagged word drops its underline at once (the word is
    // being fixed); the rest follow the text until the next check.
    let droppedAny = false;
    const issues: DocSpellIssue[] = [];
    for (const issue of value.issues) {
      if (tr.changes.touchesRange(issue.from, issue.to)) {
        droppedAny = true;
        continue;
      }
      issues.push({ ...issue, from: tr.changes.mapPos(issue.from, 1), to: tr.changes.mapPos(issue.to, -1) });
    }
    // Fast path: no flagged word was touched — map existing decorations directly
    // instead of allocating and sorting a fresh DecorationSet on every keystroke.
    if (!droppedAny) {
      return { issues, decorations: value.decorations.map(tr.changes) };
    }
    return withDecorations(issues);
  },
  provide: (f) => EditorView.decorations.from(f, (v) => v.decorations),
});

const spellTheme = EditorView.baseTheme({
  ".cm-spell": {
    textDecorationLine: "underline",
    textDecorationStyle: "wavy",
    textDecorationThickness: "1px",
    textUnderlineOffset: "3px",
    textDecorationSkipInk: "none",
  },
  ".cm-spell-spelling": { textDecorationColor: "var(--destructive)" },
  ".cm-spell-grammar": { textDecorationColor: "#3b82f6" },
});

/** The flagged range the caret is in (an empty selection touching it).
 *  Scans the sorted viewport issues directly so overlapping grammar and
 *  spelling ranges (e.g. grammar [0, 20) containing spelling [5, 8)) are never
 *  skipped by binary search. */
export function issueAtCaret(state: EditorState): DocSpellIssue | null {
  const field = state.field(spellField, false);
  const sel = state.selection.main;
  if (!field || !sel.empty || !field.issues.length) return null;
  const issues = field.issues;
  const head = sel.head;
  let match: DocSpellIssue | null = null;
  for (const item of issues) {
    if (item.from > head) break;
    if (head <= item.to) {
      // Prefer the tightest enclosing span (e.g. a misspelled word inside a
      // wider grammar span) when ranges overlap.
      if (!match || item.to - item.from < match.to - match.from) {
        match = item;
      }
    }
  }
  return match;
}

// ─── Checking ───────────────────────────────────────────────────────────────

/** The prose chunks around the viewport, widened to whole paragraphs. */
function visibleChunks(view: EditorView): ProseChunk[] {
  const { state } = view;
  const tree = syntaxTree(state);
  const doc = state.doc;
  const limit = Math.min(doc.length, tree.length);
  let from = Math.max(0, view.viewport.from - VIEWPORT_MARGIN);
  let to = Math.min(limit, view.viewport.to + VIEWPORT_MARGIN);
  if (to <= from) return [];

  // Blank lines are paragraph breaks: start and end on one, so the edge
  // chunks are whole and their cache keys stable while scrolling.
  let line = doc.lineAt(from);
  for (let n = 0; n < MAX_PARAGRAPH_SCAN_LINES && line.number > 1 && line.text.trim() !== ""; n++) {
    line = doc.line(line.number - 1);
  }
  from = line.from;
  line = doc.lineAt(to);
  for (let n = 0; n < MAX_PARAGRAPH_SCAN_LINES && line.number < doc.lines && line.text.trim() !== ""; n++) {
    line = doc.line(line.number + 1);
  }
  to = Math.min(limit, line.to);

  return extractProse(tree, (a, b) => doc.sliceString(a, b), from, to);
}

let ignoredSource: readonly string[] | null = null;
let ignoredCache = new Set<string>();

function ignoredWordsSet(): Set<string> {
  const current = settings.spellIgnoredWords;
  if (current !== ignoredSource) {
    ignoredSource = current;
    ignoredCache = new Set(current.map((w) => w.toLowerCase()));
  }
  return ignoredCache;
}

/** Turn cached answers for `chunks` into document issues, leaving out the
 *  one containing `holdBack` (the word being typed), if any. Also collects
 *  any uncached chunk texts into `missing` in the same pass. */
function issuesFor(
  view: EditorView,
  chunks: ProseChunk[],
  holdBack: number,
  missing: string[],
): DocSpellIssue[] {
  const ignored = ignoredWordsSet();
  const issues: DocSpellIssue[] = [];
  const seenMissing = new Set<string>();
  let missingSize = 0;
  for (const chunk of chunks) {
    const answer = cached(chunk.text);
    if (!answer) {
      if (
        missing.length < BATCH_TEXTS &&
        missingSize + chunk.text.length <= BATCH_UTF16 &&
        !seenMissing.has(chunk.text)
      ) {
        seenMissing.add(chunk.text);
        missing.push(chunk.text);
        missingSize += chunk.text.length;
      }
      continue;
    }
    for (const issue of answer) {
      const range = chunkRangeToDoc(chunk, issue.start, issue.end);
      if (!range || (range.from <= holdBack && holdBack <= range.to)) continue;
      const word = view.state.doc.sliceString(range.from, range.to);
      if (issue.kind === "spelling" && ignored.has(word.replace(/’/g, "'").toLowerCase())) continue;
      issues.push({ ...range, kind: issue.kind, word, suggestions: issue.suggestions });
    }
  }
  return issues;
}

class SpellChecker {
  private timer: ReturnType<typeof setTimeout> | null = null;
  /** A request is out. Whatever changes meanwhile is picked up by the run
   *  every response schedules. */
  private inFlight = false;
  private destroyed = false;
  /** Where the caret was after the last edit, until it moves for any other
   *  reason. Together with `view.composing`, that's the word being typed —
   *  as opposed to a word the user tapped, which Android keyboards also
   *  compose, and whose underline (and suggestions) must stay. */
  private typingAt = -1;

  constructor(private view: EditorView) {
    this.schedule(SETTLE_DELAY_MS);
  }

  update(u: ViewUpdate) {
    const wasHoldingBack = this.typingAt !== -1;
    if (u.docChanged) this.typingAt = u.state.selection.main.head;
    else if (u.selectionSet) this.typingAt = -1;
    if (u.transactions.some((tr) => tr.effects.some((e) => e.is(refreshSpell)))) {
      this.schedule(0, true);
    } else if (u.docChanged) {
      // Typing pushes the check back; nothing else may pull it forward.
      this.schedule(IDLE_DELAY_MS, true);
    } else if (
      u.viewportChanged ||
      (u.selectionSet && wasHoldingBack) ||
      syntaxTree(u.state) !== syntaxTree(u.startState)
    ) {
      // A caret move after typing ends composition and lets a held-back word
      // show; plain taps when nothing was held back don't need a re-extract.
      this.schedule(SETTLE_DELAY_MS);
    }
    if (u.docChanged || u.selectionSet || u.state.field(spellField) !== u.startState.field(spellField)) {
      spell.setActive(issueAtCaret(u.state));
    }
  }

  destroy() {
    this.destroyed = true;
    if (this.timer) clearTimeout(this.timer);
    spell.setActive(null);
  }

  /** `reset` restarts a pending timer; otherwise a pending one stands. */
  private schedule(delay: number, reset = false) {
    if (this.timer) {
      if (!reset) return;
      clearTimeout(this.timer);
    }
    this.timer = setTimeout(() => {
      this.timer = null;
      void this.run();
    }, delay);
  }

  private async run() {
    if (this.destroyed) return;
    if (this.inFlight) return;

    const chunks = visibleChunks(this.view);
    const holdBack = this.view.composing ? this.typingAt : -1;
    const batch: string[] = [];
    const nextIssues = issuesFor(this.view, chunks, holdBack, batch);
    const currentIssues = this.view.state.field(spellField).issues;
    if (!sameIssues(currentIssues, nextIssues)) {
      this.view.dispatch({ effects: setIssues.of(nextIssues) });
    }
    if (!batch.length) return;

    this.inFlight = true;
    const result = await spellCheck(batch);
    this.inFlight = false;
    if (this.destroyed) return;
    result.match(
      (report) => {
        spell.deviceGrammar = report.deviceGrammar;
        report.results.forEach((issues, i) => remember(batch[i]!, issues));
        // Publish what came back, and send the next batch if there is one.
        this.schedule(0, true);
      },
      (err) => {
        console.warn("spellcheck: check failed", err);
        this.schedule(ERROR_RETRY_MS, true);
      },
    );
  }
}

const spellChecker = ViewPlugin.fromClass(SpellChecker);

/** The spell-check extension for a buffer: Typst only (the prose extractor
 *  reads the Typst syntax tree), and only when the setting is on. */
export function spellcheckFor(isTypst: boolean, enabled: boolean): Extension {
  return isTypst && enabled ? [spellField, spellChecker, spellTheme] : [];
}
