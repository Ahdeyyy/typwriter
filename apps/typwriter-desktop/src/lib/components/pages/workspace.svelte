<script lang="ts">
  import { onMount, onDestroy } from "svelte";
  import * as Resizable from "#lib/components/ui/resizable/index.ts";
  import * as Sidebar from "#lib/components/ui/sidebar/index.ts";
  import { WebviewWindow } from "@tauri-apps/api/webviewWindow";

  import AppSidebar from "#lib/components/sidebar/app-sidebar.svelte";
  import Preview from "#lib/components/sidebar/preview.svelte";
  import EditorPane from "#lib/components/editor/editor-pane.svelte";
  import Titlebar from "#lib/components/titlebar/titlebar.svelte";
  import CommandPalette from "#lib/components/palette/command-palette.svelte";
  import { diagnostics } from "#lib/stores/diagnostics.svelte.ts";
  import { grammar } from "#lib/stores/grammar.svelte.ts";
  import { editor } from "#lib/stores/editor.svelte.ts";
  import { preview } from "#lib/stores/preview.svelte.ts";
  import { settings } from "#lib/stores/settings.svelte.ts";
  import { vcs } from "#lib/stores/vcs.svelte.ts";
  import { workspace, basename } from "#lib/stores/workspace.svelte.ts";
  import { lspClient } from "#lib/lsp/client.svelte.ts";
  import {
    onPreviewSourceJump,
    onVcsRestoreFileRequest,
    emitVcsRestoreFileResult,
    emitPresentationToggleRequest,
  } from "#lib/ipc/events.ts";
  import { childWindowChrome, closeDiffWindow } from "#lib/windows.ts";
  import { logError } from "#lib/logger.ts";
  import { ui } from "#lib/stores/ui.svelte.ts";
  import { matchesCommand } from "#lib/keybindings/index.ts";
   import { page } from "#lib/stores/page.svelte.ts";
   import { toast } from "svelte-sonner";
   import { HugeiconsIcon } from "@hugeicons/svelte";
   import { Loading03Icon } from "@hugeicons/core-free-icons";
  import PresenterView from "#lib/components/presentation/presenter-view.svelte";
  import LinkReviewDialog from "#lib/components/editor/link-review-dialog.svelte";
  import PresentationBanner from "#lib/components/presentation/presentation-banner.svelte";
  import * as Tooltip from "#lib/components/ui/tooltip/index.ts";
  import { listDisplays } from "#lib/ipc/commands.ts";

  const PREVIEW_WINDOW_LABEL = "preview";

  let previewVisible = $state(settings.defaultPreviewVisible);
  let showPresenterView = $state(false);

  let wasPresenting = false;
  $effect(() => {
    if (preview.presenting && !wasPresenting) {
      showPresenterView = true;
    } else if (!preview.presenting && wasPresenting) {
      showPresenterView = false;
    }
    wasPresenting = preview.presenting;
  });

  const paneVisible = $derived(previewVisible && !preview.poppedOut);

  // Let the preview store skip cursor-sync work while nothing displays it.
  $effect(() => {
    preview.paneVisible = paneVisible;
  });

  const workspaceName = $derived(
    workspace.documentPath ? basename(workspace.documentPath) : workspace.rootPath ? basename(workspace.rootPath) : "Typwriter"
  );
  const openedName = $derived(
    workspace.isStandalone && workspace.activeFilePath === workspace.mainFile
      ? undefined
      : workspace.activeFilePath ? workspace.activeFilePath.replaceAll("/", "  /  ") : undefined
  );

  let popoutCloseUnlisten: (() => void) | null = null;
  let sourceJumpUnlisten: (() => void) | null = null;
  let restoreRequestUnlisten: (() => void) | null = null;

  // Start/stop tinymist as the setting or workspace root changes. `reconcile`
  // is idempotent and handles both toggling and root changes (tear down before
  // reconnecting).
  $effect(() => {
    lspClient.reconcile(settings.useLsp, workspace.rootPath, workspace.documentPath);
  });

  async function openPreviewPopout(presentAfterOpen = false) {
    // The live window is the source of truth, not the `poppedOut` flag: a
    // popout closed outside our listener would otherwise wedge this off.
    const existing = await WebviewWindow.getByLabel(PREVIEW_WINDOW_LABEL);
    if (existing) {
      preview.poppedOut = true;
      // The popout is already up, so `?present=1` is no longer available —
      // ask the window that owns the presentation to toggle it. Focusing it
      // would drag it off the projector, so only do that when we're merely
      // surfacing the popout.
      if (presentAfterOpen) {
        emitPresentationToggleRequest().mapErr((err) =>
          logError("preview present toggle request failed:", err)
        );
        return;
      }
      try {
        await existing.setFocus();
      } catch (err) {
        logError("preview popout focus failed:", err);
      }
      return;
    }
    // No window under that label — a stale flag from a close we missed.
    preview.poppedOut = false;

    // Seed the popout's page via the URL: its cross-window state only learns
    // the current page asynchronously (ask/reply over the event bus), and the
    // popout must know where to restore to before its first render.
    const popoutParams = new URLSearchParams({
      window: "preview",
      page: String(preview.visiblePage),
    });
    if (presentAfterOpen) popoutParams.set("present", "1");

    const popout = new WebviewWindow(PREVIEW_WINDOW_LABEL, {
      url: `/?${popoutParams}`,
      title: "Typwriter Preview",
      width: 1200,
      height: 900,
      minWidth: 1200,
      minHeight: 640,
      ...childWindowChrome(),
    });

    popout.once("tauri://created", () => {
      preview.poppedOut = true;
    });

    popout.once("tauri://error", (event) => {
      logError("preview popout creation failed:", event.payload);
      preview.poppedOut = false;
    });

    popoutCloseUnlisten?.();
    popout
      .onCloseRequested(() => {
        preview.poppedOut = false;
        preview.presenting = false;
        showPresenterView = false;
        popoutCloseUnlisten?.();
        popoutCloseUnlisten = null;
      })
      .then((unlisten) => {
        popoutCloseUnlisten = unlisten;
      })
      .catch((err) => logError("preview popout close listener failed:", err));
  }

  async function openPresentationMode() {
    try {
      const displaysResult = await listDisplays();
      const displays = displaysResult.isOk() ? displaysResult.value : [];
      const hasExternal = displays.length > 1;
      const pinned = settings.presentationDisplay;

      if (!hasExternal && !pinned) {
        preview.startRehearsal();
        showPresenterView = true;
        toast.info("Started presentation rehearsal mode — press Esc to exit");
        return;
      }
    } catch (err) {
      logError("Checking displays for presentation failed:", err);
    }

    showPresenterView = true;
    openPreviewPopout(true);
  }

  async function handleEndPresentation() {
    await preview.endPresentation();
    showPresenterView = false;
    const existing = await WebviewWindow.getByLabel(PREVIEW_WINDOW_LABEL);
    if (existing) {
      existing.close().catch(() => {});
    }
  }

  // ── Command palette ───────────────────────────────────────────────────────

  // Shared by the titlebar button and the palette, so it guards re-entry:
  // `leave()` is async and a second call mid-flight tears down twice.
  let returningHome = $state(false);

  async function returnHome() {
    if (returningHome) return;
    returningHome = true;
    const result = await workspace.leave();
    result.match(
      () => page.navigate("home"),
      (err) => {
        logError("Failed to return home:", err);
        toast.error(`Failed to return home: ${err}`);
      },
    );
    returningHome = false;
  }

  // `toggleSidebar` is missing on purpose: the palette supplies it from
  // `useSidebar()`, which only resolves inside the provider below.
  const paletteContext = {
    togglePreview: () => (previewVisible = !previewVisible),
    popoutPreview: () => void openPreviewPopout(),
    startPresentation: openPresentationMode,
    returnHome: () => void returnHome(),
  };

  function onWindowKeydown(event: KeyboardEvent) {
    if (preview.presenting && !showPresenterView) {
      if (matchesCommand(event, "preview.togglePresenterEditor")) {
        event.preventDefault();
        showPresenterView = true;
        return;
      }
      if (matchesCommand(event, "preview.exitPresentation")) {
        event.preventDefault();
        void handleEndPresentation();
        return;
      }
    }

    // Both default to a `Mod-p` chord, which the WebView would otherwise hand
    // to its print dialog.
    if (matchesCommand(event, "global.commandPalette")) {
      event.preventDefault();
      ui.togglePalette("commands");
    } else if (matchesCommand(event, "global.quickOpen")) {
      event.preventDefault();
      ui.togglePalette("files");
    }
  }

  onMount(() => {
    diagnostics.init();
    // The grammar store is loaded and kept in sync in +layout.svelte (every
    // window needs it). What it can't reach from there are the open buffers,
    // so this is where it learns what a config change has to re-check.
    grammar.openBuffers = () =>
      editor.tabs
        .filter((tab) => tab.viewMode === "text" && !tab.isLoading)
        .map((tab) => ({ relPath: tab.relPath, text: tab.content }));
    preview.init().catch((err) => logError("preview init failed:", err));

    onPreviewSourceJump(({ path, offset }) => {
      if (!workspace.rootPath) return;
      const relPath = workspace.toRel(path);
      editor
        .openFile(relPath)
        .map(() => editor.requestCursorJump(relPath, offset))
        .mapErr((err) => logError("preview source-jump failed:", err));
    })
      .map((unlisten) => {
        sourceJumpUnlisten = unlisten;
      })
      .mapErr((err) => logError("preview source-jump listener failed:", err));

    // Single-file restores initiated from the standalone diff window are
    // executed here: the editor tabs that must be flushed before — and
    // reloaded after — the restore live in this window's stores. The outcome
    // goes back over the event bus so the diff window can toast + reload.
    onVcsRestoreFileRequest(async ({ pointId, path }) => {
      if (workspace.isStandalone) return;
      const result = await vcs.restoreSingleFile(pointId, path);
      emitVcsRestoreFileResult({
        path,
        error: result.isErr() ? result.error : null,
      }).mapErr((err) => logError("vcs restore-file result emit failed:", err));
    })
      .map((unlisten) => {
        restoreRequestUnlisten = unlisten;
      })
      .mapErr((err) => logError("vcs restore-file listener failed:", err));

    WebviewWindow.getByLabel(PREVIEW_WINDOW_LABEL)
      .then((existing) => {
        if (!existing) return;
        preview.poppedOut = true;
        existing
          .onCloseRequested(() => {
            preview.poppedOut = false;
            // The window that owned the presentation is going away; clear the
            // shared flag or this window's Present button stays stuck on
            // "exit" with nothing left to exit.
            preview.presenting = false;
            showPresenterView = false;
            popoutCloseUnlisten?.();
            popoutCloseUnlisten = null;
          })
          .then((unlisten) => {
            popoutCloseUnlisten = unlisten;
          })
          .catch((err) => logError("preview popout close listener failed:", err));
      })
      .catch((err) => logError("preview popout lookup failed:", err));
  });
  onDestroy(() => {
    lspClient.destroy();
    diagnostics.destroy();
    grammar.openBuffers = null;
    grammar.destroy();
    preview.destroy();
    popoutCloseUnlisten?.();
    popoutCloseUnlisten = null;
    sourceJumpUnlisten?.();
    sourceJumpUnlisten = null;
    restoreRequestUnlisten?.();
    restoreRequestUnlisten = null;
    // The diff window shows this workspace's history — it has no subject once
    // the workspace closes.
    void closeDiffWindow();
    if (preview.presenting) {
      void handleEndPresentation();
    }
  });
</script>

<svelte:window onkeydown={onWindowKeydown} />

<!-- Navigation into this page is optimistic: the home page switches here
     before `workspace.init` finishes, and this overlay covers the shell
     until the critical open phase (watcher, main file, root) settles. The
     deferred hydration (file tree, tab restore) continues behind it. Opaque
     background so the half-hydrated editor never flashes through. -->
{#if workspace.hydrating}
  <div role="status" class="fixed inset-0 z-50 flex flex-col items-center justify-center gap-3 bg-background">
    <HugeiconsIcon icon={Loading03Icon} class="size-6 animate-spin text-muted-foreground" />
    <p class="text-sm text-muted-foreground">Opening {workspaceName}…</p>
  </div>
{/if}

<Tooltip.Provider>
{#if preview.presenting && showPresenterView}
  <PresenterView
    onToggleEditor={() => (showPresenterView = false)}
    onEndPresentation={() => void handleEndPresentation()}
  />
{:else}
  <Sidebar.Provider class="has-titlebar h-full w-full min-h-0 flex-col overflow-hidden">
    <Titlebar
      variant="workspace"
      title={workspaceName}
      subtitle={openedName}
      bind:previewVisible
      previewPoppedOut={preview.poppedOut}
      onTogglePreview={() => (previewVisible = !previewVisible)}
      onPopoutPreview={openPreviewPopout}
      onReturnHome={() => void returnHome()}
    />

    {#if preview.presenting && !showPresenterView}
      <PresentationBanner
        onReturnToPresenter={() => (showPresenterView = true)}
        onEndPresentation={() => void handleEndPresentation()}
      />
    {/if}

    <h1 class="sr-only">{workspaceName}</h1>
    <div inert={workspace.hydrating} class="flex min-h-0 w-full flex-1 bg-sidebar">
      <AppSidebar />
      <main id="main-content" tabindex="-1" class="relative flex h-full min-w-0 flex-1 overflow-hidden p-1.5 pt-0">
        <Resizable.PaneGroup direction="horizontal" class="h-full w-full">
          <Resizable.Pane defaultSize={paneVisible ? 60 : 100} minSize={30}>
            <div class="h-full w-full overflow-hidden rounded-[10px] border border-border/75 bg-background shadow-[0_1px_3px_0_rgb(0_0_0/0.06)]">
              <EditorPane />
            </div>
          </Resizable.Pane>

          {#if paneVisible}
            <Resizable.Handle class="mx-0.5 w-1.5 bg-transparent" withHandle />

            <Resizable.Pane defaultSize={40} minSize={30} maxSize={60}>
              <div class="h-full w-full overflow-hidden rounded-[10px] border border-border/75 bg-background shadow-[0_1px_3px_0_rgb(0_0_0/0.06)]">
                <Preview onPresentationMode={openPresentationMode} />
              </div>
            </Resizable.Pane>
          {/if}
        </Resizable.PaneGroup>
      </main>
    </div>

    <CommandPalette ctx={paletteContext} />
    <LinkReviewDialog />
  </Sidebar.Provider>
{/if}
</Tooltip.Provider>
