// Active Typst-scripted document extensions, settings, and command/paste dispatch.

import type { EditorView } from "@codemirror/view";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { toast } from "svelte-sonner";
import {
  computeSafeChanges,
  detectCursorContextFromState,
  isCommandApplicable,
  translateEffectToUtf16,
  utf16ToUtf8Offset,
  type CursorSyntaxContext,
} from "#lib/extensions-helpers.ts";
import {
  extensionsGetSource,
  extensionsInstallFromGithub,
  extensionsList,
  extensionsReload,
  extensionsResetSettings,
  extensionsRunCommand,
  extensionsRunPaste,
  extensionsSetEnabled,
  extensionsSetPasteOrder,
  extensionsSetSetting,
  extensionsTrustWorkspace,
  extensionsUninstall,
} from "#lib/ipc/commands.ts";
import type {
  EditorEffectPayload,
  ExtensionCommandDef,
  ExtensionInfo,
  ExtensionInstallResult,
  ExtensionSourcePreview,
} from "#lib/ipc/types.ts";
import { editor } from "#lib/stores/editor.svelte.ts";

export type { CursorSyntaxContext };

export type PasteTransformOutcome = "applied" | "unhandled" | "aborted";

export interface RegisteredExtensionCommand {
  ext: ExtensionInfo;
  cmd: ExtensionCommandDef;
  fullId: string;
}

class ExtensionsStore {
  list = $state.raw<ExtensionInfo[]>([]);
  loaded = $state(false);

  private unlisten: UnlistenFn | null = null;
  private initialized = false;

  active = $derived(
    this.list.filter((e) => e.valid && e.enabled && e.trusted && !e.quarantined),
  );

  commands = $derived<RegisteredExtensionCommand[]>(
    this.active.flatMap((ext) =>
      ext.commands.map((cmd) => ({
        ext,
        cmd,
        fullId: `ext.${ext.id}.${cmd.id}`,
      })),
    ),
  );

  applicableCommands = $derived<RegisteredExtensionCommand[]>(
    this.commands.filter(({ cmd }) =>
      isCommandApplicable(cmd.when, editor.fileKind, editor.newTabOpen ? null : editor.relPath),
    ),
  );

  hasPasteHook = $derived(
    this.active.some(
      (e) =>
        Boolean(e.hooks.on_paste) &&
        e.permissions.includes("paste.transform") &&
        e.permissions.includes("editor.edit"),
    ),
  );

  init() {
    if (this.initialized) return;
    this.initialized = true;
    void this.refresh();
    void listen("extensions:changed", () => {
      void this.refresh();
    }).then((fn) => {
      if (!this.initialized) fn();
      else this.unlisten = fn;
    });
  }

  destroy() {
    this.initialized = false;
    this.unlisten?.();
    this.unlisten = null;
  }

  async refresh(): Promise<void> {
    const res = await extensionsList();
    res.match(
      (items) => {
        this.list = items;
        this.loaded = true;
      },
      () => {
        this.loaded = true;
      },
    );
  }

  async reload(): Promise<void> {
    const res = await extensionsReload();
    res.match(
      (items) => {
        this.list = items;
        this.loaded = true;
        toast.success(`Reloaded ${items.length} extension${items.length === 1 ? "" : "s"}`);
      },
      (err) => {
        toast.error(`Failed to reload extensions: ${err}`);
      },
    );
  }

  async setEnabled(id: string, enabled: boolean): Promise<void> {
    const res = await extensionsSetEnabled(id, enabled);
    if (res.isErr()) {
      toast.error(`Could not update extension: ${res.error}`);
      return;
    }
    await this.refresh();
  }

  async trustWorkspace(id: string, contentHash: string): Promise<void> {
    const res = await extensionsTrustWorkspace(id, contentHash);
    if (res.isErr()) {
      toast.error(`Could not trust extension: ${res.error}`);
      return;
    }
    toast.success("Workspace extension trusted");
    await this.refresh();
  }

  async setSetting(id: string, key: string, value: unknown): Promise<void> {
    const res = await extensionsSetSetting(id, key, value);
    if (res.isErr()) {
      toast.error(`Could not save setting: ${res.error}`);
      return;
    }
    await this.refresh();
  }

  async resetSettings(id: string): Promise<void> {
    const res = await extensionsResetSettings(id);
    if (res.isErr()) {
      toast.error(`Could not reset settings: ${res.error}`);
      return;
    }
    toast.success("Reset extension settings to defaults");
    await this.refresh();
  }

  async setPasteOrder(order: string[]): Promise<void> {
    const res = await extensionsSetPasteOrder(order);
    if (res.isErr()) {
      toast.error(`Could not save paste order: ${res.error}`);
      return;
    }
    await this.refresh();
  }

  async getSource(id: string): Promise<ExtensionSourcePreview | null> {
    const res = await extensionsGetSource(id);
    if (res.isErr()) {
      toast.error(`Could not read extension source: ${res.error}`);
      return null;
    }
    return res.value;
  }

  async installFromGithub(
    url: string,
    scope: "user" | "workspace",
    replace = false,
  ): Promise<{ ok: true; result: ExtensionInstallResult } | { ok: false; error: string }> {
    const res = await extensionsInstallFromGithub(url, scope, replace);
    if (res.isErr()) {
      return { ok: false, error: res.error };
    }
    const { name, version, replaced } = res.value;
    toast.success(
      replaced
        ? `Updated "${name}" (v${version})`
        : scope === "workspace"
          ? `Installed "${name}" — tap Trust to enable`
          : `Installed "${name}" (v${version})`,
    );
    await this.refresh();
    return { ok: true, result: res.value };
  }

  async uninstall(id: string): Promise<boolean> {
    const res = await extensionsUninstall(id);
    if (res.isErr()) {
      toast.error(`Could not remove extension: ${res.error}`);
      return false;
    }
    toast.success("Extension removed");
    await this.refresh();
    return true;
  }

  // ── Command & paste execution ──────────────────────────────────────────────

  async runCommand(extId: string, commandId: string, view: EditorView | null): Promise<void> {
    const docBefore = view?.state.doc ?? null;
    const docTextBefore = docBefore?.toString() ?? null;
    const relPathBefore = editor.relPath;
    const ctx = buildEditorContext(view, true);
    const res = await extensionsRunCommand(extId, commandId, ctx);
    res.match(
      (eff) => {
        if (view) {
          const stale =
            !view.dom.isConnected ||
            editor.view !== view ||
            editor.relPath !== relPathBefore ||
            (docBefore !== null && !docBefore.eq(view.state.doc));
          if (stale) {
            if (eff.edits.length > 0) {
              toast.warning("Document changed while extension was running — edits skipped");
            }
            return;
          }
        }
        const effUtf16 =
          view && docTextBefore !== null
            ? translateEffectToUtf16(eff, docTextBefore)
            : eff;
        applyEditorEffect(effUtf16, view, { isPaste: false, alreadyUtf16: true });
      },
      (err) => {
        toast.error(`Extension error: ${err}`);
      },
    );
  }

  /** Ask active `on_paste` extensions if they want to transform `pasteText`.
   *  Returns `'applied'` when edits were applied, `'unhandled'` when the
   *  caller should fall back to normal paste, or `'aborted'` when the buffer
   *  or selection changed in flight. */
  async tryTransformPaste(view: EditorView, pasteText: string): Promise<PasteTransformOutcome> {
    if (!this.hasPasteHook || !pasteText) return "unhandled";
    const docBefore = view.state.doc;
    const selBefore = view.state.selection.main;
    const ctx = {
      ...buildEditorContext(view, false),
      paste_text: pasteText,
    };
    const res = await extensionsRunPaste(ctx);
    if (!view.dom.isConnected) return "aborted";
    const stateMoved =
      !docBefore.eq(view.state.doc) ||
      view.state.selection.main.from !== selBefore.from ||
      view.state.selection.main.to !== selBefore.to;
    if (res.isErr()) {
      return stateMoved ? "aborted" : "unhandled";
    }
    if (stateMoved) return "aborted";
    const effUtf16 = translateEffectToUtf16(res.value, docBefore.toString());
    if (!effUtf16.handled || effUtf16.edits.length === 0) return "unhandled";

    const normalizedRawPaste = pasteText.replace(/\r\n?/g, "\n");
    const rawFallback =
      effUtf16.edits.length === 1
        ? {
            from: Math.max(0, Math.min(effUtf16.edits[0]!.from, docBefore.length)),
            insertedLen: effUtf16.edits[0]!.insert.length,
            insertedText: effUtf16.edits[0]!.insert,
            rawText: normalizedRawPaste,
          }
        : null;

    const applied = applyEditorEffect(effUtf16, view, {
      isPaste: true,
      alreadyUtf16: true,
      onRevertRaw: rawFallback
        ? () => {
            if (!view.dom.isConnected) return;
            const end = rawFallback.from + rawFallback.insertedLen;
            if (
              end <= view.state.doc.length &&
              view.state.sliceDoc(rawFallback.from, end) === rawFallback.insertedText
            ) {
              view.dispatch({
                changes: {
                  from: rawFallback.from,
                  to: end,
                  insert: rawFallback.rawText,
                },
                selection: {
                  anchor: rawFallback.from + rawFallback.rawText.length,
                },
                userEvent: "input.paste",
              });
              view.focus();
            }
          }
        : undefined,
    });
    return applied ? "applied" : "unhandled";
  }
}

export function detectCursorContext(view: EditorView | null): CursorSyntaxContext {
  if (!view) return "unknown";
  const relPath = editor.newTabOpen ? null : editor.relPath;
  if (relPath && !relPath.toLowerCase().endsWith(".typ")) return "unknown";
  return detectCursorContextFromState(view.state);
}

function buildEditorContext(view: EditorView | null, includeFullText: boolean) {
  const relPath = editor.newTabOpen ? null : editor.relPath;
  const docText = view ? view.state.doc.toString() : editor.loadedText;
  const docLen = docText.length;
  const from = view ? view.state.selection.main.from : 0;
  const to = view ? view.state.selection.main.to : 0;
  const clampedFrom = Math.max(0, Math.min(from, docLen));
  const clampedTo = Math.max(clampedFrom, Math.min(to, docLen));
  const selectedText = docText.slice(clampedFrom, clampedTo);
  const utf8From = utf16ToUtf8Offset(docText, clampedFrom);
  const utf8To = utf16ToUtf8Offset(docText, clampedTo);
  return {
    file_path: relPath,
    cursor_context: detectCursorContext(view),
    ...(includeFullText ? { text: docText } : {}),
    selection: {
      from: utf8From,
      to: utf8To,
      text: selectedText,
    },
  };
}

interface ApplyEffectOptions {
  isPaste: boolean;
  alreadyUtf16?: boolean;
  onRevertRaw?: () => void;
}

function applyEditorEffect(
  rawEff: EditorEffectPayload,
  view: EditorView | null,
  opts: ApplyEffectOptions,
): boolean {
  const eff =
    !opts.alreadyUtf16 && view
      ? translateEffectToUtf16(rawEff, view.state.doc.toString())
      : rawEff;
  let applied = false;
  if (eff.edits.length > 0 && view) {
    const docLen = view.state.doc.length;
    const safe = computeSafeChanges(eff.edits, docLen);
    if (!safe) return false;
    const { changes, newDocLen } = safe;
    const txSpec: Parameters<EditorView["dispatch"]>[0] = {
      changes,
      scrollIntoView: true,
      userEvent: opts.isPaste ? "input.paste" : "input.extension",
    };
    if (typeof eff.cursor === "number" && Number.isFinite(eff.cursor) && eff.cursor >= 0) {
      txSpec.selection = { anchor: Math.min(Math.floor(eff.cursor), newDocLen) };
    } else if (changes.length === 1) {
      const c = changes[0]!;
      txSpec.selection = { anchor: Math.min(c.from + c.insert.length, newDocLen) };
    }
    view.dispatch(txSpec);
    view.focus();
    applied = true;
  }

  if (eff.toast) {
    const toastOpts = opts.onRevertRaw
      ? {
          action: {
            label: "Keep raw",
            onClick: opts.onRevertRaw,
          },
        }
      : undefined;
    const showToast =
      {
        success: toast.success,
        warning: toast.warning,
        error: toast.error,
        info: toast.info,
      }[eff.toast.level] ?? toast.info;
    showToast(eff.toast.message, toastOpts);
  }

  return applied;
}

export const extensions = new ExtensionsStore();
