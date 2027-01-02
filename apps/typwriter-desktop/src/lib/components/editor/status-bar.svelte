<script lang="ts">
  // Document statistics along the bottom of the editor pane: words, characters
  // and pages, switching to the selection's counts whenever something is
  // selected. Absent from the app until now, and the first thing a writer looks
  // for in a typesetting tool.

  import { editor } from "#lib/stores/editor.svelte.ts";
  import { preview } from "#lib/stores/preview.svelte.ts";
  import { documentStats, selectionStats, EMPTY_STATS } from "#lib/doc-stats.ts";
  import { extractOutline, activeOutlineIndex, outlineBreadcrumb } from "#lib/outline.ts";

  /** Counting walks the whole syntax tree, so it is debounced off the typing
   *  hot path. Long enough to skip mid-word churn, short enough that the number
   *  has settled by the time the eye reaches it. */
  const RECOUNT_DELAY = 400;

  const tab = $derived(editor.activeTab);
  const isTypst = $derived(
    !!tab && tab.viewMode === "text" && !tab.isLoading && tab.relPath.endsWith(".typ"),
  );

  let settled = $state("");
  let timer: ReturnType<typeof setTimeout> | null = null;
  let lastTabId: string | null = null;

  $effect(() => {
    const id = tab?.id ?? null;
    const content = isTypst ? (tab?.content ?? "") : "";

    // Switching files re-counts at once: waiting to show a *different* file's
    // numbers reads as lag, where waiting mid-typing does not.
    if (id !== lastTabId) {
      lastTabId = id;
      if (timer) clearTimeout(timer);
      timer = null;
      settled = content;
      return;
    }

    if (timer) clearTimeout(timer);
    timer = setTimeout(() => {
      settled = content;
      timer = null;
    }, RECOUNT_DELAY);

    return () => {
      if (timer) clearTimeout(timer);
      timer = null;
    };
  });

  const selection = $derived(editor.selection);
  const hasSelection = $derived(selection.to > selection.from);

  const stats = $derived(
    !isTypst
      ? EMPTY_STATS
      : hasSelection
        ? selectionStats(settled, selection.from, selection.to)
        : documentStats(settled),
  );

  // Extract the heading outline only when `settled` changes, NOT on every
  // cursor movement — keeping `selection.to` in a separate `$derived` avoids a
  // full-document Lezer parse on every keystroke and arrow key.
  const outlineItems = $derived(isTypst ? extractOutline(settled) : []);

  // Where the caret is, so the writer can see which section they are editing
  // without opening the outline panel.
  const breadcrumb = $derived.by(() => {
    if (!isTypst || outlineItems.length === 0) return "";
    const chain = outlineBreadcrumb(
      outlineItems,
      activeOutlineIndex(outlineItems, selection.to),
    );
    return chain.map((item) => item.title).join(" › ");
  });

  const nf = new Intl.NumberFormat();
</script>

{#if isTypst}
  <div
    class="flex shrink-0 items-center gap-2.5 border-t border-border/55 bg-background/90 px-3.5 py-1.5 text-[0.6875rem]
           text-muted-foreground tabular-nums select-none"
  >
    {#if breadcrumb}
      <span class="min-w-0 truncate text-muted-foreground/85" title={breadcrumb}>{breadcrumb}</span>
    {/if}

    <span class="ml-auto shrink-0">
      {#if hasSelection}
        <span class="font-medium text-foreground/85">{nf.format(stats.words)}</span> selected
      {:else}
        <span class="font-medium text-foreground/85">{nf.format(stats.words)}</span>
        {stats.words === 1 ? "word" : "words"}
      {/if}
    </span>

    <span class="text-border" aria-hidden="true">·</span>
    <span class="shrink-0">{nf.format(stats.characters)} chars</span>

    {#if !hasSelection && stats.readingMinutes > 0}
      <span class="text-border" aria-hidden="true">·</span>
      <span class="shrink-0" title="At about 220 words per minute">
        ~{stats.readingMinutes} min read
      </span>
    {/if}

    {#if preview.totalPages > 0}
      <span class="text-border" aria-hidden="true">·</span>
      <span class="shrink-0">
        {nf.format(preview.totalPages)}
        {preview.totalPages === 1 ? "page" : "pages"}
      </span>
    {/if}
  </div>
{/if}
