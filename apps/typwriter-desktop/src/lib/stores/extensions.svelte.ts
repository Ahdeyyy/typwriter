// Active Typst-scripted extensions, presentation plans, and command/paste dispatch.

import type { EditorView } from '@codemirror/view';
import { toast } from 'svelte-sonner';

import {
    computeSafeChanges,
    detectCursorContextFromState,
    translateEffectToUtf16,
    utf16ToUtf8Offset,
    type CursorSyntaxContext,
} from '#lib/extensions-helpers.ts';
import {
    extensionsCreateScaffold,
    extensionsForkBuiltin,
    extensionsGetSource,
    extensionsInstallFromGithub,
    extensionsList,
    extensionsOpenDir,
    extensionsRevealPath,
    extensionsPresentationPlan,
    extensionsReload,
    extensionsResetSettings,
    extensionsRunCommand,
    extensionsRunPaste,
    extensionsSetEnabled,
    extensionsSetPasteOrder,
    extensionsSetSetting,
    extensionsTrustWorkspace,
} from '#lib/ipc/commands.ts';
import { crossWindowState } from '#lib/ipc/cross-window-state.svelte.ts';
import { logError } from '#lib/logger.ts';
import { editor } from '#lib/stores/editor.svelte.ts';
import { editorFormat } from '#lib/stores/editor-format.svelte.ts';
import { preview } from '#lib/stores/preview.svelte.ts';
import type {
    EditorEffectPayload,
    ExtensionCommandDef,
    ExtensionInfo,
    ExtensionInstallResult,
    ExtensionScaffoldResult,
    ExtensionSourcePreview,
    PresentationPlan,
    SlidePlanEntry,
} from '#lib/types.ts';

export type { CursorSyntaxContext };

export type PasteTransformOutcome = 'applied' | 'unhandled' | 'aborted';

export interface RegisteredExtensionCommand {
    ext: ExtensionInfo;
    cmd: ExtensionCommandDef;
    fullId: string;
}

class ExtensionsStore {
    list = $state.raw<ExtensionInfo[]>([]);
    loaded = $state(false);
    presentationPlan = $state.raw<PresentationPlan | null>(null);

    /** Current element-reveal animation position on the active slide (`page` +
     *  `step`, where 0 = initial slide state and 1..=N = progressive reveals).
     *  Coupled with `page` inside a single cross-window message so navigating
     *  between slides NEVER triggers stale step animations on the departing
     *  slide while the two windows synchronize `visiblePage`. */
    private _slidePosition = crossWindowState<{ page: number; step: number }>(
        'preview:slidePosition',
        { page: 0, step: 0 },
    );
    get slidePosition(): { page: number; step: number } {
        return this._slidePosition.value;
    }
    stepForPage(page: number): number {
        const pos = this._slidePosition.value;
        return pos.page === page ? pos.step : 0;
    }
    get slideStep(): number {
        return this.stepForPage(preview.visiblePage);
    }
    set slideStep(v: number) {
        this.setSlidePosition(preview.visiblePage, v);
    }
    setSlidePosition(page: number, step: number): void {
        const nextPage = Math.max(0, page);
        const nextStep = Math.max(0, step);
        const cur = this._slidePosition.value;
        if (cur.page === nextPage && cur.step === nextStep) return;
        this._slidePosition.set({ page: nextPage, step: nextStep });
    }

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

    hasPasteHook = $derived(
        this.active.some(
            (e) =>
                Boolean(e.hooks.on_paste) &&
                e.permissions.includes('paste.transform') &&
                e.permissions.includes('editor.edit'),
        ),
    );

    hasPresentationHook = $derived(
        this.active.some(
            (e) =>
                Boolean(e.hooks.slide_plan || e.hooks.transition || e.hooks.animate_element) &&
                e.permissions.includes('presentation.animate'),
        ),
    );

    private _planRequestId = 0;
    private _lastPlanError: string | null = null;

    async refresh(): Promise<void> {
        const res = await extensionsList();
        res.match(
            (items) => {
                this.list = items;
                this.loaded = true;
            },
            (err) => {
                logError('extensions: list failed:', err);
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
                toast.success(
                    `Reloaded ${items.length} extension${items.length === 1 ? '' : 's'}`,
                );
            },
            (err) => {
                logError('extensions: reload failed:', err);
                toast.error(`Failed to reload extensions: ${err}`);
            },
        );
    }

    async setEnabled(id: string, enabled: boolean): Promise<void> {
        const res = await extensionsSetEnabled(id, enabled);
        if (res.isErr()) {
            logError('extensions: setEnabled failed:', res.error);
            toast.error(`Could not update extension: ${res.error}`);
            return;
        }
        await this.refresh();
    }

    async trustWorkspace(id: string, contentHash: string): Promise<void> {
        const res = await extensionsTrustWorkspace(id, contentHash);
        if (res.isErr()) {
            logError('extensions: trustWorkspace failed:', res.error);
            toast.error(`Could not trust extension: ${res.error}`);
            return;
        }
        toast.success('Workspace extension trusted');
        await this.refresh();
    }

    async revealPath(path: string): Promise<void> {
        const res = await extensionsRevealPath(path);
        if (res.isErr()) {
            logError('extensions: revealPath failed:', res.error);
            toast.error(`Could not open extensions folder: ${res.error}`);
        }
    }

    async openFolder(): Promise<void> {
        const res = await extensionsOpenDir();
        res.match(
            (dir) => {
                void this.revealPath(dir);
            },
            (err) => {
                logError('extensions: openFolder failed:', err);
                toast.error(`Could not open extensions folder: ${err}`);
            },
        );
    }

    async setSetting(id: string, key: string, value: unknown): Promise<void> {
        const res = await extensionsSetSetting(id, key, value);
        if (res.isErr()) {
            logError('extensions: setSetting failed:', res.error);
            toast.error(`Could not save setting: ${res.error}`);
            return;
        }
        await this.refresh();
    }

    async resetSettings(id: string): Promise<void> {
        const res = await extensionsResetSettings(id);
        if (res.isErr()) {
            logError('extensions: resetSettings failed:', res.error);
            toast.error(`Could not reset settings: ${res.error}`);
            return;
        }
        toast.success('Reset extension settings to defaults');
        await this.refresh();
    }

    async setPasteOrder(order: string[]): Promise<void> {
        const res = await extensionsSetPasteOrder(order);
        if (res.isErr()) {
            logError('extensions: setPasteOrder failed:', res.error);
            toast.error(`Could not save paste order: ${res.error}`);
            return;
        }
        await this.refresh();
    }

    async createScaffold(
        id: string,
        name: string,
        template: 'command' | 'paste' | 'presentation',
        scope: 'user' | 'workspace',
    ): Promise<ExtensionScaffoldResult | null> {
        const res = await extensionsCreateScaffold(id, name, template, scope);
        if (res.isErr()) {
            logError('extensions: createScaffold failed:', res.error);
            toast.error(`Could not create extension: ${res.error}`);
            return null;
        }
        toast.success(`Created extension "${name}"`);
        await this.refresh();
        return res.value;
    }

    async forkBuiltin(id: string): Promise<ExtensionScaffoldResult | null> {
        const res = await extensionsForkBuiltin(id);
        if (res.isErr()) {
            logError('extensions: forkBuiltin failed:', res.error);
            toast.error(`Could not fork extension: ${res.error}`);
            return null;
        }
        toast.success(`Copied "${id}" to user extensions folder`);
        await this.refresh();
        return res.value;
    }

    async getSource(id: string): Promise<ExtensionSourcePreview | null> {
        const res = await extensionsGetSource(id);
        if (res.isErr()) {
            logError('extensions: getSource failed:', res.error);
            toast.error(`Could not read extension source: ${res.error}`);
            return null;
        }
        return res.value;
    }

    async installFromGithub(
        url: string,
        scope: 'user' | 'workspace',
        replace = false,
    ): Promise<{ ok: true; result: ExtensionInstallResult } | { ok: false; error: string }> {
        const res = await extensionsInstallFromGithub(url, scope, replace);
        if (res.isErr()) {
            logError('extensions: installFromGithub failed:', res.error);
            return { ok: false, error: res.error };
        }
        const { name, version, replaced } = res.value;
        toast.success(
            replaced
                ? `Updated "${name}" (v${version})`
                : scope === 'workspace'
                  ? `Installed "${name}" — click Trust to enable`
                  : `Installed "${name}" (v${version})`,
        );
        await this.refresh();
        return { ok: true, result: res.value };
    }

    // ── Presentation plan helpers ─────────────────────────────────────────────

    slideEntry(page: number): SlidePlanEntry | null {
        const slides = this.presentationPlan?.slides;
        if (!slides) return null;
        const direct = slides[page];
        if (direct?.page === page) return direct;
        return slides.find((s) => s.page === page) ?? null;
    }

    async refreshPresentationPlan(): Promise<PresentationPlan | null> {
        if (!this.hasPresentationHook) {
            this.presentationPlan = null;
            if (preview.rendererOverride !== null) {
                preview.rendererOverride = null;
            }
            return null;
        }
        const req = ++this._planRequestId;
        const res = await extensionsPresentationPlan();
        if (req !== this._planRequestId) return this.presentationPlan;
        if (res.isErr()) {
            logError('extensions: presentation plan failed:', res.error);
            if (res.error !== this._lastPlanError) {
                this._lastPlanError = res.error;
                toast.error(`Presentation extension error: ${res.error}`);
            }
            return null;
        }
        this._lastPlanError = null;
        this.presentationPlan = res.value;
        // When presenting a deck with extension-driven transitions or element
        // animations, automatically request SVG rendering so `<g data-typst-label>`
        // targets are crisp and directly animatable.
        if (preview.presenting || preview.presentationMode) {
            preview.rendererOverride = res.value.requires_svg ? 'svg' : null;
        }
        return res.value;
    }

    clearPresentationOverride(): void {
        if (preview.rendererOverride !== null) {
            preview.rendererOverride = null;
        }
        this.setSlidePosition(0, 0);
    }

    // ── Authoring command & paste execution ───────────────────────────────────

    async runCommand(
        extId: string,
        commandId: string,
        view: EditorView | null,
    ): Promise<void> {
        const docBefore = view?.state.doc ?? null;
        const ctx = buildEditorContext(view, true);
        const res = await extensionsRunCommand(extId, commandId, ctx);
        res.match(
            (eff) => {
                if (view && (!view.dom.isConnected || (docBefore && !docBefore.eq(view.state.doc)))) {
                    if (eff.edits.length > 0) {
                        toast.warning('Document changed while extension was running — edits skipped');
                    }
                    return;
                }
                applyEditorEffect(eff, view, { isPaste: false });
            },
            (err) => {
                logError(`extension command ${extId}.${commandId} failed:`, err);
                toast.error(`Extension error: ${err}`);
            },
        );
    }

    /** Ask active `on_paste` extensions if they want to transform `pasteText`.
     *  Returns `'applied'` when edits were applied, `'unhandled'` when the
     *  caller should fall back to normal paste, or `'aborted'` when the buffer
     *  or selection changed in flight (caller must NOT paste stale text). */
    async tryTransformPaste(
        view: EditorView,
        pasteText: string,
    ): Promise<PasteTransformOutcome> {
        if (!this.hasPasteHook || !pasteText) return 'unhandled';
        const docBefore = view.state.doc;
        const selBefore = view.state.selection.main;
        const ctx = {
            ...buildEditorContext(view, false),
            paste_text: pasteText,
        };
        const res = await extensionsRunPaste(ctx);
        if (!view.dom.isConnected) return 'aborted';
        const stateMoved =
            !docBefore.eq(view.state.doc) ||
            view.state.selection.main.from !== selBefore.from ||
            view.state.selection.main.to !== selBefore.to;
        if (res.isErr()) {
            logError('extensions: on_paste failed:', res.error);
            return stateMoved ? 'aborted' : 'unhandled';
        }
        if (stateMoved) return 'aborted';
        const effUtf16 = translateEffectToUtf16(res.value, docBefore.toString());
        if (!effUtf16.handled || effUtf16.edits.length === 0) return 'unhandled';

        // Capture replacement range so the toast's "Keep raw" action can swap
        // the transformed snippet back to the verbatim clipboard text.
        const normalizedRawPaste = pasteText.replace(/\r\n?/g, '\n');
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
                              userEvent: 'input.paste',
                          });
                          editorFormat.refresh(view);
                          view.focus();
                      }
                  }
                : undefined,
        });
        return applied ? 'applied' : 'unhandled';
    }
}

/** Determine the Typst syntactic context at `pos` using the Lezer parse tree. */
export function detectCursorContext(view: EditorView | null): CursorSyntaxContext {
    if (!view) return 'unknown';
    const tab = editor.activeTab;
    if (tab && !tab.relPath.endsWith('.typ')) return 'unknown';
    return detectCursorContextFromState(view.state);
}

function buildEditorContext(view: EditorView | null, includeFullText: boolean) {
    const tab = editor.activeTab;
    const docText = view ? view.state.doc.toString() : (tab?.content ?? '');
    const docLen = docText.length;
    const from = view ? view.state.selection.main.from : editor.selection.from;
    const to = view ? view.state.selection.main.to : editor.selection.to;
    const clampedFrom = Math.max(0, Math.min(from, docLen));
    const clampedTo = Math.max(clampedFrom, Math.min(to, docLen));
    const selectedText = docText.slice(clampedFrom, clampedTo);
    // Typst strings are UTF-8 byte-indexed (`str.len()`, `str.slice()`, `regex.matches`),
    // so convert CodeMirror's UTF-16 code units to UTF-8 bytes at the boundary.
    const utf8From = utf16ToUtf8Offset(docText, clampedFrom);
    const utf8To = utf16ToUtf8Offset(docText, clampedTo);
    return {
        file_path: tab?.relPath ?? null,
        cursor_context: detectCursorContext(view),
        ...(includeFullText ? { text: docText } : {}),
        selection: {
            from: utf8From,
            to: utf8To,
            text: selectedText,
        },
    };
}

export interface ApplyEffectOptions {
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
        if (!safe) {
            logError('extensions: rejected overlapping edits from extension');
            return false;
        }
        const { changes, newDocLen } = safe;
        const txSpec: Parameters<EditorView['dispatch']>[0] = {
            changes,
            userEvent: opts.isPaste ? 'input.paste' : 'input.extension',
        };
        if (typeof eff.cursor === 'number' && Number.isFinite(eff.cursor) && eff.cursor >= 0) {
            txSpec.selection = { anchor: Math.min(Math.floor(eff.cursor), newDocLen) };
        } else if (changes.length === 1) {
            // Place caret at the end of the inserted text instead of leaving it
            // before the pasted/converted expression.
            const c = changes[0]!;
            txSpec.selection = { anchor: Math.min(c.from + c.insert.length, newDocLen) };
        }
        view.dispatch(txSpec);
        editorFormat.refresh(view);
        view.focus();
        applied = true;
    }

    if (eff.toast) {
        const toastOpts = opts.onRevertRaw
            ? {
                  action: {
                      label: 'Keep raw',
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
