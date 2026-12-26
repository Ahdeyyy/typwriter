<!--
  vcs/diff-viewer.svelte

  Wraps `@pierre/diffs`'s `FileDiff` class — the vanilla-JS primitive. We
  instantiate one per file and feed it before/after contents from the
  backend. Shiki theming is sourced from a fixed pair so the diff reads
  cleanly in both light and dark modes.

  Heavy: the first render pulls in Shiki + a WASM tokenizer. For workspaces
  with many touched files we render lazily — only the expanded file mounts
  its FileDiff instance.
-->
<script lang="ts">
  import type { Attachment } from "svelte/attachments";
  import { FileDiff } from "@pierre/diffs";
  // Note: @pierre/diffs ships a `<diffs-container>` custom element whose
  // shadow root owns the core layout stylesheet. We don't need to import
  // the registration module ourselves — `FileDiff.js` already pulls it in
  // transitively (its export map blocks the deep import anyway). All we
  // have to do is create the element and pass it as `fileContainer`; the
  // constructor takes care of the shadow + adopted stylesheet.
  import type { FileDiff as FileDiffEntry } from "#lib/types.ts";

  let {
    entry,
    layout = "split",
  }: {
    entry: FileDiffEntry;
    layout?: "split" | "unified";
  } = $props();

  // Mount and tear down the `<diffs-container>` + `FileDiff` instance via a
  // Svelte attachment. Keying the attachment factory on `layout` guarantees a
  // full instance rebuild when toggling split ↔ unified (because `setOptions`
  // doesn't reliably tear down the previous layout's DOM), while content edits
  // re-render into the existing instance via the inner `$effect`.
  function diffHost(currentLayout: "split" | "unified"): Attachment<HTMLDivElement> {
    return (host) => {
      const container = document.createElement("diffs-container");
      container.style.display = "block";
      host.appendChild(container);

      const instance = new FileDiff({
        diffStyle: currentLayout,
        // Dual theme: pierre/diffs picks the active one based on the host
        // color-scheme media query. .typ has no Shiki grammar bundled, so the
        // renderer falls back to plain text — exactly what we want for a
        // content diff without breaking the layout.
        theme: { light: "github-light", dark: "github-dark" },
        disableFileHeader: true,
        // Long lines wrap instead of producing a horizontal scrollbar.
        overflow: "wrap",
      });

      $effect(() => {
        instance.render({
          oldFile: {
            name: entry.path,
            contents: entry.before ?? "",
          },
          newFile: {
            name: entry.path,
            contents: entry.after ?? "",
          },
          fileContainer: container,
        });
      });

      return () => {
        try {
          instance.cleanUp();
        } catch {
          // cleanUp() can throw if no render ever happened — ignore.
        }
        container.remove();
      };
    };
  }
</script>

{#if entry.binary}
  <div class="text-muted-foreground rounded border border-dashed p-3 text-xs">
    Binary file — diff not displayed
    ({entry.before_bytes.toLocaleString()} → {entry.after_bytes.toLocaleString()} bytes)
  </div>
{:else}
  <div class="pierre-diff-host" {@attach diffHost(layout)}></div>
{/if}

<style>
  .pierre-diff-host {
    /* @pierre/diffs renders its own <pre> + theme styles; we just give it a
       scrollable host. font-feature-settings forwarded for ligatures-off look
       in line numbers. */
    font-size: 0.75rem;
    overflow: auto;
    border: 1px solid var(--border, #2b2b2b);
    border-radius: 4px;
    background: var(--background);
  }
</style>
