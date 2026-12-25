<script lang="ts">
  // File tree. Shared logic lives in filetree-controller.svelte.ts.
  import { tick, untrack } from "svelte";
  import { HugeiconsIcon } from "@hugeicons/svelte";
  import {
    FilePlusIcon,
    FolderAddIcon,
    UnfoldLessIcon,
    FileImportIcon,
    File01Icon,
    Folder01Icon,
  } from "@hugeicons/core-free-icons";
  import { ChevronsUpDownIcon } from "@lucide/svelte";
  import { Button } from "#lib/components/ui/button/index.ts";
  import * as Tooltip from "#lib/components/ui/tooltip/index.ts";
  import { workspace } from "#lib/stores/workspace.svelte.ts";
  import { settings } from "#lib/stores/settings.svelte.ts";
  import { FiletreeController } from "./filetree-controller.svelte";
  import { clampMenuPosition } from "./filetree-root.ts";

  const controller = new FiletreeController({
    contextMenuTriggerMode: "right-click",
    contextMenuButtonVisibility: "when-needed",
  });

  let treeMount = $state<HTMLDivElement | null>(null);

  // Remounts when the UI font size changes: the tree's row height is fixed
  // at creation.
  $effect(() => {
    const mountEl = treeMount;
    if (!mountEl) return;
    const scale = settings.uiFontSize / 16;
    untrack(() => controller.mount(mountEl, scale));
    return () => controller.destroy();
  });

  // Reactive sync between workspace state and the Pierre tree instance.
  $effect(() => {
    workspace.tree;
    controller.syncPaths();
  });
  $effect(() => {
    workspace.activeFilePath;
    controller.syncActiveSelection();
  });
  $effect(() => {
    workspace.mainFile;
    controller.syncMainFileDecoration();
  });

  // ─── Toolbar: root-level inline create ───────────────────────────────

  let creatingRoot = $state<"file" | "folder" | null>(null);
  let newRootName = $state("");
  let rootCreateInputEl = $state<HTMLInputElement | null>(null);
  let blurGuardUntil = $state(0);

  async function startRootCreate(kind: "file" | "folder") {
    creatingRoot = kind;
    newRootName = "";
    await tick();
    blurGuardUntil = Date.now() + 80;
    rootCreateInputEl?.focus();
  }

  async function commitRootCreate() {
    const name = newRootName.trim();
    const kind = creatingRoot;
    creatingRoot = null;
    newRootName = "";
    if (!name || !kind) return;
    await controller.startCreateAtRoot(name, kind);
  }

  function cancelRootCreate() {
    if (Date.now() < blurGuardUntil) return;
    creatingRoot = null;
    newRootName = "";
  }

  function handleRootCreateKey(e: KeyboardEvent) {
    if (e.key === "Enter") {
      e.preventDefault();
      commitRootCreate();
    }
    if (e.key === "Escape") {
      e.preventDefault();
      cancelRootCreate();
    }
  }

  let menuHeight = $state(0);
  let menuWidth = $state(0);
  const menuPosition = $derived.by(() => {
    const state = controller.menuState;
    if (!state) return null;
    const viewport =
      typeof window !== "undefined"
        ? { width: window.innerWidth, height: window.innerHeight }
        : { width: Number.POSITIVE_INFINITY, height: Number.POSITIVE_INFINITY };
    return clampMenuPosition(state.rect, { width: menuWidth, height: menuHeight }, viewport);
  });

  function handleWindowKeyDown(e: KeyboardEvent) {
    if (e.key === "Escape" && controller.menuState) {
      e.preventDefault();
      controller.closeMenu();
    }
  }
</script>

<svelte:window onkeydown={handleWindowKeyDown} />

<!-- ─── Toolbar ────────────────────────────────────────────────────── -->
<h2 class="sr-only">Files</h2>
<div
  class="flex h-9 shrink-0 items-center justify-between border-b border-sidebar-border/60 px-2 mb-1"
>
  <div class="flex items-center gap-0.5 shrink-0">
    <Tooltip.Root>
      <Tooltip.Trigger>
        {#snippet child({ props })}
          <Button
            {...props}
            variant="ghost"
            size="icon"
            aria-label={controller.anyFolderExpanded ? "Collapse all folders" : "Expand all folders"}
            onclick={() => (controller.anyFolderExpanded ? controller.collapseAll() : controller.expandAll())}
          >
            {#if controller.anyFolderExpanded}
              <HugeiconsIcon icon={UnfoldLessIcon} class="size-4" />
            {:else}
              <ChevronsUpDownIcon class="size-4" />
            {/if}
          </Button>
        {/snippet}
      </Tooltip.Trigger>
      <Tooltip.Content>{controller.anyFolderExpanded ? "Collapse all" : "Expand all"}</Tooltip.Content>
    </Tooltip.Root>
    <Tooltip.Root>
      <Tooltip.Trigger>
        {#snippet child({ props })}
          <Button
            aria-label="New file"
            {...props}
            variant="ghost"
            size="icon"
            onclick={() => startRootCreate("file")}
          >
            <HugeiconsIcon icon={FilePlusIcon} class="size-4" />
          </Button>
        {/snippet}
      </Tooltip.Trigger>
      <Tooltip.Content>New file</Tooltip.Content>
    </Tooltip.Root>
    <Tooltip.Root>
      <Tooltip.Trigger>
        {#snippet child({ props })}
          <Button
            aria-label="New folder"
            {...props}
            variant="ghost"
            size="icon"
            onclick={() => startRootCreate("folder")}
          >
            <HugeiconsIcon icon={FolderAddIcon} class="size-4" />
          </Button>
        {/snippet}
      </Tooltip.Trigger>
      <Tooltip.Content>New folder</Tooltip.Content>
    </Tooltip.Root>
    <Tooltip.Root>
      <Tooltip.Trigger>
        {#snippet child({ props })}
          <Button
            aria-label="Import files to root"
            {...props}
            variant="ghost"
            size="icon"
            onclick={() => controller.importToRoot()}
          >
            <HugeiconsIcon icon={FileImportIcon} class="size-4" />
          </Button>
        {/snippet}
      </Tooltip.Trigger>
      <Tooltip.Content>Import files to root</Tooltip.Content>
    </Tooltip.Root>
  </div>
</div>

<!-- ─── Inline root create input ───────────────────────────────────── -->
<!-- Mirrors a Pierre tree row / the search input. Pierre's `:host` re-declares
     the layout vars via their `-override` fallbacks, so the `style:--trees-*`
     hints on the mount below don't take effect inside the shadow DOM — the tree
     renders at the package defaults. Hard-code those here to stay aligned:
       outer inset  = --trees-padding-inline (16px)  → matches the search bar width
       row padding  = --trees-item-padding-x (8px)   → icon column at 24px
       gap + icon   = 6px + 16px                      → label at 46px
       font-size    = 13px,  height = --trees-item-height (26px) -->
{#if creatingRoot}
  <div class="shrink-0 px-4 mb-1.5">
    <div
      class="flex h-[1.625rem] items-center gap-1.5 rounded-md bg-sidebar-accent px-2 ring-1 ring-transparent focus-within:ring-sidebar-ring"
    >
      <HugeiconsIcon
        icon={creatingRoot === "folder" ? Folder01Icon : File01Icon}
        class="size-4 shrink-0 text-muted-foreground"
      />
      <input
        aria-label={creatingRoot === "folder" ? "New folder name" : "New file name"}
        bind:this={rootCreateInputEl}
        class="h-full w-full min-w-0 bg-transparent text-[0.8125rem] text-sidebar-accent-foreground outline-none placeholder:text-muted-foreground"
        placeholder={creatingRoot === "folder" ? "folder-name" : "file.typ"}
        bind:value={newRootName}
        onkeydown={handleRootCreateKey}
        onblur={cancelRootCreate}
      />
    </div>
  </div>
{/if}

<!-- ─── Pierre tree mount ──────────────────────────────────────────── -->
<!-- Doubles as the root drop target for both external OS drops and internal
     empty-space drops: the controller attaches the handlers here and flips
     `externalDropActive` / `rootDropActive` while a drop hovers. The ring sits
     on `::after` so it paints above `<file-tree-container>`'s opaque fill. -->
<div
  bind:this={treeMount}
  class="trees-host relative flex-1 min-h-0 rounded-sm after:pointer-events-none after:absolute after:inset-0 after:z-10 after:rounded-sm after:ring-inset after:transition-shadow {controller.externalDropActive ||
  controller.rootDropActive
    ? 'after:ring-2 after:ring-sidebar-ring'
    : 'after:ring-0'}"
  style:--trees-theme-sidebar-bg="var(--sidebar)"
  style:--trees-theme-sidebar-fg="var(--sidebar-foreground)"
  style:--trees-theme-sidebar-header-fg="var(--sidebar-foreground)"
  style:--trees-theme-sidebar-border="var(--sidebar-border)"
  style:--trees-theme-list-hover-bg="var(--sidebar-accent)"
  style:--trees-theme-list-active-selection-bg="var(--sidebar-accent)"
  style:--trees-theme-list-active-selection-fg="var(--sidebar-accent-foreground)"
  style:--trees-theme-focus-ring="var(--sidebar-ring)"
  style:--trees-theme-input-bg="var(--background)"
  style:--trees-font-size="12px"
  style:--trees-font-size-override="0.8125rem"
  style:--trees-icon-width-override="1rem"
  style:--trees-item-height="26px"
  style:--trees-padding-inline="8px"
  style:--trees-item-padding-x="6px"
></div>

<!-- ─── Custom context menu ────────────────────────────────────────── -->
{#if controller.menuState && menuPosition}
  <div
    class="fixed inset-0 z-40"
    onclick={() => controller.closeMenu()}
    oncontextmenu={(e) => {
      e.preventDefault();
      controller.closeMenu();
    }}
    role="presentation"
  ></div>
  <div
    bind:offsetHeight={menuHeight}
    bind:offsetWidth={menuWidth}
    data-file-tree-context-menu-root="true"
    class="popover-surface fixed z-50 w-40 rounded-md border bg-popover p-1 text-popover-foreground shadow-md"
    style:top="{menuPosition.top}px"
    style:left="{menuPosition.left}px"
    role="menu"
  >
    {#if controller.menuIsRoot}
      <Button
        variant="ghost"
        class="h-auto w-full justify-start rounded-sm px-2 py-1.5 text-xs font-normal"
        onclick={() => {
          controller.closeMenu(false);
          startRootCreate("file");
        }}
      >
        New File
      </Button>
      <Button
        variant="ghost"
        class="h-auto w-full justify-start rounded-sm px-2 py-1.5 text-xs font-normal"
        onclick={() => {
          controller.closeMenu(false);
          startRootCreate("folder");
        }}
      >
        New Folder
      </Button>
      <Button
        variant="ghost"
        class="h-auto w-full justify-start rounded-sm px-2 py-1.5 text-xs font-normal"
        onclick={() => controller.menuImport()}
      >
        Import Files…
      </Button>
    {:else if controller.menuIsDir}
      <Button
        variant="ghost"
        class="h-auto w-full justify-start rounded-sm px-2 py-1.5 text-xs font-normal"
        onclick={() => controller.menuCreateChild("file")}
      >
        New File
      </Button>
      <Button
        variant="ghost"
        class="h-auto w-full justify-start rounded-sm px-2 py-1.5 text-xs font-normal"
        onclick={() => controller.menuCreateChild("folder")}
      >
        New Folder
      </Button>
      <Button
        variant="ghost"
        class="h-auto w-full justify-start rounded-sm px-2 py-1.5 text-xs font-normal"
        onclick={() => controller.menuImport()}
      >
        Import Files…
      </Button>
      <div class="-mx-1 my-1 h-px bg-border"></div>
      <Button
        variant="ghost"
        class="h-auto w-full justify-start rounded-sm px-2 py-1.5 text-xs font-normal"
        onclick={() => controller.menuRename()}
      >
        Rename
      </Button>
      <Button
        variant="destructive"
        class="h-auto w-full justify-start rounded-sm px-2 py-1.5 text-xs font-normal"
        onclick={() => controller.menuDelete()}
      >
        Delete
      </Button>
    {:else}
      <Button
        variant="ghost"
        class="h-auto w-full justify-start rounded-sm px-2 py-1.5 text-xs font-normal"
        onclick={() => controller.menuOpen()}
      >
        Open
      </Button>
      <Button
        variant="ghost"
        class="h-auto w-full justify-start rounded-sm px-2 py-1.5 text-xs font-normal"
        onclick={() => controller.menuSave()}
      >
        Save Document
      </Button>
      <Button
        variant="ghost"
        class="h-auto w-full justify-start rounded-sm px-2 py-1.5 text-xs font-normal"
        disabled={!controller.menuIsTyp}
        onclick={() => controller.menuFormat()}
      >
        Format Document
      </Button>
      <Button
        variant="ghost"
        class="h-auto w-full justify-start rounded-sm px-2 py-1.5 text-xs font-normal"
        disabled={controller.menuIsMain}
        onclick={() => controller.menuSetMain()}
      >
        Set as Main File
      </Button>
      <div class="-mx-1 my-1 h-px bg-border"></div>
      <Button
        variant="ghost"
        class="h-auto w-full justify-start rounded-sm px-2 py-1.5 text-xs font-normal"
        onclick={() => controller.menuRename()}
      >
        Rename
      </Button>
      <Button
        variant="destructive"
        class="h-auto w-full justify-start rounded-sm px-2 py-1.5 text-xs font-normal"
        onclick={() => controller.menuDelete()}
      >
        Delete
      </Button>
    {/if}
  </div>
{/if}
