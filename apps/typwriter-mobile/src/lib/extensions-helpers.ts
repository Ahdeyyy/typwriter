// Pure, DOM-free helpers for extension edit safety, Typst cursor context
// detection, UTF-16 <-> UTF-8 offset translation, and command scope filtering.
// Kept free of Svelte runes so they can be unit-tested directly with `bun test`.

import { syntaxTree } from "@codemirror/language";
import type { EditorState } from "@codemirror/state";
import type { SyntaxNode, Tree } from "@lezer/common";
import { parser } from "codemirror-typst";
import type { EditorEffectPayload } from "#lib/ipc/types.ts";

export type CursorSyntaxContext =
  | "prose"
  | "math-inline"
  | "math-block"
  | "code"
  | "string"
  | "raw"
  | "comment"
  | "unknown";

const fallbackTrees = new WeakMap<EditorState, Tree>();

function commentInGap(text: string, pos: number, node: SyntaxNode): boolean {
  if (!node.firstChild) return false;
  const from = node.childBefore(pos)?.to ?? node.from;
  let depth = 0;
  let line = false;
  for (const token of text.slice(from, pos).matchAll(/\/\*|\*\/|\/\/|[\r\n]/g)) {
    if (line) {
      if (token[0] === "\r" || token[0] === "\n") line = false;
    } else if (token[0] === "/*") depth++;
    else if (depth && token[0] === "*/") depth--;
    else if (!depth && token[0] === "//") line = true;
  }
  return line || depth > 0;
}

function resolveTypstTree(state: EditorState): Tree {
  const tree = syntaxTree(state);
  if (tree.topNode.name === "Document" && tree.length === state.doc.length) return tree;
  let fallback = fallbackTrees.get(state);
  if (!fallback) {
    fallback = parser.parse(state.doc.toString());
    fallbackTrees.set(state, fallback);
  }
  return fallback;
}

/** Determine the Typst syntactic context at `pos` using the Lezer parse tree. */
export function detectCursorContextFromState(
  state: EditorState,
  pos = state.selection.main.from,
): CursorSyntaxContext {
  const text = state.doc.toString();
  const tree = resolveTypstTree(state);

  for (let node: SyntaxNode | null = tree.resolve(pos, -1); node; node = node.parent) {
    if (node.name === "LineComment") return "comment";
    if (node.name === "BlockComment") {
      if (pos === node.to && text.slice(node.to - 2, node.to) === "*/") continue;
      return "comment";
    }
    if (node.name === "Raw") {
      const close = node.lastChild;
      if (pos === node.to && close?.name === "RawDelim" && close.from > node.from) continue;
      return "raw";
    }
    if (node.name === "Str" || node.name === "StrContent") return "string";
    if (commentInGap(text, pos, node)) return "comment";
    if (
      node.name === "Text" &&
      node.prevSibling?.type.is("Code") &&
      /^\.[\p{L}\p{M}\p{N}_-]*$/u.test(text.slice(node.from, pos))
    ) {
      return "code";
    }
    if (node.name === "Dollar") {
      if (node.parent?.name === "Equation" && pos === node.parent.to) return "prose";
      continue;
    }
    if (node.name === "ContentBlock" || node.name === "Document") return "prose";
    if (node.name === "Equation" || node.type.is("Math")) {
      for (let eq: SyntaxNode | null = node; eq; eq = eq.parent) {
        if (eq.name === "Equation") {
          const eqText = text.slice(eq.from, eq.to);
          const isBlock =
            eqText.startsWith("$ ") || eqText.startsWith("$\n") || eqText.startsWith("$\r");
          return isBlock ? "math-block" : "math-inline";
        }
      }
      return "math-inline";
    }
    if (node.name === "Ref" || node.name === "Label") return "prose";
    if (node.type.is("Code")) return "code";
    if (node.name === "Link") return "raw";
  }

  return "prose";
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
    const insert = e.insert.replace(/\r\n?/g, "\n");
    return { from, to, insert };
  });

  let cursor: number | null = eff.cursor;
  if (typeof eff.cursor === "number" && Number.isFinite(eff.cursor) && eff.cursor >= 0) {
    const sorted = [...edits].sort((a, b) => a.from - b.from || a.to - b.to);
    let postDoc = "";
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
  edits: EditorEffectPayload["edits"],
  docLen: number,
): { changes: { from: number; to: number; insert: string }[]; newDocLen: number } | null {
  const changes = edits.map((e) => {
    const from = Math.max(0, Math.min(e.from, docLen));
    const to = Math.max(from, Math.min(e.to, docLen));
    const insert = e.insert.replace(/\r\n?/g, "\n");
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

/** Check whether an extension command's `when` scope matches the active buffer. */
export function isCommandApplicable(
  when: string,
  fileKind: string | null,
  relPath: string | null,
): boolean {
  if (when === "always") return true;
  if (fileKind !== "text" || !relPath) return false;
  if (when === "text-editor") return true;
  if (when === "typst-editor") return relPath.toLowerCase().endsWith(".typ");
  return false;
}
