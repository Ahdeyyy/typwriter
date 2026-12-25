<script lang="ts">
  import { SvelteSet } from "svelte/reactivity";
  import type { PageMeta } from "#lib/ipc/types.ts";
  import Page from "./page.svelte";

  let {
    pages,
    bucket,
    scroller = null,
    onVisible,
  }: {
    pages: PageMeta[];
    bucket: number;
    scroller?: HTMLElement | null;
    onVisible: (index: number) => void;
  } = $props();

  // Two shared observers for the whole document (instead of 2N per-page
  // observers). Keeping `near` true within ±2 screens and unloading pages
  // farther away bounds decoded PNG texture memory and avoids offscreen decode
  // storms on recompile or zoom while keeping scrolling instant via HTTP cache.
  const nearPages = new SvelteSet<number>();
  // Internal DOM registry for IntersectionObservers — never read reactively.
  // eslint-disable-next-line svelte/prefer-svelte-reactivity
  const elements = new Map<number, HTMLElement>();
  let loadObserver: IntersectionObserver | null = null;
  let centerObserver: IntersectionObserver | null = null;

  $effect(() => {
    const root = scroller;
    const load = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          const idx = Number((entry.target as HTMLElement).dataset.pageIndex);
          if (Number.isNaN(idx)) continue;
          if (entry.isIntersecting) nearPages.add(idx);
          else nearPages.delete(idx);
        }
      },
      { root, rootMargin: "200% 0%" },
    );
    const center = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          if (!entry.isIntersecting) continue;
          const idx = Number((entry.target as HTMLElement).dataset.pageIndex);
          if (!Number.isNaN(idx)) onVisible(idx);
        }
      },
      { root, threshold: 0.5 },
    );
    loadObserver = load;
    centerObserver = center;
    for (const el of elements.values()) {
      load.observe(el);
      center.observe(el);
    }
    return () => {
      load.disconnect();
      center.disconnect();
      if (loadObserver === load) loadObserver = null;
      if (centerObserver === center) centerObserver = null;
    };
  });

  function registerPage(index: number, el: HTMLElement) {
    elements.set(index, el);
    loadObserver?.observe(el);
    centerObserver?.observe(el);
    return () => {
      elements.delete(index);
      loadObserver?.unobserve(el);
      centerObserver?.unobserve(el);
      nearPages.delete(index);
    };
  }
</script>

<div class="flex flex-col items-center gap-3 p-3">
  <!-- Keyed by position, not fingerprint: a recompiled page keeps its element
       and swaps its render in place (see page.svelte) instead of remounting
       blank. -->
  {#each pages as meta, i (i)}
    <Page {meta} {bucket} index={i} near={nearPages.has(i)} {registerPage} />
  {/each}
</div>
