<script lang="ts">
  import { onDestroy, untrack } from "svelte";
  import { HugeiconsIcon } from "@hugeicons/svelte";
  import { ZoomInAreaIcon, ZoomOutAreaIcon, Download01Icon, Refresh01Icon, PresentationBarChart01Icon, Cancel01Icon, ArrowLeft01Icon, ArrowRight01Icon, ArrowDown01Icon, Tick02Icon, BookOpen01Icon, ScrollVerticalIcon } from "@hugeicons/core-free-icons";
  import ExportDialog from "./export-dialog.svelte";
  import PresentationStage from "#lib/components/presentation/presentation-stage.svelte";

  import { preview } from "#lib/stores/preview.svelte.ts";
  import { settings } from "#lib/stores/settings.svelte.ts";
  import { workspace } from "#lib/stores/workspace.svelte.ts";
  import { Button } from "#lib/components/ui/button/index.ts";
  import * as DropdownMenu from "#lib/components/ui/dropdown-menu/index.ts";
  import * as Tooltip from "#lib/components/ui/tooltip/index.ts";
  import { displayLabel, previewController } from "./preview-controller.svelte";
  import { buildPreviewUrl } from "#lib/preview-url.ts";

  type Props = { onPresentationMode?: () => void };
  let { onPresentationMode }: Props = $props();

  // Per-webview singleton: state (decoded pages, visiblePage, watchdog) survives
  // unmount/remount cycles such as popping the preview out into its own window.
  // We only attach DOM-bound callbacks for this mount and detach them on destroy.
  const ctrl = previewController;
  ctrl.setOnPresentationMode(() => onPresentationMode?.());
  onDestroy(() => ctrl.detachFromMount());

  // `presentationMode` is window-local (it drives the black full-bleed layout,
  // which the main window must not adopt). `presenting` is the cross-window
  // mirror, so the pane's button can end a presentation running in the popout.
  const presenting = $derived(preview.presentationMode || preview.presenting);

  $effect(() => ctrl.syncPagesEffect());
  $effect(() => ctrl.scrollTargetEffect());
  $effect(() => ctrl.pageCounterEffect());
  $effect(() => ctrl.clampVisiblePageEffect());
  $effect(() => ctrl.pointerAutoHideEffect());

  // Match the render scale to the projector once a decoded page tells us how
  // wide the current render actually is. A freshly opened popout enters
  // presentation before any page has decoded, so this can't happen at the
  // moment of entering — it waits for the first real width. `applyPresentationScale`
  // is one-shot per presentation, so the re-render it triggers can't re-arm it.
  $effect(() => {
    if (!preview.presentationMode) return;
    const width = ctrl.dimsFor(preview.pages[ctrl.visiblePage])?.w;
    if (width) untrack(() => preview.applyPresentationScale(width));
  });

  // Switching between paginated and scroll view swaps the {#if} branch below,
  // which replaces the scroll container with a fresh one at scrollTop=0. Owe
  // it a restore to `visiblePage` — exactly like a remount — or the page
  // counter would seed from the new container and stamp page 0 over the
  // shared value. Watches the store (not the toolbar button) so a toggle made
  // in the other window arms the restore here too. Must be `$effect.pre`: it
  // has to set `restorePending` before the DOM swap re-runs pageCounterEffect,
  // whose seed recompute would otherwise still see it unset.
  let prevPaginated = preview.paginated;
  $effect.pre(() => {
    const paginated = preview.paginated;
    if (paginated !== prevPaginated) {
      prevPaginated = paginated;
      ctrl.restorePending = true;
    }
  });

  // After remount (e.g. user popped the preview out and back in), the scroll
  // container is a fresh DOM element with scrollTop=0. Snap it to whichever
  // page was visible last so the pane lands where the user left it.
  //
  // Runs only while `ctrl.restorePending` (which also suppresses the scroll-
  // driven page counter, so `visiblePage` can't be clobbered back to 0 by the
  // fresh container before the restore reads it). While pending we DO track
  // `visiblePage` and the page buffers: in a freshly opened popout the true
  // page can arrive asynchronously over the cross-window channel, and the
  // target page's DOM node only exists once `preview.pages` has grown past it
  // — each of those changes retries the restore. Once the restore lands,
  // `restorePending` flips false and the early return keeps scroll-driven
  // `visiblePage` updates from re-snapping the container under the user.
  $effect(() => {
    if (!ctrl.restorePending) return;
    const idx = preview.visiblePage;
    // The layout above the target is final once every page up to it has
    // committed; before that `offsetTop` measures still-loading images and the
    // snap lands short. Reading those slots (and `visiblePage`) retries the
    // restore as decodes land and as a late cross-window snapshot arrives.
    //
    // Once decoding is windowed, distant pages never commit and that condition
    // can't be met — but skeletons then reserve the same box their image would,
    // so `pageMetricsKnown` makes `offsetTop` just as measurable.
    const settled =
      preview.paginated ||
      (ctrl.scrollEl !== null &&
        preview.pages.length > idx &&
        ctrl.committedPages.length > idx &&
        (ctrl.committedPages.slice(0, idx + 1).every((fp) => fp !== null) ||
          ctrl.pageMetricsKnown));
    if (settled) {
      untrack(() => ctrl.restoreScrollToVisiblePage());
    }
  });
</script>

<svelte:window onkeydown={(e) => ctrl.handleKeydown(e)} />

<!-- What to say when there are no pages to show. The failed-compile case only
     reaches here when no earlier compile ever succeeded — otherwise the
     backend keeps the last good render up and there are pages. -->
{#snippet emptyStateText()}
  {#if !workspace.mainFile}
    Select a main `.typ` file in the explorer to render a preview.
  {:else if preview.isCompiling}
    Compiling…
  {:else if preview.staleRender}
    Compile failed — see Diagnostics.
  {:else}
    Loading preview…
  {/if}
{/snippet}

<!-- Transient cursor-sync highlight over a page. Rectangles are positioned as a
     fraction of the page so they track the image at any zoom / fit scale. The
     {#key} restarts the fade when the same page is re-highlighted. -->
{#snippet highlightOverlay(pageIndex: number)}
  {#if preview.highlight && preview.highlight.page === pageIndex}
    {const hl = $derived(preview.highlight)}
    {#key hl.nonce}
      <div class="pointer-events-none absolute inset-0 z-10">
        {#each hl.rects as r, i (i)}
          <div
            class="cursor-sync-highlight absolute"
            style="left:{(r.x / hl.pageWidth) * 100}%; top:{(r.y / hl.pageHeight) * 100}%; width:{(r.width / hl.pageWidth) * 100}%; height:{(r.height / hl.pageHeight) * 100}%;"
          ></div>
        {/each}
      </div>
    {/key}
  {/if}
{/snippet}

<div class="flex h-full flex-col bg-background text-foreground">
  <h2 class="sr-only">Preview pages</h2>
  <p class="sr-only">These are rendered page images. Read and edit the document text in the source editor.</p>
  <!-- ── Toolbar ─────────────────────────────────────────────────────────── -->
  {#if !preview.presentationMode}
  <div
    bind:clientWidth={ctrl.toolbarWidth}
    class={ctrl.isNarrow
      ? "preview-toolbar flex flex-col shrink-0 border-b border-border/60 bg-background/85 px-2 py-1 backdrop-blur-md"
      : "preview-toolbar flex h-[2.375rem] shrink-0 items-center gap-1 border-b border-border/60 bg-background/85 px-2.5 backdrop-blur-md"}
  >
    <!-- Zoom controls -->
    <div class={ctrl.isNarrow ? "flex items-center gap-0.5 w-full" : "inline-flex items-center gap-0.5 rounded-md bg-muted/50 p-0.5 ring-1 ring-border/50"}>
      <Tooltip.Root>
        <Tooltip.Trigger>
          {#snippet child({ props })}
            <Button
              aria-label="Zoom out"
              {...props}
              variant="ghost"
              size="icon-sm"
              class="size-6 rounded"
              onclick={() => ctrl.zoomOut()}
              disabled={preview.zoom <= 0.5}
            >
              <HugeiconsIcon icon={ZoomOutAreaIcon} class="size-3.5" />
            </Button>
          {/snippet}
        </Tooltip.Trigger>
        <Tooltip.Content>Zoom out</Tooltip.Content>
      </Tooltip.Root>

      <span class="w-11 text-center text-[0.6875rem] font-medium text-muted-foreground tabular-nums">
        {ctrl.zoomLabel}
      </span>

      <Tooltip.Root>
        <Tooltip.Trigger>
          {#snippet child({ props })}
            <Button
              aria-label="Zoom in"
              {...props}
              variant="ghost"
              size="icon-sm"
              class="size-6 rounded"
              onclick={() => ctrl.zoomIn()}
              disabled={preview.zoom >= 8.0}
            >
              <HugeiconsIcon icon={ZoomInAreaIcon} class="size-3.5" />
            </Button>
          {/snippet}
        </Tooltip.Trigger>
        <Tooltip.Content>Zoom in</Tooltip.Content>
      </Tooltip.Root>
    </div>

    {#if !ctrl.isNarrow}
      <div class="flex-1"></div>
    {/if}

    <!-- Status + actions -->
    <div class={ctrl.isNarrow ? "flex items-center gap-0.5 w-full" : "flex items-center gap-0.5"}>
      {#if preview.isCompiling}
        <span class="mr-1.5 inline-flex items-center gap-1.5 rounded-full bg-muted/60 px-2 py-0.5 text-[0.6875rem] font-medium text-muted-foreground">
          <span class="size-1.5 rounded-full bg-primary motion-safe:animate-pulse" aria-hidden="true"></span>
          Compiling
        </span>
      {:else if preview.staleRender && preview.totalPages > 0}
        <!-- A failed compile leaves the previous render up rather than blanking
             the pane, so say that the pages are behind the source. -->
        <Tooltip.Root>
          <Tooltip.Trigger>
            {#snippet child({ props })}
              <span
                {...props}
                class="mr-1.5 inline-flex items-center gap-1.5 rounded-full bg-destructive/10 px-2 py-0.5 text-[0.6875rem] font-medium text-destructive"
              >
                <span class="size-1.5 rounded-full bg-destructive" aria-hidden="true"></span>
                Stale
              </span>
            {/snippet}
          </Tooltip.Trigger>
          <Tooltip.Content>
            Compile failed — showing the last successful render
          </Tooltip.Content>
        </Tooltip.Root>
      {/if}

      {#if preview.paginated && preview.totalPages > 0}
        <Tooltip.Root>
          <Tooltip.Trigger>
            {#snippet child({ props })}
              <Button
                aria-label="Previous page"
                {...props}
                variant="ghost"
                size="icon-sm"
                onclick={() => ctrl.prevPage()}
                disabled={ctrl.visiblePage <= 0}
              >
                <HugeiconsIcon icon={ArrowLeft01Icon} class="size-3.5" />
              </Button>
            {/snippet}
          </Tooltip.Trigger>
          <Tooltip.Content>Previous page</Tooltip.Content>
        </Tooltip.Root>
      {/if}

      {#if preview.totalPages > 0}
        <span class="rounded-md bg-muted/45 px-2 py-0.5 text-[0.6875rem] font-medium text-muted-foreground tabular-nums">
          {ctrl.visiblePage + 1} / {preview.totalPages}
        </span>
      {/if}

      {#if preview.paginated && preview.totalPages > 0}
        <Tooltip.Root>
          <Tooltip.Trigger>
            {#snippet child({ props })}
              <Button
                aria-label="Next page"
                {...props}
                variant="ghost"
                size="icon-sm"
                onclick={() => ctrl.nextPage()}
                disabled={ctrl.visiblePage >= preview.totalPages - 1}
              >
                <HugeiconsIcon icon={ArrowRight01Icon} class="size-3.5" />
              </Button>
            {/snippet}
          </Tooltip.Trigger>
          <Tooltip.Content>Next page</Tooltip.Content>
        </Tooltip.Root>
      {/if}

      <Tooltip.Root>
        <Tooltip.Trigger>
          {#snippet child({ props })}
            <Button
              {...props}
              variant="ghost"
              size="sm"
              class="h-6 px-1.5 font-mono text-[0.625rem] uppercase text-muted-foreground"
              disabled={preview.rendererOverride !== null}
              aria-label="Switch preview renderer (currently {preview.effectiveRenderer.toUpperCase()})"
              onclick={() => ctrl.toggleRenderer()}
            >
              {preview.effectiveRenderer}
            </Button>
          {/snippet}
        </Tooltip.Trigger>
        <Tooltip.Content>
          {#if preview.rendererOverride}
            Renderer locked to {preview.effectiveRenderer.toUpperCase()} by active presentation extension
          {:else}
            Renderer: {preview.effectiveRenderer.toUpperCase()} — click to toggle PNG / SVG
          {/if}
        </Tooltip.Content>
      </Tooltip.Root>

      <Tooltip.Root>
        <Tooltip.Trigger>
          {#snippet child({ props })}
            <Button
              {...props}
              variant="ghost"
              size="icon-sm"
              aria-label={preview.paginated ? "Switch to scroll view" : "Switch to paginated view"}
              aria-pressed={preview.paginated}
              onclick={() => ctrl.togglePaginated()}
              disabled={preview.totalPages === 0}
            >
              <HugeiconsIcon icon={ScrollVerticalIcon} altIcon={BookOpen01Icon} showAlt={preview.paginated} class="size-3.5" />
            </Button>
          {/snippet}
        </Tooltip.Trigger>
        <Tooltip.Content>{preview.paginated ? "Switch to scroll view" : "Switch to paginated view"}</Tooltip.Content>
      </Tooltip.Root>

      <Tooltip.Root>
        <Tooltip.Trigger>
          {#snippet child({ props })}
            <Button
              aria-label="Export document"
              {...props}
              variant="ghost"
              size="icon-sm"
              onclick={() => ctrl.openExport()}
              disabled={preview.totalPages === 0}
            >
              <HugeiconsIcon icon={Download01Icon} class="size-3.5" />
            </Button>
          {/snippet}
        </Tooltip.Trigger>
        <Tooltip.Content>Export document</Tooltip.Content>
      </Tooltip.Root>

      <Tooltip.Root>
        <Tooltip.Trigger>
          {#snippet child({ props })}
            <Button
              aria-label="Refresh preview"
              {...props}
              variant="ghost"
              size="icon-sm"
              onclick={() => ctrl.refresh()}
            >
              <HugeiconsIcon icon={Refresh01Icon} class="size-3.5" />
            </Button>
          {/snippet}
        </Tooltip.Trigger>
        <Tooltip.Content>Refresh preview</Tooltip.Content>
      </Tooltip.Root>

      <!-- Split control: the button presents on the remembered (or
           auto-picked) display, the caret chooses which one. -->
      <div class="flex items-center">
        <Tooltip.Root>
          <Tooltip.Trigger>
            {#snippet child({ props })}
              <Button
                {...props}
                variant="ghost"
                size="icon-sm"
                aria-label={presenting ? "Exit presentation mode" : "Present full-screen"}
                onclick={() => ctrl.togglePresentation()}
                disabled={preview.totalPages === 0 && !presenting}
              >
                <HugeiconsIcon icon={PresentationBarChart01Icon} altIcon={Cancel01Icon} showAlt={presenting} class="size-3.5" />
              </Button>
            {/snippet}
          </Tooltip.Trigger>
          <Tooltip.Content>
            {presenting ? "Exit presentation mode" : "Present full-screen"}
          </Tooltip.Content>
        </Tooltip.Root>

        {#if !presenting}
          <DropdownMenu.Root onOpenChange={(open) => open && ctrl.refreshDisplays()}>
            <DropdownMenu.Trigger>
              {#snippet child({ props })}
                <Button
                  {...props}
                  variant="ghost"
                  size="icon-sm"
                  class="w-4"
                  aria-label="Choose the display to present on"
                >
                  <HugeiconsIcon icon={ArrowDown01Icon} class="size-3" />
                </Button>
              {/snippet}
            </DropdownMenu.Trigger>
            <DropdownMenu.Content align="end" class="w-64">
              <DropdownMenu.Group>
                <DropdownMenu.GroupHeading>Present on</DropdownMenu.GroupHeading>
                <DropdownMenu.Item onSelect={() => ctrl.chooseDisplay(null)}>
                  <span class="flex-1">Automatic</span>
                  {#if settings.presentationDisplay === null}
                    <HugeiconsIcon icon={Tick02Icon} class="size-3.5" />
                  {/if}
                </DropdownMenu.Item>
                <DropdownMenu.Separator />
                <!-- Keyed by index: OS monitor names are not guaranteed unique across identical displays. -->
                {#each ctrl.displays as display, i (i)}
                  <DropdownMenu.Item onSelect={() => ctrl.chooseDisplay(display.id)}>
                    <span class="flex-1 truncate">
                      {displayLabel(display)}
                      {#if display.isMainWindow}
                        <span class="text-muted-foreground">· editor</span>
                      {/if}
                    </span>
                    {#if settings.presentationDisplay === display.id}
                      <HugeiconsIcon icon={Tick02Icon} class="size-3.5" />
                    {/if}
                  </DropdownMenu.Item>
                {:else}
                  <DropdownMenu.Item disabled>No displays detected</DropdownMenu.Item>
                {/each}
              </DropdownMenu.Group>
            </DropdownMenu.Content>
          </DropdownMenu.Root>
        {/if}
      </div>
    </div>
  </div>
  {/if}

  <!-- ── Page list ──────────────────────────────────────────────────────── -->
  {#if preview.presentationMode}
    <PresentationStage
      pageIndex={ctrl.visiblePage}
      fingerprint={ctrl.committedPages[ctrl.visiblePage] ?? preview.pages[ctrl.visiblePage] ?? null}
      pointerHidden={ctrl.pointerHidden}
      onPointerActivity={() => ctrl.notePointerActivity()}
      onLoaded={(p, fp) => ctrl.notifyImageLoaded(p, fp)}
      onError={(p, fp) => ctrl.notifyImageError(p, fp)}
    />
  {:else if preview.paginated}
    <div class="flex flex-1 flex-col items-center overflow-auto bg-muted/35 dark:bg-muted/15 px-4 py-5 preview-scroll">
      {#if preview.totalPages === 0}
        <div class="m-auto select-none text-xs text-muted-foreground">
          {@render emptyStateText()}
        </div>
      {:else}
        <div
          id="preview-page-{ctrl.visiblePage}"
          class="relative max-w-full shrink-0 overflow-hidden rounded-[3px] shadow-[0_2px_12px_-2px_rgb(0_0_0/0.14),0_0_0_1px_rgb(0_0_0/0.06)] dark:shadow-[0_4px_18px_-2px_rgb(0_0_0/0.45),0_0_0_1px_rgb(255_255_255/0.08)]"
        >
          {#if ctrl.committedPages[ctrl.visiblePage]}
            {const fp = $derived(ctrl.committedPages[ctrl.visiblePage]!)}
            {const dims = $derived(ctrl.displayDims(fp))}
            <button
              type="button"
              class="block h-auto rounded-none border-0 bg-transparent p-0 outline-none focus-visible:ring-2 focus-visible:ring-ring/30"
              onclick={(e) => ctrl.handlePageClick(e, ctrl.visiblePage)}
            >
              <img
                src={buildPreviewUrl(fp, preview.effectiveRenderer)}
                alt="Page {ctrl.visiblePage + 1}"
                width={dims?.w}
                height={dims?.h}
                style={preview.effectiveRenderer === "svg" && dims ? `width:${dims.w}px;` : undefined}
                draggable="false"
                class="block h-auto max-w-full"
                onload={() => ctrl.notifyImageLoaded(ctrl.visiblePage, fp)}
                onerror={() => ctrl.notifyImageError(ctrl.visiblePage, fp)}
              />
            </button>
          {:else}
            {const sk = $derived(ctrl.skeletonDims(ctrl.visiblePage))}
            <div
              class="block h-auto max-w-full animate-pulse bg-muted"
              style="width:{sk.w}px; aspect-ratio:{sk.w} / {sk.h};"
            ></div>
          {/if}
          {@render highlightOverlay(ctrl.visiblePage)}
        </div>
      {/if}
    </div>
  {:else}
    <!-- A wheel event can only come from the user (programmatic scrollTo
         doesn't fire it) — treat it as taking control, so a still-pending
         mount restore can't later yank the view away. -->
    <div
      bind:this={ctrl.scrollEl}
      onwheel={() => (ctrl.restorePending = false)}
      class="flex flex-1 flex-col items-center gap-5 overflow-y-auto bg-muted/35 dark:bg-muted/15 px-4 py-5 preview-scroll"
    >
      {#if preview.totalPages === 0}
        <div
          class="flex h-full select-none items-center justify-center text-xs text-muted-foreground"
        >
          {@render emptyStateText()}
        </div>
      {:else}
        <!-- Keyed by index, not by page key: keys repeat when two pages render
             identically, and reusing the tile in place is what we want anyway
             when a page is inserted mid-document. -->
        {#each preview.pages as _, i (i)}
          <!-- `max-w-full` clamps the page box to the pane. The <img> shrinks
               itself (a replaced element's percentage max-width collapses its
               min-content), but a skeleton's fixed px width does not, so
               without this the wrapper takes the skeleton's full natural width
               and the pane gains a horizontal scrollbar. Resolved against the
               flex container's definite width, so it bites for both. -->
          <div
            id="preview-page-{i}"
            class="relative max-w-full shrink-0 overflow-hidden rounded-[3px] shadow-[0_2px_12px_-2px_rgb(0_0_0/0.14),0_0_0_1px_rgb(0_0_0/0.06)] dark:shadow-[0_4px_18px_-2px_rgb(0_0_0/0.45),0_0_0_1px_rgb(255_255_255/0.08)]"
          >
            {#if ctrl.committedPages[i]}
              {const fp = $derived(ctrl.committedPages[i]!)}
              {const dims = $derived(ctrl.displayDims(fp))}
              <button
                type="button"
                class="block h-auto rounded-none border-0 bg-transparent p-0 outline-none focus-visible:ring-2 focus-visible:ring-ring/30"
                onclick={(e) => ctrl.handlePageClick(e, i)}
              >
                <img
                  src={buildPreviewUrl(fp, preview.effectiveRenderer)}
                  alt="Page {i + 1}"
                  width={dims?.w}
                  height={dims?.h}
                  style={preview.effectiveRenderer === "svg" && dims ? `width:${dims.w}px;` : undefined}
                  draggable="false"
                  loading="lazy"
                  decoding="async"
                  class="block h-auto max-w-full"
                  onload={() => ctrl.notifyImageLoaded(i, fp)}
                  onerror={() => ctrl.notifyImageError(i, fp)}
                />
              </button>
            {:else}
              <!-- Placeholder while the page renders or sits outside the decode
                   window. Laid out exactly like the image above so swapping
                   between the two never changes the page's height, which is
                   what keeps the scroll position stable as pages are decoded
                   and released around the viewport. -->
              {const sk = $derived(ctrl.skeletonDims(i))}
              <div
                class="block h-auto max-w-full animate-pulse bg-muted"
                style="width:{sk.w}px; aspect-ratio:{sk.w} / {sk.h};"
              ></div>
            {/if}
            {@render highlightOverlay(i)}
          </div>
        {/each}
      {/if}
    </div>
  {/if}
</div>

<ExportDialog bind:open={ctrl.exportOpen} totalPages={preview.totalPages} />

<style>
  /* Highlighter-style tint over the rendered text the caret maps to. `multiply`
     lets the page's text/background show through, and the animation fades the
     mark out (duration kept in sync with HIGHLIGHT_DURATION in the store). */
  .cursor-sync-highlight {
    background: rgba(255, 213, 0, 0.45);
    mix-blend-mode: multiply;
    border-radius: 1px;
    animation: cursor-sync-fade 1.6s ease-out forwards;
  }

  @keyframes cursor-sync-fade {
    0% {
      opacity: 0;
    }
    12% {
      opacity: 1;
    }
    70% {
      opacity: 1;
    }
    100% {
      opacity: 0;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .cursor-sync-highlight {
      animation-duration: 1.6s;
      animation-timing-function: step-end;
    }
  }
</style>
