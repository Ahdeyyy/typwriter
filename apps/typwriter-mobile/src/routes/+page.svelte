<script lang="ts">
  import { onMount } from "svelte";
  import { app } from "#lib/stores/app.svelte.ts";
  import { settings } from "#lib/stores/settings.svelte.ts";
  import { workspace } from "#lib/stores/workspace.svelte.ts";
  import { updater } from "#lib/stores/updater.svelte.ts";
  import { whatsNew } from "#lib/stores/whats-new.svelte.ts";
  import { extensions } from "#lib/stores/extensions.svelte.ts";
  import { startDocumentOpening } from "#lib/document-opening.ts";
  import HomeScreen from "#lib/components/screens/home.svelte";
  import EditorScreen from "#lib/components/screens/editor.svelte";
  import SettingsOverlay from "#lib/components/screens/settings-overlay.svelte";
  import DiagnosticsDrawer from "#lib/components/diagnostics/diagnostics-drawer.svelte";
  import ExportDrawer from "#lib/components/export/export-drawer.svelte";
  import WhatsNewDialog from "#lib/components/whats-new-dialog.svelte";

  /** Reopening the last workspace on launch used to paint home for a beat and
   *  then swap to the editor. Hold the first frame on the bare background
   *  until the restore settles, but never longer than this. */
  const RESTORE_HOLD_MS = 1500;
  let restoring = $state(true);

  onMount(() => {
    let disposed = false;
    const holdTimer = setTimeout(() => (restoring = false), RESTORE_HOLD_MS);
    app.init();
    workspace.init();
    extensions.init();
    // Dev builds carry the committed version, so they'd always be "behind".
    if (!import.meta.env.DEV) void updater.checkPassive();
    void whatsNew.checkAfterLaunch();
    const version = workspace.version;
    const documentOpening = startDocumentOpening();
    const restoreWorkspace = async () => {
      // Run settings hydration, pending OS file opens, and workspace listing
      // concurrently instead of serially to cut cold-start waterfall latency.
      const [, , listResult] = await Promise.all([
        settings.init(),
        documentOpening.ready,
        workspace.refreshList(),
      ]);
      if (disposed || version !== workspace.version) return;
      // Re-open the previously active workspace on launch. Silently fall back
      // to the home screen if it no longer exists.
      const last = settings.lastWorkspace;
      if (last) {
        if (listResult.isErr()) return;
        // Ids replaced names; a name saved by an older build still finds its
        // (app-storage) workspace.
        const target = workspace.workspaces.find(
          (w) => w.id === last || (w.kind === "app" && w.name === last),
        );
        if (target) {
          const opening = workspace.open(target.id);
          const openVersion = workspace.version;
          await opening.mapErr(() => {
            if (!disposed && workspace.version === openVersion) settings.setLastWorkspace(null);
          });
        } else {
          settings.setLastWorkspace(null);
        }
      }
    };
    void restoreWorkspace().finally(() => {
      clearTimeout(holdTimer);
      restoring = false;
    });
    return () => {
      disposed = true;
      clearTimeout(holdTimer);
      documentOpening.destroy();
      extensions.destroy();
      workspace.destroy();
      app.destroy();
    };
  });
</script>

{#if app.screen === "editor"}
  <EditorScreen />
{:else if !restoring}
  <HomeScreen />
{/if}

<!-- Overlays reachable from both screens. -->
<SettingsOverlay />
<DiagnosticsDrawer />
<ExportDrawer />
<WhatsNewDialog />
