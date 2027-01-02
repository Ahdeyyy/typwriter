<script lang="ts">
  import { onMount } from "svelte";
  import { watch } from "runed";
  import { mode } from "mode-watcher";
  import { lineNumbers, type EditorView } from "@codemirror/view";
  import {
    createEditorView,
    loadDocInto,
    themeC,
    lineNumbersC,
    fontSizeC,
    spellC,
    themeExtensionFor,
    fontThemeFor,
  } from "#lib/editor/create-editor.ts";
  import { inlineTitleFor, setInlineTitle } from "#lib/editor/inline-title.ts";
  import { immersive } from "#lib/stores/immersive.svelte.ts";
  import {
    setInlineDiagnostics,
    type InlineDiagnostic,
  } from "#lib/editor/inline-diagnostics.ts";
  import { editor } from "#lib/stores/editor.svelte.ts";
  import { isTypstPath } from "#lib/paths.ts";
  import { settings } from "#lib/stores/settings.svelte.ts";
  import { compileStore } from "#lib/stores/compile.svelte.ts";
  import { completions } from "#lib/editor/completion-controller.svelte.ts";
  import { refreshSpell, spellcheckFor } from "#lib/editor/spellcheck/index.ts";

  let host = $state<HTMLElement | null>(null);
  let lastHadDiagnostics = false;

  function collectDiagnostics(relPath: string): InlineDiagnostic[] {
    const diags: InlineDiagnostic[] = [];
    for (const d of compileStore.errors) {
      if (d.filePath === relPath && d.range !== null) {
        diags.push({ line: d.range.startLine, severity: d.severity, message: d.message });
      }
    }
    for (const d of compileStore.warnings) {
      if (d.filePath === relPath && d.range !== null) {
        diags.push({ line: d.range.startLine, severity: d.severity, message: d.message });
      }
    }
    return diags;
  }

  function syncDiagnostics(view: EditorView, relPath: string, force = false) {
    const diags = collectDiagnostics(relPath);
    if (!force && diags.length === 0 && !lastHadDiagnostics) return;
    lastHadDiagnostics = diags.length > 0;
    view.dispatch({ effects: setInlineDiagnostics.of(diags) });
  }

  onMount(() => {
    if (!host) return;
    const relPath = editor.relPath ?? "";
    const cursor = relPath ? editor.takePendingCursor(relPath) : null;
    const view = createEditorView(host, editor.loadedText, relPath, cursor);
    editor.view = view;
    // Scrolling the text hides the phone header, dock and status bar.
    const unbindImmersive = immersive.bind("editor", view.scrollDOM);
    lastHadDiagnostics = false;
    if (relPath) syncDiagnostics(view, relPath);
    return () => {
      unbindImmersive();
      // A history/back transition may unmount while a save is still draining.
      // Keep the seed current if this screen is mounted again before it ends.
      if (editor.relPath && !editor.loading && editor.fileKind === "text") {
        editor.loadedText = view.state.doc.toString();
      }
      completions.clear();
      view.destroy();
      editor.view = null;
    };
  });

  // Swap file buffers in place via `setState` instead of tearing down and
  // recreating the EditorView on every tab switch.
  watch(
    () => editor.docLoadSeq,
    () => {
      const view = editor.view;
      const relPath = editor.relPath;
      if (!view || !relPath || editor.fileKind !== "text") return;
      const cursor = editor.takePendingCursor(relPath);
      completions.clear();
      editor.programmatic(() => loadDocInto(view, editor.loadedText, relPath, cursor));
      lastHadDiagnostics = false;
      syncDiagnostics(view, relPath);
    },
    { lazy: true },
  );

  // Every watcher below drives CodeMirror, and everything they touch — building
  // the extension set, dispatching a transaction — runs plugin code that reads
  // stores of its own (`caret-visibility` reads `keyboard.visible`). Read inside
  // an effect, those become dependencies of that effect. `watch` tracks only
  // its source getters, keeping keyboard and cursor changes out of the sync.
  // All setting watchers are `{ lazy: true }` because `createEditorView` already
  // seeds every compartment with current settings on mount.

  // Theme follows mode-watcher.
  watch(
    () => mode.current === "dark",
    (isDark) => {
      editor.view?.dispatch({ effects: themeC.reconfigure(themeExtensionFor(isDark)) });
    },
    { lazy: true },
  );

  // Line numbers toggle.
  watch(
    () => settings.showLineNumbers,
    (show) => {
      editor.view?.dispatch({ effects: lineNumbersC.reconfigure(show ? lineNumbers() : []) });
    },
    { lazy: true },
  );

  // Inline title follows renames, moves, and its setting.
  watch(
    [() => editor.relPath, () => settings.showInlineTitle],
    ([relPath, show]) => {
      const title = show ? inlineTitleFor(relPath ?? "") : "";
      editor.view?.dispatch({ effects: setInlineTitle.of(title) });
    },
    { lazy: true },
  );

  // Spell check follows its setting; a file switch rebuilds the extensions
  // (and so this compartment) anyway, which is why relPath isn't watched.
  watch(
    () => settings.spellcheck,
    (on) => {
      editor.view?.dispatch({
        effects: spellC.reconfigure(spellcheckFor(isTypstPath(editor.relPath), on)),
      });
    },
    { lazy: true },
  );

  // Words added to (or removed from) the dictionary re-derive the underlines
  // from the cache; nothing is re-checked.
  watch(
    () => settings.spellIgnoredWords,
    () => {
      editor.view?.dispatch({ effects: refreshSpell.of(null) });
    },
    { lazy: true },
  );

  // Font size.
  watch(
    () => settings.editorFontSize,
    (size) => {
      editor.view?.dispatch({ effects: fontSizeC.reconfigure(fontThemeFor(size)) });
    },
    { lazy: true },
  );

  // Inline diagnostics: project the compile store's errors/warnings for the
  // active file into the editor as end-of-line chips. Re-runs after every
  // compile and on file switch (relPath).
  watch(
    [() => editor.relPath, () => compileStore.errors, () => compileStore.warnings],
    ([relPath]) => {
      const view = editor.view;
      if (!view || editor.fileKind !== "text" || !relPath) return;
      syncDiagnostics(view, relPath);
    },
    { lazy: true },
  );
</script>

<div bind:this={host} class="h-full min-h-0 w-full overflow-hidden"></div>
