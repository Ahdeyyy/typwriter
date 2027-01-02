<script lang="ts">
  import { onDestroy } from "svelte";
  import { HugeiconsIcon } from "@hugeicons/svelte";
  import { FileCodeIcon } from "@hugeicons/core-free-icons";
  import TabBar from "#lib/components/editor/tab-bar.svelte";
  import TextEditorTab from "#lib/components/editor/text-editor-tab.svelte";
  import FileInfoTab from "#lib/components/editor/file-info-tab.svelte";
  import SearchPanel from "#lib/components/editor/search-panel.svelte";
  import TypstToolbar from "#lib/components/editor/typst-toolbar.svelte";
  import StatusBar from "#lib/components/editor/status-bar.svelte";
  import SymbolPicker from "#lib/components/editor/symbol-picker.svelte";
  import PackageBrowser from "#lib/components/editor/package-browser.svelte";
  import { editor } from "#lib/stores/editor.svelte.ts";
  import { logError } from "#lib/logger.ts";

  const isLoadedTextTab = $derived(
    editor.activeTab !== null &&
    !editor.activeTab.isLoading &&
    editor.activeTab.viewMode === "text",
  );

  const isTypstActive = $derived(
    isLoadedTextTab && (editor.activeTab?.relPath.endsWith(".typ") ?? false),
  );

  // Navigating to another page (Settings, Home, …) unmounts the workspace and
  // with it this editor — destroying the CodeMirror views. Flush here so any
  // unsaved edits hit disk before that happens. flushAllTabs reads each tab's
  // buffer from the store (kept current by the update listener), not from the
  // now-torn-down CM views, so it's unaffected by the unmount order. Dirty
  // tabs are saved; clean ones are a no-op.
  onDestroy(() => {
    void editor.flushAllTabs().catch((err) =>
      logError("editor-pane unmount flush failed:", err),
    );
  });
</script>

<div class="flex h-full flex-col bg-background">
  {#if editor.tabs.length > 0}
    <TabBar />
  {/if}

  {#if isTypstActive}
    <TypstToolbar />
  {/if}

  <div class="relative flex-1 min-h-0 overflow-hidden">
    {#if editor.tabs.length > 0}
      <!-- Keep TextEditorTab mounted across loading/image/unsupported switches
           so background CodeMirror views keep undo history, scroll, and folds. -->
      <div
        class={[
          "relative h-full w-full overflow-hidden",
          !isLoadedTextTab && "hidden",
        ]}
      >
        <TextEditorTab />
        <SearchPanel />
      </div>
    {/if}

    {#if !editor.activeTab}
      <div class="flex h-full flex-col items-center justify-center gap-2 select-none text-muted-foreground">
        <HugeiconsIcon icon={FileCodeIcon} class="size-10 opacity-30" />
        <span class="text-sm">Select a file to open</span>
      </div>

    {:else if editor.activeTab.isLoading}
      <div class="flex h-full items-center justify-center text-muted-foreground text-sm select-none">
        Loading…
      </div>

    {:else if editor.activeTab.viewMode === "image"}
      <div class="flex h-full items-center justify-center overflow-auto p-4 bg-muted/30">
        <img
          src={editor.activeTab.imageSrc ?? ""}
          alt={editor.activeTab.name}
          class="max-w-full max-h-full object-contain rounded shadow-md"
        />
      </div>

    {:else if editor.activeTab.viewMode === "unsupported"}
      <FileInfoTab tab={editor.activeTab} />
    {/if}
  </div>

  <StatusBar />
  <SymbolPicker />
  <PackageBrowser />
</div>
