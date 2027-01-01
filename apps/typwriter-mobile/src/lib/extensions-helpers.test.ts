import { describe, expect, test } from "bun:test";
import { EditorState } from "@codemirror/state";
import {
  computeSafeChanges,
  detectCursorContextFromState,
  isCommandApplicable,
  translateEffectToUtf16,
  utf16ToUtf8Offset,
  utf8ToUtf16Offset,
} from "./extensions-helpers.ts";

describe("extensions-helpers", () => {
  test("converts UTF-16 <-> UTF-8 offsets accurately across multi-byte unicode", () => {
    const doc = "Hello 🌍 — α + β";
    const alphaIdx = doc.indexOf("α");
    const utf8 = utf16ToUtf8Offset(doc, alphaIdx);
    expect(utf8).toBe(Buffer.byteLength(doc.slice(0, alphaIdx), "utf8"));
    expect(utf8ToUtf16Offset(doc, utf8)).toBe(alphaIdx);
  });

  test("translates UTF-8 edit & cursor offsets to UTF-16", () => {
    const doc = "🚀 $x$";
    const startUtf8 = Buffer.byteLength("🚀 ", "utf8");
    const endUtf8 = Buffer.byteLength("🚀 $x$", "utf8");
    const out = translateEffectToUtf16(
      {
        edits: [{ from: startUtf8, to: endUtf8, insert: "$alpha$" }],
        cursor: Buffer.byteLength("🚀 $alpha$", "utf8"),
        toast: null,
        handled: true,
      },
      doc,
    );
    expect(out.edits[0]).toEqual({ from: 3, to: 6, insert: "$alpha$" });
    expect(out.cursor).toBe(10);
  });

  test("rejects overlapping edits and clamps out-of-bounds ranges", () => {
    expect(
      computeSafeChanges(
        [
          { from: 0, to: 5, insert: "a" },
          { from: 4, to: 6, insert: "b" },
        ],
        10,
      ),
    ).toBeNull();

    const ok = computeSafeChanges([{ from: 0, to: 999, insert: "hi" }], 5);
    expect(ok).toEqual({
      changes: [{ from: 0, to: 5, insert: "hi" }],
      newDocLen: 2,
    });

    const state = EditorState.create({ doc: "hi " });
    const crlf = computeSafeChanges([{ from: 3, to: 3, insert: "a\r\nb\r\nc" }], state.doc.length);
    expect(crlf).not.toBeNull();
    const tr = state.update({
      changes: crlf!.changes,
      selection: { anchor: crlf!.newDocLen },
    });
    expect(tr.state.doc.length).toBe(crlf!.newDocLen);
  });

  test("detects Typst cursor contexts", () => {
    const doc = "Hello $x + 1$ and $ y + 2 $ and `raw` and // comment\n";
    const state = EditorState.create({ doc });
    expect(detectCursorContextFromState(state, 2)).toBe("prose");
    expect(detectCursorContextFromState(state, doc.indexOf("x + 1"))).toBe("math-inline");
    expect(detectCursorContextFromState(state, doc.indexOf("y + 2"))).toBe("math-block");
    expect(detectCursorContextFromState(state, doc.indexOf("raw"))).toBe("raw");
    expect(detectCursorContextFromState(state, doc.indexOf("comment"))).toBe("comment");
  });

  test("filters commands by `when` scope", () => {
    expect(isCommandApplicable("always", null, null)).toBe(true);
    expect(isCommandApplicable("typst-editor", "text", "main.typ")).toBe(true);
    expect(isCommandApplicable("typst-editor", "text", "notes.md")).toBe(false);
    expect(isCommandApplicable("text-editor", "text", "notes.md")).toBe(true);
    expect(isCommandApplicable("text-editor", "image", "pic.png")).toBe(false);
  });
});
