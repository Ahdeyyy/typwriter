<script lang="ts">
  import { untrack } from "svelte";
  import type { PageMeta } from "#lib/ipc/types.ts";
  import { previewUrl } from "#lib/preview-url.ts";
  import { compileStore } from "#lib/stores/compile.svelte.ts";

  let {
    meta,
    bucket,
    index,
    near,
    registerPage,
  }: {
    meta: PageMeta;
    bucket: number;
    index: number;
    near: boolean;
    registerPage: (index: number, el: HTMLElement) => () => void;
  } = $props();

  let host = $state<HTMLElement | null>(null);

  $effect(() => {
    const el = host;
    if (!el) return;
    return registerPage(index, el);
  });

  const src = $derived(previewUrl(meta.fingerprint, bucket));

  // A recompile or a zoom change gives the page a new URL. Swapping it straight
  // into the <img> blanks the page until the new render decodes, which flashes
  // every page on every save. Keep the old render up and swap once the new one
  // is ready to paint. Pages far outside the viewport unload their <img> to
  // release decoded bitmap memory and avoid offscreen decode storms.
  let shown = $state<string | null>(null);
  $effect(() => {
    if (!near) {
      shown = null;
      return;
    }
    const next = src;
    const prev = untrack(() => shown);
    if (prev === null || prev === next) {
      shown = next;
      return;
    }
    let current = true;
    const img = new Image();
    img.src = next;
    // A failed decode still swaps, so the <img> reports the error itself.
    img.decode().catch(() => {}).finally(() => {
      if (current) shown = next;
    });
    return () => {
      current = false;
    };
  });
</script>

<div
  bind:this={host}
  data-page-index={index}
  class="w-full max-w-[820px] bg-white shadow-md"
  style:aspect-ratio={`${meta.widthPt} / ${meta.heightPt}`}
>
  {#if shown}
    <img
      src={shown}
      alt={`Page ${index + 1}`}
      class="block h-full w-full select-none"
      loading="lazy"
      decoding="async"
      draggable="false"
      style="-webkit-touch-callout: none;"
      onerror={() => {
        // Rare 404 from a fingerprint/regeneration race → one refresh.
        if (compileStore.stale) void compileStore.run();
      }}
    />
  {/if}
</div>
