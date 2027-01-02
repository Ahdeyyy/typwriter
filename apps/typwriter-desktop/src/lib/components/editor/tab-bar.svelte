<script lang="ts">
  import { HugeiconsIcon } from "@hugeicons/svelte";
  import { Alert01Icon, Cancel01Icon } from "@hugeicons/core-free-icons";
  import { editor } from "#lib/stores/editor.svelte.ts";
  import * as ContextMenu from "#lib/components/ui/context-menu/index.ts";
  import * as Tooltip from "#lib/components/ui/tooltip/index.ts";
  import { TabBarController } from "./tab-bar-controller.svelte";

  const ctrl = new TabBarController();

  $effect(() => {
    ctrl.scrollActiveIntoView();
  });
</script>

<div class="tab-strip">
  <div class="tab-list" role="group" aria-label="Open documents" bind:this={ctrl.tabListEl}>
    {#each editor.tabs as tab, i (tab.id)}
      {const isActive = $derived(editor.activeTabId === tab.id)}
      {const isDragging = $derived(ctrl.dragTabId === tab.id)}
      {const isDropTarget = $derived(ctrl.dropTargetId === tab.id)}
      {const diverged = $derived(tab.externalContent !== null || tab.externallyRemoved)}
      <ContextMenu.Root>
        <ContextMenu.Trigger>
          <Tooltip.Root>
            <Tooltip.Trigger>
              {#snippet child({ props })}
          <div
            {...props}
            class="chrome-tab {isActive ? 'active' : ''} {isDragging ? 'dragging' : ''} {isDropTarget && ctrl.dropSide === 'left' ? 'drop-left' : ''} {isDropTarget && ctrl.dropSide === 'right' ? 'drop-right' : ''}"
            draggable="true"
            ondragstart={(e: DragEvent) => ctrl.handleDragStart(e, tab)}
            ondragover={(e: DragEvent) => ctrl.handleDragOver(e, tab)}
            ondragleave={() => ctrl.handleDragLeave(tab)}
            ondrop={(e: DragEvent) => ctrl.handleDrop(e, tab)}
            ondragend={() => ctrl.handleDragEnd()}
            onauxclick={(e: MouseEvent) => void ctrl.handleAuxClick(e, tab)}
          >
            <button
              {@attach (node) => ctrl.registerTab(tab.id, node as HTMLButtonElement)}
              type="button"
              class="tab-activate"
              aria-pressed={isActive}
              aria-label={`${tab.relPath}${tab.externallyRemoved ? ', deleted on disk' : tab.externalContent !== null ? ', changed on disk' : tab.hasUnsavedChanges ? ', unsaved changes' : ''}`}
              onclick={() => void ctrl.activateTab(tab)}
            >
            {#if diverged}
              <span class="diverged-mark">
                <HugeiconsIcon icon={Alert01Icon} class="size-3" />
              </span>
            {:else if tab.hasUnsavedChanges}
              <span class="unsaved-dot"></span>
            {/if}

            <span class="tab-name">{ctrl.tabDisplayNames.get(tab.id) ?? tab.name}</span>

            </button>
            <button
              type="button"
              class="close-btn"
              onclick={(e) => void ctrl.closeTab(tab, e)}
              aria-label="Close {tab.name}"
            >
              <HugeiconsIcon icon={Cancel01Icon} class="size-3" />
            </button>

            <!-- Separator between inactive tabs (hidden next to active tab) -->
            {#if i < editor.tabs.length - 1 && !ctrl.isAdjacentToActive(i)}
              <span class="tab-separator"></span>
            {/if}
          </div>
              {/snippet}
            </Tooltip.Trigger>
            <!-- Block layout lets long paths wrap within the tooltip's width. -->
            <Tooltip.Content class="block whitespace-normal wrap-break-word">
              {#if tab.externallyRemoved}
                {tab.relPath} — deleted outside the editor; save to write it back
              {:else if tab.externalContent !== null}
                {tab.relPath} — changed on disk since you started editing
              {:else}
                {tab.relPath}
              {/if}
            </Tooltip.Content>
          </Tooltip.Root>
        </ContextMenu.Trigger>

        <ContextMenu.Content>
          {#if diverged}
            <!-- Only ever shown for a tab whose unsaved buffer has diverged from
                 disk: a clean tab reloads itself, so there is nothing to ask. -->
            {#if !tab.externallyRemoved}
              <ContextMenu.Item onclick={() => void editor.reloadTabFromDisk(tab.id)}>
                Reload from Disk
              </ContextMenu.Item>
            {/if}
            <ContextMenu.Item onclick={() => editor.keepTabChanges(tab.id)}>
              Keep My Changes
            </ContextMenu.Item>
            <ContextMenu.Separator />
          {/if}
          <ContextMenu.Item onclick={() => void ctrl.closeTab(tab)}>
            Close
          </ContextMenu.Item>
          <ContextMenu.Item onclick={() => void ctrl.closeOthers(tab)}>
            Close Others
          </ContextMenu.Item>
          <ContextMenu.Separator />
          <ContextMenu.Item
            disabled={i === 0}
            onclick={() => void ctrl.closeToLeft(tab)}
          >
            Close Tabs to the Left
          </ContextMenu.Item>
          <ContextMenu.Item
            disabled={i === editor.tabs.length - 1}
            onclick={() => void ctrl.closeToRight(tab)}
          >
            Close Tabs to the Right
          </ContextMenu.Item>
        </ContextMenu.Content>
      </ContextMenu.Root>
    {/each}
  </div>
</div>

<style>
  /* ── Strip ───────────────────────────────────────────────────── */
  .tab-strip {
    display: flex;
    align-items: center;
    height: 2.375rem;
    flex-shrink: 0;
    background-color: color-mix(in srgb, var(--sidebar) 45%, var(--background));
    border-bottom: 1px solid color-mix(in srgb, var(--border) 65%, transparent);
    padding: 0 0.375rem;
    position: relative;
  }

  .tab-list {
    display: flex;
    align-items: center;
    gap: 0.25rem;
    min-width: 0;
    flex: 1;
    overflow-x: auto;
    scrollbar-width: none;
    padding: 0.125rem 0;
  }
  .tab-list::-webkit-scrollbar { display: none; }

  /* ── Tab (inactive) ─────────────────────────────────────────── */
  .chrome-tab {
    position: relative;
    display: flex;
    align-items: center;
    gap: 0.25rem;
    height: 1.75rem;
    min-width: 5.25rem;
    max-width: 13.75rem;
    padding: 0;
    border-radius: 0.4375rem;
    font-size: 0.75rem;
    cursor: pointer;
    user-select: none;
    flex-shrink: 1;
    outline: none;
    border: none;
    transition:
      background-color 150ms var(--ease-out),
      color 150ms var(--ease-out),
      box-shadow 150ms var(--ease-out),
      transform 120ms var(--ease-out);

    background-color: transparent;
    color: color-mix(in srgb, var(--foreground) 58%, transparent);
    z-index: 1;
  }

  .chrome-tab:active {
    transform: scale(0.985);
  }

  .tab-activate {
    display: flex;
    align-items: center;
    gap: 0.375rem;
    flex: 1;
    min-width: 0;
    height: 100%;
    padding-left: 0.625rem;
    text-align: left;
    cursor: pointer;
  }

  .tab-activate:focus-visible, .close-btn:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 1px;
    border-radius: 4px;
  }

  .chrome-tab:hover {
    background-color: color-mix(in srgb, var(--foreground) 6%, transparent);
    color: var(--foreground);
    z-index: 5;
  }

  /* ── Active tab (floating pill) ──────────────────────────────── */
  .chrome-tab.active {
    background-color: var(--background);
    color: var(--foreground);
    font-weight: 500;
    box-shadow:
      0 1px 2px 0 rgb(0 0 0 / 0.08),
      0 0 0 1px color-mix(in srgb, var(--border) 80%, transparent);
    z-index: 10;
  }

  /* ── Drag states ─────────────────────────────────────────────── */
  .chrome-tab.dragging {
    opacity: 0.4;
  }
  .chrome-tab.drop-left {
    box-shadow: inset 2px 0 0 0 var(--primary);
  }
  .chrome-tab.drop-right {
    box-shadow: inset -2px 0 0 0 var(--primary);
  }

  /* ── Tab internals ───────────────────────────────────────────── */
  .tab-name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .unsaved-dot {
    flex-shrink: 0;
    width: 0.375rem;
    height: 0.375rem;
    border-radius: 50%;
    background-color: var(--primary);
  }

  /* Takes the unsaved dot's slot rather than sitting beside it: a diverged tab
     is always also unsaved, and two markers on a 1.75rem tab is noise. */
  .diverged-mark {
    flex-shrink: 0;
    display: flex;
    align-items: center;
    color: var(--destructive);
  }

  .close-btn {
    flex-shrink: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    width: 1.125rem;
    height: 1.125rem;
    margin-right: 0.375rem;
    border-radius: 0.3125rem;
    opacity: 0;
    transition:
      opacity 120ms var(--ease-out),
      background-color 120ms var(--ease-out),
      transform 100ms var(--ease-out);
  }

  .chrome-tab:hover .close-btn,
  .chrome-tab.active .close-btn,
  .close-btn:focus-visible {
    opacity: 0.6;
  }

  .close-btn:hover {
    opacity: 1 !important;
    background-color: color-mix(in srgb, var(--foreground) 12%, transparent);
  }

  .close-btn:active {
    transform: scale(0.9);
  }

  /* ── Separator ───────────────────────────────────────────────── */
  .tab-separator {
    position: absolute;
    right: -0.15625rem;
    top: 50%;
    transform: translateY(-50%);
    width: 1px;
    height: 0.75rem;
    background-color: color-mix(in srgb, var(--border) 75%, transparent);
    pointer-events: none;
  }

  @media (prefers-reduced-motion: reduce) {
    .chrome-tab:active,
    .close-btn:active {
      transform: none;
    }
  }
</style>
