// Compile state: page metadata, diagnostics, and staleness for the current
// document. Compiles are never driven per keystroke (that froze the app on
// device) — they are triggered by the hooks below, which fire on save, on a
// main-file change, and on workspace open. `onSaved` only recompiles eagerly
// while a preview is on screen (the overlay, or the pane docked beside the
// editor on a wide tablet); otherwise the document is marked stale and the
// compile waits until the user opens the preview.

import { ResultAsync } from "neverthrow";
import type { Diagnostic, PageMeta } from "#lib/ipc/types.ts";
import * as ipc from "#lib/ipc/commands.ts";
import { app } from "./app.svelte";
import { layout } from "./layout.svelte";

export type CompileStatus = "idle" | "compiling" | "ok" | "error";

class CompileStore {
  status = $state<CompileStatus>("idle");
  pages = $state.raw<PageMeta[]>([]);
  errors = $state.raw<Diagnostic[]>([]);
  warnings = $state.raw<Diagnostic[]>([]);
  stale = $state(true);
  lastGeneration = 0;
  private request = 0;
  private inflight: { request: number; run: ResultAsync<void, string> } | null = null;

  /** Drop every compile result — there is no document to show (no main file). */
  clear() {
    this.request++;
    this.inflight = null;
    this.pages = [];
    this.errors = [];
    this.warnings = [];
    this.status = "idle";
    this.stale = true;
  }

  /** Called by editor.flush() after every successful save — and by any other
   *  change to what's on disk, since that's what the compiler reads. */
  onSaved() {
    // A compile started before this disk write cannot make the new bytes fresh.
    this.request++;
    this.inflight = null;
    this.stale = true;
    if (this.status === "compiling") this.status = this.pages.length ? "ok" : "idle";
    // Background-refresh only while a preview is showing; otherwise wait until
    // the user opens one.
    if (app.overlay === "preview" || layout.previewDocked) void this.run();
  }

  /** Ensure the compiled state matches what is currently on disk, coalescing
   *  with an already-in-flight compile for this disk state instead of firing a
   *  duplicate back-to-back compile. */
  ensureFresh(): ResultAsync<void, string> {
    if (this.inflight && this.inflight.request === this.request) {
      return this.inflight.run;
    }
    if (!this.stale) return ResultAsync.fromSafePromise(Promise.resolve(undefined));
    return this.run();
  }

  /**
   * The active document changed (a new main file was set). Unlike a same-file
   * edit — where we keep the last render visible until the new one arrives —
   * a document switch must drop the old pages so the preview never shows the
   * previous document's content. We then rebuild eagerly in the background so
   * the render is ready (and correct) the moment the preview is opened.
   */
  onMainChanged() {
    this.clear();
    void this.run();
  }

  /**
   * A different workspace was opened. The old workspace's pages must never be
   * shown (the backend also dropped its compiled document), so clear
   * everything; when the new workspace has a main file, eagerly rebuild in the
   * background so the preview is correct the moment it's opened.
   */
  onWorkspaceOpened(hasMain: boolean) {
    if (hasMain) {
      this.onMainChanged();
    } else {
      this.clear();
    }
  }

  run(): ResultAsync<void, string> {
    const request = ++this.request;
    this.status = "compiling";
    const run = ipc.compile().map((res) => {
      if (this.inflight?.request === request) this.inflight = null;
      // Discard stale responses.
      if (request !== this.request || res.generation < this.lastGeneration) return;
      this.lastGeneration = res.generation;
      this.errors = res.errors;
      this.warnings = res.warnings;
      if (res.pages !== null) {
        this.pages = res.pages;
        this.stale = false;
        this.status = res.errors.length ? "error" : "ok";
      } else {
        // Failed compile: keep the last good render visible.
        this.status = "error";
      }
    }).mapErr((error) => {
      if (this.inflight?.request === request) this.inflight = null;
      if (request === this.request) {
        this.status = "error";
        this.stale = true;
      }
      return error;
    });
    this.inflight = { request, run };
    return run;
  }
}

export const compileStore = new CompileStore();
