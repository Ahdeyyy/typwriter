<script lang="ts">
  import { SvelteSet } from "svelte/reactivity";
  import { toast } from "svelte-sonner";
  import {
    FileAddIcon,
    FolderAddIcon,
    PencilEdit01Icon,
    Move02Icon,
    StarIcon,
    Delete02Icon,
    FolderOpenIcon,
    ArrowShrink01Icon,
    Settings01Icon,
    Home01Icon,
    Folder01Icon,
    UnfoldMoreIcon,
  } from "@hugeicons/core-free-icons";
  import type { IconSvgElement } from "@hugeicons/svelte";
  import Icon from "#lib/components/icon.svelte";
  import { Button } from "#lib/components/ui/button/index.ts";
  import { Input } from "#lib/components/ui/input/index.ts";
  import * as Sheet from "#lib/components/ui/sheet/index.ts";
  import * as Drawer from "#lib/components/ui/drawer/index.ts";
  import * as Dialog from "#lib/components/ui/dialog/index.ts";
  import { ScrollArea } from "#lib/components/ui/scroll-area/index.ts";
  import { parentDir } from "#lib/paths.ts";
  import { app } from "#lib/stores/app.svelte.ts";
  import { dismissOnBack } from "#lib/back-dismiss.svelte.ts";
  import { workspace } from "#lib/stores/workspace.svelte.ts";
  import { pathDisplay } from "#lib/stores/path-display.svelte.ts";
  import { editor } from "#lib/stores/editor.svelte.ts";
  import { openedAgo } from "#lib/time.ts";
  import type { FileNode } from "#lib/ipc/types.ts";
  import TreeNode from "./tree-node.svelte";
  import SyncIndicator from "#lib/components/sync-indicator.svelte";
  import { layout } from "#lib/stores/layout.svelte.ts";

  const expanded = new SvelteSet<string>([""]); // root expanded by default

  // Phones (and portrait tablets) slide the tree in as a left sheet; a wide
  // tablet docks the same panel beside the editor, always mounted.
  let { docked = false }: { docked?: boolean } = $props();

  const sheetOpen = $derived(app.overlay === "filetree");
  const visible = $derived(docked || sheetOpen);

  // Long-press action drawer.
  let actionTarget = $state<FileNode | null>(null);
  dismissOnBack(() => actionTarget !== null, () => (actionTarget = null));

  // Shared single-input dialog (rename / new file / new folder).
  type DialogMode = "rename" | "newFile" | "newFolder" | "move" | "delete";
  let dialogMode = $state<DialogMode | null>(null);
  let dialogTarget = $state<FileNode | null>(null);
  dismissOnBack(() => dialogMode !== null, () => (dialogMode = null));
  /** Parent rel-path for create operations. */
  let createParent = $state("");
  let inputValue = $state("");

  function openFile(relPath: string) {
    editor.loadFile(relPath).mapErr((e) => toast.error(`Failed to open: ${e}`));
    if (!docked) app.closeOverlay();
  }

  function startCreate(mode: "newFile" | "newFolder", parentRel: string) {
    actionTarget = null;
    createParent = parentRel;
    inputValue = "";
    dialogMode = mode;
  }

  function startRename(node: FileNode) {
    actionTarget = null;
    dialogTarget = node;
    inputValue = node.name;
    dialogMode = "rename";
  }

  function startMove(node: FileNode) {
    actionTarget = null;
    dialogTarget = node;
    dialogMode = "move";
  }

  function startDelete(node: FileNode) {
    actionTarget = null;
    dialogTarget = node;
    dialogMode = "delete";
  }

  function joinPath(parent: string, name: string): string {
    return parent ? `${parent}/${name}` : name;
  }

  /** Does the entered name already end in an extension (e.g. `.md`, `.png`)? */
  function hasExtension(name: string): boolean {
    return /\.[A-Za-z0-9]+$/.test(name);
  }

  function submitDialog() {
    let name = inputValue.trim();
    if (dialogMode === "newFile" || dialogMode === "newFolder") {
      if (!name) return toast.error("Name cannot be empty");
      // A new file with no extension defaults to a Typst document.
      if (dialogMode === "newFile" && !hasExtension(name)) name += ".typ";
      const relPath = joinPath(createParent, name);
      const op = dialogMode === "newFile" ? workspace.createFile(relPath) : workspace.createFolder(relPath);
      op.match(
        () => {
          if (createParent) expanded.add(createParent);
          dialogMode = null;
        },
        (e) => toast.error(`Failed: ${e}`),
      );
    } else if (dialogMode === "rename" && dialogTarget) {
      if (!name) return toast.error("Name cannot be empty");
      workspace.renameEntry(dialogTarget.relPath, name).match(
        () => (dialogMode = null),
        (e) => toast.error(`Failed to rename: ${e}`),
      );
    }
  }

  function doMove(newParentRel: string) {
    if (!dialogTarget) return;
    workspace.moveEntry(dialogTarget.relPath, newParentRel).match(
      () => (dialogMode = null),
      (e) => toast.error(`Failed to move: ${e}`),
    );
  }

  function doDelete() {
    if (!dialogTarget) return;
    workspace.deleteEntry(dialogTarget.relPath).match(
      () => (dialogMode = null),
      (e) => toast.error(`Failed to delete: ${e}`),
    );
  }

  function setAsMain(node: FileNode) {
    actionTarget = null;
    workspace.setMain(node.relPath).mapErr((e) => toast.error(`Failed: ${e}`));
  }

  function collapseAll() {
    expanded.clear();
  }

  function openSettings() {
    app.openOverlay("settings");
  }

  // ─── Workspace switcher ────────────────────────────────────────────────────
  // The footer name is a menu: the three most recently opened *other*
  // workspaces, plus a way back to the full list on home.

  let switcherOpen = $state(false);
  dismissOnBack(() => switcherOpen, () => (switcherOpen = false));

  // The drawers and the dialog live outside `Sheet.Content`, so closing the
  // sheet by any route would otherwise leave them floating over the editor.
  // Tie their lifetime to the sheet's.
  $effect(() => {
    if (!visible) {
      actionTarget = null;
      switcherOpen = false;
      dialogMode = null;
    }
  });

  /** Other user workspaces, most recently opened first (backend order, re-sorted
   *  defensively), capped at three. */
  const recentOthers = $derived(
    workspace.workspaces
      .filter((w) => !w.system && w.id !== workspace.id)
      .sort((a, b) => (b.lastOpenedMs ?? 0) - (a.lastOpenedMs ?? 0))
      .slice(0, 3),
  );

  function openSwitcher() {
    // `lastOpenedMs` moves every time a workspace is opened, and this list was
    // last fetched on the home screen — refresh so the ordering is current.
    workspace.refreshList().mapErr((e) => console.error("workspace list:", e));
    switcherOpen = true;
  }

  async function switchTo(id: string) {
    switcherOpen = false;
    // Pop the file-tree entry first so back from the new workspace goes home.
    await app.closeOverlayAsync();
    workspace.switchTo(id).mapErr((e) => toast.error(`Failed to open: ${e}`));
  }

  /** Total files and folders in the workspace, for the footer summary. */
  const counts = $derived.by(() => {
    let files = 0;
    let folders = 0;
    const walk = (node: FileNode) => {
      for (const child of node.children) {
        if (child.isDir) {
          folders++;
          walk(child);
        } else {
          files++;
        }
      }
    };
    if (workspace.tree) walk(workspace.tree);
    return { files, folders };
  });

  /** The open workspace as the footer and switcher show it. */
  const current = $derived({
    name: workspace.name,
    root: workspace.document ? null : workspace.root,
    files: counts.files,
    folders: counts.folders,
  });
  /** Its containing folder — hidden for managed workspaces, which all share one. */
  const currentLocation = $derived(current.root ? pathDisplay.location(current.root) : null);

  const dialogTitle = $derived.by(() => {
    switch (dialogMode) {
      case "newFile":
        return "New file";
      case "newFolder":
        return "New folder";
      case "rename":
        return "Rename";
      case "move":
        return "Move to…";
      case "delete":
        return `Delete "${dialogTarget?.name}"?`;
      default:
        return "";
    }
  });
</script>

{#if docked}
  <aside class="bg-sidebar flex h-full w-72 shrink-0 flex-col overflow-hidden border-r" aria-label="Files">
    {@render panel()}
  </aside>
{:else}
  <Sheet.Root
    open={sheetOpen}
    onOpenChange={(o) => {
      if (!o) app.closeOverlay();
    }}
  >
    <Sheet.Content side="left" class="w-[85vw] max-w-80 overflow-hidden rounded-r-2xl p-0" showCloseButton={false}>
      <div class="flex h-full flex-col" style="padding-top: var(--safe-top);">
        {@render panel()}
      </div>
    </Sheet.Content>
  </Sheet.Root>
{/if}

<!-- The tree, its action toolbar and the workspace footer — the same panel in
     the sheet and docked. -->
{#snippet panel()}
  <ScrollArea class="min-h-0 flex-1">
    <div class="p-1">
      {#if workspace.document}
        <p class="text-muted-foreground px-3 py-3 text-xs">
          Single document. Saves update the original file. Local imports and images require a workspace.
        </p>
      {/if}
      {#if workspace.tree}
        {#each workspace.tree.children as child (child.relPath)}
          <TreeNode
            node={child}
            {expanded}
            mainFile={workspace.mainFile}
            onOpenFile={openFile}
            onLongpress={(n) => { if (!workspace.document) actionTarget = n; }}
          />
        {/each}
      {/if}
    </div>
  </ScrollArea>

  <!-- Action toolbar. `icon` rather than `icon-sm`: these are the sheet's
       only always-visible commands and they are aimed at with a thumb, so
       they carry the full 20px glyph and touch target. -->
  <div class="border-border/60 flex items-center gap-1 border-t px-2 py-1.5">
    <Button variant="ghost" size="icon" aria-label="Go to home" onclick={() => app.goHome()}>
      <Icon icon={Home01Icon} />
    </Button>
    <Button variant="ghost" size="icon" disabled={workspace.document} aria-label="New file" onclick={() => startCreate("newFile", "")}>
      <Icon icon={FileAddIcon} />
    </Button>
    <Button variant="ghost" size="icon" disabled={workspace.document} aria-label="New folder" onclick={() => startCreate("newFolder", "")}>
      <Icon icon={FolderAddIcon} />
    </Button>
    <Button variant="ghost" size="icon" aria-label="Collapse all" onclick={collapseAll}>
      <Icon icon={ArrowShrink01Icon} />
    </Button>
  </div>

  <!-- Footer: vault name, counts, settings -->
  <div
    class="border-border/60 flex items-center gap-2 border-t px-3 py-2.5"
    style="padding-bottom: calc(var(--safe-bottom) + 0.625rem);"
  >
    <button
      type="button"
      class="-mx-1.5 flex min-w-0 flex-1 items-center gap-1.5 rounded-lg px-1.5 py-1 text-left transition-colors"
      aria-label="Switch workspace"
      onclick={openSwitcher}
    >
      <div class="min-w-0 flex-1">
        <div class="truncate text-[15px] font-semibold">{current.name ?? "Files"}</div>
        {#if currentLocation}
          <div class="text-muted-foreground truncate text-xs" title={current.root}>{currentLocation}</div>
        {/if}
        <div class="text-muted-foreground truncate text-xs">
          {#if workspace.document}Single document{:else}{current.files} file{current.files === 1 ? "" : "s"}, {current.folders} folder{current.folders === 1 ? "" : "s"}{/if}
        </div>
      </div>
      <Icon icon={UnfoldMoreIcon} class="text-muted-foreground size-5 shrink-0" />
    </button>
    <!-- Tablets show it in the tab strip instead. -->
    {#if !layout.tablet}<SyncIndicator />{/if}
    <Button variant="ghost" size="icon" aria-label="Settings" onclick={openSettings}>
      <Icon icon={Settings01Icon} />
    </Button>
  </div>
{/snippet}

<!-- A single tappable row inside a grouped action card. -->
{#snippet actionRow(
  icon: IconSvgElement,
  label: string,
  onclick: () => void,
  destructive = false,
)}
  <button
    type="button"
    {onclick}
    class="flex min-h-14 w-full items-center gap-4 px-4 py-3 text-left text-[15px] {destructive
      ? 'text-destructive'
      : ''}"
  >
    <Icon icon={icon} class="size-6 shrink-0 {destructive ? '' : 'text-muted-foreground'}" />
    <span class="min-w-0 flex-1 truncate">{label}</span>
  </button>
{/snippet}

<!-- Long-press action drawer -->
<Drawer.Root open={actionTarget !== null} onOpenChange={(o) => { if (!o) actionTarget = null; }}>
  <Drawer.Content>
    {#if actionTarget}
      {const target = $derived(actionTarget)}
      <div class="px-4 pb-2 pt-1">
        <Drawer.Title class="truncate text-base font-semibold">{target.name}</Drawer.Title>
        <Drawer.Description class="text-muted-foreground truncate text-xs">
          {target.isDir ? "Folder" : "File"} · {parentDir(target.relPath)}
        </Drawer.Description>
      </div>
      <div
        class="flex flex-col gap-3 px-3 pb-4 pt-2"
        style="padding-bottom: calc(var(--safe-bottom) + 1rem);"
      >
        <!-- Primary actions -->
        <div class="bg-muted/40 divide-border/60 divide-y overflow-hidden rounded-xl">
          {#if target.isDir}
            {@render actionRow(FileAddIcon, "New file inside", () => startCreate("newFile", target.relPath))}
            {@render actionRow(FolderAddIcon, "New folder inside", () => startCreate("newFolder", target.relPath))}
          {:else}
            {@render actionRow(FolderOpenIcon, "Open", () => openFile(target.relPath))}
            {@render actionRow(StarIcon, "Set as main file", () => setAsMain(target))}
          {/if}
        </div>

        <!-- File management -->
        <div class="bg-muted/40 divide-border/60 divide-y overflow-hidden rounded-xl">
          {@render actionRow(PencilEdit01Icon, "Rename", () => startRename(target))}
          {@render actionRow(Move02Icon, "Move to…", () => startMove(target))}
        </div>

        <!-- Destructive -->
        <div class="bg-muted/40 overflow-hidden rounded-xl">
          {@render actionRow(Delete02Icon, "Delete", () => startDelete(target), true)}
        </div>
      </div>
    {/if}
  </Drawer.Content>
</Drawer.Root>

<!-- Workspace switcher: recent workspaces + the full list on home -->
<Drawer.Root open={switcherOpen} onOpenChange={(o) => (switcherOpen = o)}>
  <Drawer.Content>
    <div class="px-4 pb-2 pt-1">
      <Drawer.Title class="truncate text-base font-semibold">{current.name ?? "Workspace"}</Drawer.Title>
      {#if currentLocation}
        <p class="text-muted-foreground truncate text-xs">{currentLocation}</p>
      {/if}
      <Drawer.Description class="text-muted-foreground text-xs">Switch workspace</Drawer.Description>
    </div>
    <div
      class="flex flex-col gap-3 px-3 pb-4 pt-2"
      style="padding-bottom: calc(var(--safe-bottom) + 1rem);"
    >
      {#if recentOthers.length > 0}
        <div class="bg-muted/40 divide-border/60 divide-y overflow-hidden rounded-xl">
          {#each recentOthers as meta (meta.path)}
            {const location = $derived(pathDisplay.location(meta.path))}
            <button
              type="button"
              class="flex min-h-16 w-full items-center gap-4 px-4 py-2.5 text-left"
              onclick={() => void switchTo(meta.id)}
            >
              <Icon icon={Folder01Icon} class="text-muted-foreground size-6 shrink-0" />
              <span class="min-w-0 flex-1">
                <span class="block truncate text-[15px] font-medium">{meta.name}</span>
                <span class="text-muted-foreground block truncate text-xs">
                  {location ? `${location} · ` : ""}{openedAgo(meta.lastOpenedMs)}
                </span>
              </span>
            </button>
          {/each}
        </div>
      {:else}
        <p class="text-muted-foreground px-4 py-2 text-sm">No other workspaces yet.</p>
      {/if}

      <div class="bg-muted/40 overflow-hidden rounded-xl">
        {@render actionRow(Home01Icon, "All workspaces…", () => {
          switcherOpen = false;
          app.goHome();
        })}
      </div>
    </div>
  </Drawer.Content>
</Drawer.Root>

<!-- Shared dialog: rename / new file / new folder / move / delete -->
<Dialog.Root open={dialogMode !== null} onOpenChange={(o) => { if (!o) dialogMode = null; }}>
  <Dialog.Content>
    <Dialog.Header>
      <Dialog.Title>{dialogTitle}</Dialog.Title>
    </Dialog.Header>

    {#if dialogMode === "delete"}
      <Dialog.Footer class="mt-2 flex flex-col gap-2">
        <Button variant="destructive" class="w-full" onclick={doDelete}>Delete</Button>
        <Button variant="ghost" class="w-full" onclick={() => (dialogMode = null)}>Cancel</Button>
      </Dialog.Footer>
    {:else if dialogMode === "move"}
      <div class="flex max-h-[50vh] flex-col gap-1 overflow-y-auto">
        {#each workspace.allFolders() as folder (folder.relPath)}
          <Button variant="ghost" class="justify-start font-mono text-xs" onclick={() => doMove(folder.relPath)}>
            <Icon icon={FolderOpenIcon} /> {folder.name}
          </Button>
        {/each}
      </div>
    {:else if dialogMode !== null}
      <form
        onsubmit={(e) => {
          e.preventDefault();
          submitDialog();
        }}
      >
        <Input bind:value={inputValue} autocapitalize="off" autocorrect="off" spellcheck={false} />
        <Dialog.Footer class="mt-4">
          <Button type="submit" class="w-full">
            {dialogMode === "rename" ? "Rename" : "Create"}
          </Button>
        </Dialog.Footer>
      </form>
    {/if}
  </Dialog.Content>
</Dialog.Root>
