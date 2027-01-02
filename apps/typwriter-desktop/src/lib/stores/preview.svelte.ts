import {
    enterPresentation,
    exitPresentation,
    jumpFromCursor,
    setZoom,
    syncPreview,
    triggerPreview,
} from '#lib/ipc/commands.ts'; // triggerPreview still used by zoom/refresh paths
import {
    emitEditorCursorPosition,
    onEditorCursorPosition,
    onPreviewCompileState,
    onPreviewPageRemoved,
    onPreviewPageUpdated,
    onPreviewTotalPages,
    type UnlistenFn,
} from '#lib/ipc/events.ts';
import type {
    CompileReason,
    DisplayInfo,
    PreviewHighlightRect,
    PreviewRenderer,
    PreviewScrollTarget,
} from '#lib/types.ts';
import { logError, logPreview } from '#lib/logger.ts';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { crossWindowState } from '#lib/ipc/cross-window-state.svelte.ts';
import { settings } from './settings.svelte';

const PREVIEW_WINDOW_LABEL = 'preview';

function isPopoutWindow(): boolean {
    try {
        return getCurrentWindow().label === PREVIEW_WINDOW_LABEL;
    } catch {
        return false;
    }
}

const CURSOR_DEBOUNCE = 200;
/** Ceiling on the render scale presentation mode will ask for. A slide is
 *  rendered to a bitmap per page, and the preview keeps a decode window around
 *  the visible page — 4 px/pt already covers a 4K projector for a 16:9 slide,
 *  and going higher trades sharpness nobody can see for memory. */
const PRESENTATION_MAX_ZOOM = 4.0;
// How long the cursor-sync highlight stays on screen before fading out. Must
// match the `cursor-sync-fade` CSS animation in the preview components.
const HIGHLIGHT_DURATION = 1600;

class PreviewStore {
    /** Per-page hex fingerprint (null while a page slot exists but no
     *  render has arrived yet). Rendered PNGs live in the Rust page cache
     *  and are fetched on demand via the `previewimg` URI scheme. */
    pages = $state<(string | null)[]>([]);
    isCompiling = $state(false);
    lastCompileRevision = $state(0);
    lastCompileReason = $state<CompileReason>('explicit');
    /** The last compile produced no document, so what's on screen (if anything)
     *  is the previous successful render. Window-local rather than a
     *  `crossWindowState` channel: both windows listen to `preview:compile-state`
     *  directly, and `sync_preview` re-publishes it to a late mount. */
    staleRender = $state(false);
    poppedOut = $state(false);
    presentationMode = $state(false);
    /** The display the slide is currently projected on, as resolved by Rust.
     *  Non-null exactly while `presentationMode` is on; its pixel width drives
     *  the render scale. */
    presentationDisplay = $state<DisplayInfo | null>(null);
    /** Whether the in-workspace preview pane is currently shown. Window-local;
     *  kept up to date by the workspace page. Used to skip cursor-sync work
     *  when nothing would display the result. */
    paneVisible = $state(true);

    /** Transient highlight drawn over the preview after a cursor-sync jump so the
     *  user can see which rendered text the caret maps to. Cleared automatically
     *  after `HIGHLIGHT_DURATION`. `nonce` changes on every set so the component
     *  can restart its fade animation even when the same page is highlighted
     *  twice in a row. Rects/dimensions are in typst points. */
    highlight = $state<{
        page: number;
        rects: PreviewHighlightRect[];
        pageWidth: number;
        pageHeight: number;
        nonce: number;
    } | null>(null);

    // Synced across every Tauri window so the popout and main pane stay
    // consistent without each consumer wiring its own listener. See
    // `#lib/ipc/cross-window-state.svelte.ts`.
    private _zoom = crossWindowState<number>('preview:zoom', 2.0);
    private _paginated = crossWindowState<boolean>('preview:paginated', false);
    private _totalPages = crossWindowState<number>('preview:totalPages', 0);
    private _scrollTarget = crossWindowState<PreviewScrollTarget | null>(
        'preview:scrollTarget',
        null,
    );
    private _visiblePage = crossWindowState<number>('preview:visiblePage', 0);
    // Mirror of "a presentation is running", broadcast so the main window's
    // Present button can show — and cancel — it. Deliberately separate from the
    // window-local `presentationMode`, which drives the black full-bleed
    // layout: the main window must keep its normal pane while projecting.
    private _presenting = crossWindowState<boolean>('preview:presenting', false);
    private _blackout = crossWindowState<boolean>('preview:blackout', false);
    private _rendererOverride = crossWindowState<PreviewRenderer | null>('preview:rendererOverride', null);
    rehearsalMode = $state(false);
    get presenting(): boolean { return this._presenting.value; }
    set presenting(v: boolean) { this._presenting.set(v); }
    get blackout(): boolean { return this._blackout.value; }
    set blackout(v: boolean) { this._blackout.set(v); }
    get rendererOverride(): PreviewRenderer | null { return this._rendererOverride.value; }
    set rendererOverride(v: PreviewRenderer | null) { this._rendererOverride.set(v); }
    /** Active renderer: extension/presentation override takes precedence over user setting. */
    effectiveRenderer = $derived<PreviewRenderer>(this._rendererOverride.value ?? settings.previewRenderer);
    get visiblePage(): number { return this._visiblePage.value; }
    set visiblePage(v: number) { this._visiblePage.set(v); }
    get totalPages(): number { return this._totalPages.value; }
    set totalPages(v: number) { this._totalPages.set(v); }
    get zoom(): number { return this._zoom.value; }
    set zoom(v: number) { this._zoom.set(v); }
    get paginated(): boolean { return this._paginated.value; }
    set paginated(v: boolean) { this._paginated.set(v); }
    get scrollTarget(): PreviewScrollTarget | null { return this._scrollTarget.value; }
    set scrollTarget(v: PreviewScrollTarget | null) { this._scrollTarget.set(v); }

    private _unlisteners: UnlistenFn[] = [];
    // Bumped by every `init`/`destroy` so listener registrations that resolve
    // after a destroy (or a newer init) are disposed instead of leaking — a
    // fast unmount/remount would otherwise double-register every handler.
    private _initGen = 0;
    private _cursorTimer: ReturnType<typeof setTimeout> | null = null;
    private _highlightTimer: ReturnType<typeof setTimeout> | null = null;
    private _highlightNonce = 0;
    private _paginatedBeforePresentation = false;
    private _zoomBeforePresentation: number | null = null;
    private _presentationScaleApplied = false;
    /** Coalesces rapid bursts of `preview:page-updated` events (e.g. 100 pages
     *  emitted at once on open/zoom) into a single reactive flush per microtask,
     *  eliminating O(N²) `syncPagesEffect` re-scans. */
    private _pendingPageUpdates = new Map<number, string>();
    private _pageFlushScheduled = false;

    private _flushPendingPageUpdates(): void {
        this._pageFlushScheduled = false;
        if (this._pendingPageUpdates.size === 0) return;
        const updates = this._pendingPageUpdates;
        this._pendingPageUpdates = new Map();
        let maxIdx = -1;
        for (const idx of updates.keys()) {
            if (idx > maxIdx) maxIdx = idx;
        }
        while (this.pages.length <= maxIdx) {
            this.pages.push(null);
        }
        for (const [idx, fp] of updates) {
            this.pages[idx] = fp;
        }
    }

    async init(): Promise<void> {
        const gen = ++this._initGen;
        const popout = isPopoutWindow();

        // Only the main window seeds the zoom from settings. Skip the redundant
        // `await getZoom()` round-trip right after `setZoom(desiredZoom)`.
        const zoomPromise = !popout
            ? (() => {
                  const desiredZoom = settings.defaultPreviewZoom;
                  this.zoom = desiredZoom;
                  return setZoom(desiredZoom).mapErr((err) =>
                      logError('preview: applying default zoom failed:', err)
                  );
              })()
            : Promise.resolve();

        // Register all event listeners concurrently instead of awaiting 5–6
        // sequential IPC round-trips.
        const [
            ,
            totalPagesResult,
            updatedResult,
            removedResult,
            cursorResult,
            compileStateResult,
        ] = await Promise.all([
            zoomPromise,
            onPreviewTotalPages(({ count }) => {
                logPreview('event:total-pages', {
                    count,
                    prevCount: this.totalPages,
                    prevPagesLen: this.pages.length,
                });
                // Flush any queued page updates before resizing, and drop any
                // pending updates beyond the new length.
                for (const idx of [...this._pendingPageUpdates.keys()]) {
                    if (idx >= count) this._pendingPageUpdates.delete(idx);
                }
                this.totalPages = count;
                while (this.pages.length < count) {
                    this.pages.push(null);
                }
                if (this.pages.length > count) {
                    this.pages = this.pages.slice(0, count);
                }
            }),
            onPreviewPageUpdated(({ index, fingerprint }) => {
                this._pendingPageUpdates.set(index, fingerprint);
                if (!this._pageFlushScheduled) {
                    this._pageFlushScheduled = true;
                    queueMicrotask(() => this._flushPendingPageUpdates());
                }
            }),
            onPreviewPageRemoved(({ index }) => {
                this._flushPendingPageUpdates();
                logPreview('event:page-removed', {
                    index,
                    prevPagesLen: this.pages.length,
                    prevTotal: this.totalPages,
                });
                if (index < this.pages.length) this.pages.splice(index, 1);
                this.totalPages = this.pages.length;
            }),
            popout
                ? onEditorCursorPosition(({ path, offset, showHighlight }) => {
                      this._runCursorJump(path, offset, showHighlight);
                  })
                : Promise.resolve(null),
            onPreviewCompileState(({ status, revision, reason, stale }) => {
                logPreview('event:compile-state', { status, revision, reason, stale });
                this.isCompiling = status === 'started';
                this.lastCompileRevision = revision;
                this.lastCompileReason = reason;
                this.staleRender = stale;
            }),
        ]);

        const registered: UnlistenFn[] = [];
        const register = (
            label: string,
            res: Awaited<ReturnType<typeof onPreviewTotalPages>> | null,
        ): boolean => {
            if (!res) return true;
            if (res.isOk()) {
                if (gen !== this._initGen) {
                    res.value();
                    return false;
                }
                registered.push(res.value);
            } else {
                logError(`preview: ${label} listener failed:`, res.error);
            }
            return true;
        };

        const active =
            register('onPreviewTotalPages', totalPagesResult) &&
            register('onPreviewPageUpdated', updatedResult) &&
            register('onPreviewPageRemoved', removedResult) &&
            register('onEditorCursorPosition', cursorResult) &&
            register('onPreviewCompileState', compileStateResult);

        if (!active || gen !== this._initGen) {
            for (const unlisten of registered) unlisten();
            return;
        }
        this._unlisteners.push(...registered);

        syncPreview().mapErr((err) =>
            logError('preview: initial syncPreview failed:', err)
        );
    }

    destroy(): void {
        this._initGen++;
        for (const unlisten of this._unlisteners) {
            unlisten();
        }
        this._unlisteners = [];
        if (this._cursorTimer !== null) {
            clearTimeout(this._cursorTimer);
            this._cursorTimer = null;
        }
        this._clearHighlight();
        this._pendingPageUpdates.clear();
        this._pageFlushScheduled = false;
        // Reset only window-local state. `totalPages`/`scrollTarget` are
        // crossWindowState channels — writing them here would broadcast the
        // reset and blank a still-open popout; `sync_preview` re-seeds a
        // remounting main window anyway.
        this.pages = [];
        this.isCompiling = false;
        this.staleRender = false;
        this.lastCompileRevision = 0;
        this.lastCompileReason = 'explicit';
        this.presentationMode = false;
        this.presentationDisplay = null;
        this._zoomBeforePresentation = null;
        this._presentationScaleApplied = false;
    }

    /** Drop cached page state from a previous workspace. Listeners and the
     *  popped-out window state stay intact — only the rendered pages are
     *  flushed so we don't briefly show the wrong document while the new
     *  workspace compiles. */
    clear(): void {
        if (this._cursorTimer !== null) {
            clearTimeout(this._cursorTimer);
            this._cursorTimer = null;
        }
        this._clearHighlight();
        this._pendingPageUpdates.clear();
        this._pageFlushScheduled = false;
        this.pages = [];
        this.totalPages = 0;
        this.scrollTarget = null;
        this.isCompiling = false;
        this.staleRender = false;
        // A different document starts at its own beginning. `visiblePage` is a
        // cross-window channel and survives the page buffers being dropped, so
        // without this the new workspace inherits the old one's page number —
        // and the popout, which restores to it on mount, lands mid-document.
        this.visiblePage = 0;
        this.rehearsalMode = false;
        this.blackout = false;
    }

    /** Start single-display presentation rehearsal mode. */
    startRehearsal(): void {
        this._paginatedBeforePresentation = this.paginated;
        this._zoomBeforePresentation = this.zoom;
        this.rehearsalMode = true;
        this.presenting = true;
        this.blackout = false;
        this.paginated = true;
    }

    /** Toggle blanking/blackout of the audience screen during presentation. */
    toggleBlackout(): void {
        this.blackout = !this.blackout;
    }

    /** End presentation whether running via external popout or in rehearsal mode. */
    async endPresentation(): Promise<void> {
        if (this.rehearsalMode) {
            this.rehearsalMode = false;
            this.presenting = false;
            this.blackout = false;
            this.rendererOverride = null;
            this.paginated = this._paginatedBeforePresentation;
            this._restoreZoomAfterPresentation();
            return;
        }
        if (this.presentationMode) {
            await this.togglePresentationMode();
        } else if (this.presenting) {
            this.presenting = false;
            this.blackout = false;
            this.rendererOverride = null;
        }
    }

    /** Enter or leave true presentation mode.
     *
     *  The window work happens in Rust (`commands/present.rs`) — it is an
     *  ordered sequence (move to the target display → size → fullscreen →
     *  always-on-top) whose ordering matters, and only the always-on-top step
     *  keeps the projected slide above the taskbar once focus moves to another
     *  application. Everything here is the *view* half: pagination, the render
     *  scale, and the flag the popout page hides its `<Titlebar>` off.
     *
     *  Rejects when the window transition fails, so callers surface it. */
    async togglePresentationMode(): Promise<void> {
        if (this.presentationMode) {
            const result = await exitPresentation();
            if (result.isErr()) throw new Error(result.error);
            this.presentationMode = false;
            this.presenting = false;
            this.rehearsalMode = false;
            this.blackout = false;
            this.rendererOverride = null;
            this.presentationDisplay = null;
            this.paginated = this._paginatedBeforePresentation;
            this._restoreZoomAfterPresentation();
            return;
        }

        const result = await enterPresentation(settings.presentationDisplay);
        if (result.isErr()) throw new Error(result.error);
        this._paginatedBeforePresentation = this.paginated;
        this._zoomBeforePresentation = this.zoom;
        this._presentationScaleApplied = false;
        this.presentationDisplay = result.value;
        this.presentationMode = true;
        this.presenting = true;
        this.rehearsalMode = false;
        this.blackout = false;
        this.paginated = true;
    }

    /** Raise the render scale so the projector isn't fed an upscaled slide.
     *
     *  Zoom is pixels-per-typst-point, so the page's width in points is
     *  `renderedWidthPx / zoom` and the scale that exactly fills the display is
     *  `displayWidthPx / pageWidthPt`. Called once per presentation, from the
     *  preview pane, as soon as a decoded page gives us a real width — a fresh
     *  popout has none at the moment it enters presentation.
     *
     *  Zoom is a cross-window channel *and* a global backend setting, so the
     *  main window's preview pane also shows larger pages while presenting;
     *  `_zoomBeforePresentation` puts it back on exit. */
    applyPresentationScale(renderedWidthPx: number): void {
        if (!this.presentationMode || this._presentationScaleApplied) return;
        // SVG is resolution-independent, so presentation mode stays sharp at
        // any projector size without re-rasterizing bitmaps.
        if (this.effectiveRenderer === 'svg') {
            this._presentationScaleApplied = true;
            return;
        }
        const display = this.presentationDisplay;
        if (!display || renderedWidthPx <= 0 || this.zoom <= 0) return;

        // One shot per presentation, whatever the outcome: the re-render this
        // triggers feeds a new width back in, and the clamp below means
        // "needed" can stay unreachable — that must not loop.
        this._presentationScaleApplied = true;

        const pageWidthPt = renderedWidthPx / this.zoom;
        const needed = display.width / pageWidthPt;
        // Under ~10% of upscaling is invisible at projector viewing distance
        // and not worth re-rendering every page for.
        if (needed <= this.zoom * 1.1) return;

        const next = Math.min(PRESENTATION_MAX_ZOOM, Math.ceil(needed * 20) / 20);
        if (next <= this.zoom) return;
        this.zoom = next;
        setZoom(next)
            .andThen(() => triggerPreview('explicit'))
            .mapErr((err) => logError('preview: presentation render scale failed:', err));
    }

    private _restoreZoomAfterPresentation(): void {
        const previous = this._zoomBeforePresentation;
        this._zoomBeforePresentation = null;
        this._presentationScaleApplied = false;
        if (previous === null || previous === this.zoom) return;
        this.zoom = previous;
        setZoom(previous)
            .andThen(() => triggerPreview('explicit'))
            .mapErr((err) => logError('preview: restoring zoom after presentation failed:', err));
    }

    togglePaginated(): void {
        if (this.presentationMode) return;
        this.paginated = !this.paginated;
    }

    /** `showHighlight` distinguishes a pure caret move (click / arrow key) from
     *  one that coalesced with a keystroke that also changed the document —
     *  the highlight should only ever appear for the former; typing should
     *  keep scrolling the preview without flashing a highlight on every
     *  character. */
    setCursorPosition(path: string, offset: number, showHighlight: boolean): void {
        // Nothing displays the preview: the pane is toggled off and no popout
        // exists. Skip the jump entirely — beyond the wasted IPC round-trip, a
        // stale `scrollTarget` left in the shared channel would override the
        // "restore last visible page" behavior on the next mount.
        if (!this.paneVisible && !this.poppedOut) return;
        // Stage 2a: a cursor move arrived. Note whether it coalesced with a
        // still-pending debounce timer — rapid typing keeps resetting this, so
        // only the final keystroke in a burst actually runs the jump.
        const coalesced = this._cursorTimer !== null;
        logPreview('cursor:debounce-scheduled', {
            path,
            offset,
            showHighlight,
            coalesced,
            debounceMs: CURSOR_DEBOUNCE,
        });
        if (this._cursorTimer !== null) {
            clearTimeout(this._cursorTimer);
        }
        this._cursorTimer = setTimeout(() => {
            this._cursorTimer = null;
            if (this.poppedOut) {
                logPreview('cursor:forward-to-popout', { path, offset, showHighlight });
                emitEditorCursorPosition({ path, offset, showHighlight }).mapErr((err) =>
                    logError('preview: emit editor:cursor-position failed:', err)
                );
                return;
            }
            this._runCursorJump(path, offset, showHighlight);
        }, CURSOR_DEBOUNCE);
    }

    private _runCursorJump(path: string, offset: number, showHighlight: boolean): void {
        logPreview('cursor:jump-from-cursor:start', { path, offset, showHighlight });
        jumpFromCursor(path, offset)
            .map((position) => {
                if (position) {
                    const { page, x, y } = position;
                    // Stage 2b: the backend mapped this source offset to a
                    // page+coordinate. Setting `scrollTarget` is what triggers
                    // the preview to auto-scroll (Stage 5). A `null` position
                    // means no mapping — the preview stays put, which is why it
                    // "doesn't jump sometimes".
                    logPreview('cursor:scroll-target-set', { page, x, y });
                    this.scrollTarget = { page, x, y };
                    if (showHighlight && position.highlights.length > 0) {
                        this._setHighlight(
                            page,
                            position.highlights,
                            position.page_width,
                            position.page_height,
                        );
                    }
                } else {
                    logPreview('cursor:no-position', { path, offset });
                }
            })
            .mapErr((err) => logError('preview: jumpFromCursor failed:', err));
    }

    /** Show the cursor-sync highlight on `page`, then auto-clear it. */
    private _setHighlight(
        page: number,
        rects: PreviewHighlightRect[],
        pageWidth: number,
        pageHeight: number,
    ): void {
        if (this._highlightTimer !== null) {
            clearTimeout(this._highlightTimer);
        }
        this._highlightNonce += 1;
        this.highlight = { page, rects, pageWidth, pageHeight, nonce: this._highlightNonce };
        this._highlightTimer = setTimeout(() => {
            this._highlightTimer = null;
            this.highlight = null;
        }, HIGHLIGHT_DURATION);
    }

    /** Clear any active highlight and its pending auto-clear timer. */
    private _clearHighlight(): void {
        if (this._highlightTimer !== null) {
            clearTimeout(this._highlightTimer);
            this._highlightTimer = null;
        }
        this.highlight = null;
    }

    async zoomIn(): Promise<void> {
        await this._applyZoom(Math.min(8.0, this.zoom + 0.5));
    }

    async zoomOut(): Promise<void> {
        await this._applyZoom(Math.max(0.5, this.zoom - 0.5));
    }

    private async _applyZoom(scale: number): Promise<void> {
        const previous = this.zoom;
        // Optimistically update the toolbar label immediately so zooming feels
        // instant, reverting only if the IPC fails.
        this.zoom = scale;
        const result = await setZoom(scale);
        if (result.isErr()) {
            this.zoom = previous;
            logError('preview: setZoom failed:', result.error);
            return;
        }
        // SVG pages scale purely in CSS — no need to trigger a backend re-render.
        if (this.effectiveRenderer === 'svg') return;
        triggerPreview('zoom').mapErr((err) =>
            logError('preview: triggerPreview after zoom failed:', err)
        );
    }

    async triggerRefresh(): Promise<void> {
        triggerPreview('explicit').mapErr((err) =>
            logError('preview: triggerRefresh failed:', err)
        );
    }
}

export const preview = new PreviewStore();
