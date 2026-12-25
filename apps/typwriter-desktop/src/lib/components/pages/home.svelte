<script lang="ts">
  import { onMount } from "svelte";
  import { watch } from "runed";
  import { page } from "#lib/stores/page.svelte.ts";
  import Button from "../ui/button/button.svelte";
  import {
    getRecentWorkspaces,
    createWorkspace,
    initPackageWorkspace,
    listPackages,
    removeRecentWorkspace,
    clearRecentWorkspaces,
    listRecentDocuments,
    removeRecentDocument,
  } from "#lib/ipc/commands.ts";
  import type { RecentWorkspaceEntry, PackageEntry } from "#lib/types.ts";
  import { fuzzyRank } from "#lib/fuzzy.ts";
  import { workspace } from "#lib/stores/workspace.svelte.ts";
  import { onboarding } from "#lib/stores/onboarding.svelte.ts";
  import { open as openDialog } from "@tauri-apps/plugin-dialog";
  import { HugeiconsIcon } from "@hugeicons/svelte";
  import {
    Folder01Icon,
    FolderOpenIcon,
    FolderAddIcon,
    File01Icon,
    ArrowDown01Icon,
    Delete01Icon,
    Cancel01Icon,
    Settings01Icon,
    Search01Icon,
    PackageIcon,
  } from "@hugeicons/core-free-icons";
  import { toast } from "svelte-sonner";
  import { logError } from "#lib/logger.ts";
  import * as Dialog from "#lib/components/ui/dialog/index.ts";
  import * as DropdownMenu from "#lib/components/ui/dropdown-menu/index.ts";
  import * as Tooltip from "#lib/components/ui/tooltip/index.ts";
  import { Input } from "#lib/components/ui/input/index.ts";
  import Titlebar from "#lib/components/titlebar/titlebar.svelte";
  import { openSettingsWindow } from "#lib/windows.ts";
  import { chooseDocument, openDocumentPath, initializeDocumentOpening } from "#lib/services/document-opening.ts";
  import { basename, workspaceLocation } from "#lib/paths.ts";
  import { platform } from "#lib/stores/platform.svelte.ts";

  let recentWorkspaces = $state<RecentWorkspaceEntry[]>([]);
  let recentDocuments = $state<string[]>([]);
  let loading = $state(true);

  /** Cards shown inline; the rest are reachable through the "View all" dialog. */
  const RECENT_CARD_LIMIT = 6;

  // "All recent workspaces" dialog state
  let allRecentOpen = $state(false);
  let recentQuery = $state("");

  // An empty query keeps the store's newest-first order; fuzzy ranking would
  // reshuffle it.
  const recentMatches = $derived(
    recentQuery.trim()
      ? fuzzyRank(
          recentWorkspaces,
          recentQuery,
          (entry) => entry.name,
          (entry) => entry.path,
        ).map(({ item }) => item)
      : recentWorkspaces,
  );

  watch(() => allRecentOpen, (open) => {
    if (!open) recentQuery = "";
  });

  // New workspace dialog state
  let newWorkspaceOpen = $state(false);
  let newWorkspaceType = $state<"blank" | "template">("blank");
  let newWorkspaceName = $state("");
  let newWorkspaceParent = $state("");
  let newWorkspaceCreating = $state(false);
  let autoFilledName = $state(false);

  // Template picker state
  let templatePackages = $state<PackageEntry[]>([]);
  let templatesLoading = $state(false);
  let templatesLoaded = false;
  let templateQuery = $state("");
  let selectedTemplate = $state<PackageEntry | null>(null);
  let useCustomSpec = $state(false);
  let customTemplateSpec = $state("");

  async function loadTemplates() {
    if (templatesLoaded || templatesLoading) return;
    templatesLoading = true;
    const result = await listPackages();
    result.match(
      (entries) => {
        templatePackages = entries.filter((e) => e.isTemplate);
        templatesLoaded = entries.length > 0;
        templatesLoading = false;
      },
      (err) => {
        logError("Failed to load packages for templates:", err);
        templatesLoading = false;
      },
    );
  }

  watch([() => newWorkspaceOpen, () => newWorkspaceType], ([open, type]) => {
    if (open && type === "template") {
      void loadTemplates();
    }
  });

  const templateMatches = $derived(
    fuzzyRank(
      templatePackages,
      templateQuery,
      (entry) => entry.name,
      (entry) => entry.description ?? "",
    ).slice(0, 50),
  );

  function selectTemplate(entry: PackageEntry) {
    selectedTemplate = entry;
    useCustomSpec = false;
    if (!newWorkspaceName.trim() || autoFilledName) {
      newWorkspaceName = entry.name;
      autoFilledName = true;
    }
  }

  function handleNameInput() {
    autoFilledName = false;
  }

  // ── Onboarding ────────────────────────────────────────────────────────────

  let onboardingChecked = false;

  /** Auto-show the tutorial once, on first launch. It compiles examples, but
   *  fonts now load lazily on the first compile, so there's nothing to wait for
   *  here. The Rust-side flag is the source of truth, so this is a no-op on
   *  every subsequent launch. */
  async function maybeAutoShowOnboarding() {
    if (onboardingChecked) return;
    onboardingChecked = true;
    const result = await onboarding.shouldAutoShow();
    if (result.isOk() && result.value && page.current.name === "home" && !workspace.opening && !workspace.rootPath) {
      page.navigate("onboarding");
    } else if (result.isErr()) {
      logError("Failed to read onboarding flag:", result.error);
    }
  }

  onMount(() => {
    loadRecent();
    void initializeDocumentOpening().then((opened) => {
      if (!opened) void maybeAutoShowOnboarding();
    });
    // The workspace ships as its own chunk now, so warm it while the user is
    // still reading this screen — opening a project should not wait on a fetch.
    page.preload("workspace");
  });

  // ── Workspace operations ────────────────────────────────────────────────────

  async function loadRecent() {
    loading = true;
    const [documents, result] = await Promise.all([
      listRecentDocuments(),
      getRecentWorkspaces({ includeThumbnails: true }),
    ]);
    if (documents.isOk()) recentDocuments = documents.value;
    result.match(
      (entries) => {
        recentWorkspaces = entries;
      },
      (err) => {
        logError("Failed to load recent workspaces:", err);
        toast.error(`Failed to load recent workspaces: ${err}`);
      },
    );
    loading = false;
  }

  async function forgetDocument(path: string) {
    const result = await removeRecentDocument(path);
    if (result.isOk()) recentDocuments = recentDocuments.filter((entry) => entry !== path);
    else toast.error(`Could not remove recent document: ${result.error}`);
  }

  /** Enter a workspace optimistically: navigate right away so the editor
   *  shell appears instantly behind its loading overlay while `init` runs,
   *  then bounce back home with a toast if the open fails. */
  function enterWorkspace(open: () => ReturnType<typeof workspace.init>) {
    open().match(
      () => {},
      (err) => {
        logError("Failed to open workspace:", err);
        toast.error(`Failed to open workspace: ${err}`);
        page.back("home");
      },
    );
    page.navigate("workspace");
  }

  function handleOpenRecent(path: string) {
    if (workspace.opening) return;
    allRecentOpen = false;
    enterWorkspace(() => workspace.init(path));
  }

  function handleRecentSearchKeydown(e: KeyboardEvent) {
    if (e.key === "Enter" && recentMatches.length > 0) {
      e.preventDefault();
      handleOpenRecent(recentMatches[0].path);
    }
  }

  async function handleRemoveRecent(e: MouseEvent, path: string) {
    e.stopPropagation();
    const result = await removeRecentWorkspace(path);
    result.match(
      () => { loadRecent(); },
      (err) => {
        logError("Failed to remove workspace from recents:", err);
        toast.error(`Failed to remove workspace: ${err}`);
      },
    );
  }

  async function handleClearRecent() {
    const result = await clearRecentWorkspaces();
    result.match(
      () => { loadRecent(); },
      (err) => {
        logError("Failed to clear recent workspaces:", err);
        toast.error(`Failed to clear recent workspaces: ${err}`);
      },
    );
  }

  async function handleOpenNew() {
    const selected = await openDialog({ directory: true, multiple: false });
    if (!selected) return;
    // The picker can sit open while another workspace is opening.
    if (workspace.opening) return;

    enterWorkspace(() => workspace.init(selected as string));
  }

  async function handleSelectParentFolder() {
    const selected = await openDialog({ directory: true, multiple: false });
    if (selected) {
      newWorkspaceParent = selected as string;
    }
  }

  async function handleCreateWorkspace() {
    if (workspace.opening || newWorkspaceCreating) return;
    if (!newWorkspaceName.trim()) {
      toast.error("Please enter a workspace name.");
      return;
    }
    if (!newWorkspaceParent) {
      toast.error("Please select a location.");
      return;
    }

    if (newWorkspaceType === "template") {
      const templateSpec = useCustomSpec
        ? customTemplateSpec.trim()
        : selectedTemplate
          ? `@${selectedTemplate.namespace}/${selectedTemplate.name}:${selectedTemplate.version}`
          : "";
      if (!templateSpec) {
        toast.error("Please select a template or enter a package spec.");
        return;
      }

      newWorkspaceCreating = true;
      const initResult = await initPackageWorkspace(
        newWorkspaceParent,
        newWorkspaceName.trim(),
        templateSpec,
      );

      if (initResult.isErr()) {
        logError("Failed to initialize template workspace:", initResult.error);
        toast.error(`Failed to initialize template: ${initResult.error}`);
        newWorkspaceCreating = false;
        return;
      }

      const newPath = initResult.value.workspacePath;
      newWorkspaceCreating = false;
      newWorkspaceOpen = false;
      newWorkspaceName = "";
      newWorkspaceParent = "";
      selectedTemplate = null;
      customTemplateSpec = "";
      useCustomSpec = false;
      autoFilledName = false;

      enterWorkspace(() => workspace.init(newPath));
      return;
    }

    newWorkspaceCreating = true;
    const createResult = await createWorkspace(newWorkspaceParent, newWorkspaceName.trim());

    if (createResult.isErr()) {
      logError("Failed to create workspace:", createResult.error);
      toast.error(`Failed to create workspace: ${createResult.error}`);
      newWorkspaceCreating = false;
      return;
    }

    const newPath = createResult.value;

    // The folder exists, so from here on the open is optimistic like every
    // other entry point: dismiss the dialog and enter the workspace while
    // `init` runs behind its overlay.
    newWorkspaceCreating = false;
    newWorkspaceOpen = false;
    newWorkspaceName = "";
    newWorkspaceParent = "";
    autoFilledName = false;

    enterWorkspace(() => workspace.init(newPath));
  }

  function handleNewWorkspaceKeydown(e: KeyboardEvent) {
    if (e.key === "Enter") {
      handleCreateWorkspace();
    }
  }

</script>

<Tooltip.Provider>
<div class="flex h-full w-full flex-col bg-background text-foreground">
  <Titlebar variant="minimal" title="Typwriter" />

  <main
    id="main-content"
    tabindex="-1"
    class="relative flex min-h-0 flex-1 flex-col items-center overflow-hidden"
  >
    <div class="flex h-full min-h-0 w-full max-w-5xl flex-col gap-5 px-8 py-6">
      <h1 class="sr-only">Typwriter</h1>

      <!-- ── Top action bar: primary actions on the left, Settings on the right ── -->
      <header class="flex shrink-0 items-center justify-between gap-3">
        <div class="flex items-center gap-2">
          <Dialog.Root bind:open={newWorkspaceOpen}>
            <Dialog.Trigger>
              {#snippet child({ props })}
                <Button
                  {...props}
                  variant="default"
                  size="sm"
                  class="h-8 gap-1.5 rounded-lg px-3 text-xs"
                  disabled={workspace.opening}
                >
                  <HugeiconsIcon icon={FolderAddIcon} class="size-3.5" />
                  New Workspace
                </Button>
              {/snippet}
            </Dialog.Trigger>
            {@render newWorkspaceDialogContent()}
          </Dialog.Root>

          <DropdownMenu.Root>
            <DropdownMenu.Trigger>
              {#snippet child({ props })}
                <Button
                  {...props}
                  variant="outline"
                  size="sm"
                  class="group/open h-8 gap-1.5 rounded-lg px-3 text-xs"
                  disabled={workspace.opening}
                >
                  <HugeiconsIcon icon={FolderOpenIcon} class="size-3.5" />
                  Open
                  <HugeiconsIcon
                    icon={ArrowDown01Icon}
                    class="size-3 opacity-60 transition-transform duration-150 ease-(--ease-out) group-data-[state=open]/open:rotate-180"
                  />
                </Button>
              {/snippet}
            </DropdownMenu.Trigger>
            <DropdownMenu.Content align="start" class="w-56">
              <DropdownMenu.Item class="gap-2.5 py-2" onclick={handleOpenNew}>
                <HugeiconsIcon icon={FolderOpenIcon} class="size-4 shrink-0 text-muted-foreground" />
                <div class="flex min-w-0 flex-col">
                  <span class="text-xs font-medium">Open Folder…</span>
                  <span class="text-[0.6875rem] text-muted-foreground">Open a project workspace</span>
                </div>
              </DropdownMenu.Item>
              <DropdownMenu.Item class="gap-2.5 py-2" onclick={() => void chooseDocument()}>
                <HugeiconsIcon icon={File01Icon} class="size-4 shrink-0 text-muted-foreground" />
                <div class="flex min-w-0 flex-col">
                  <span class="text-xs font-medium">Open File…</span>
                  <span class="text-[0.6875rem] text-muted-foreground">Edit a standalone .typ file</span>
                </div>
              </DropdownMenu.Item>
            </DropdownMenu.Content>
          </DropdownMenu.Root>
        </div>

        <Tooltip.Root>
          <Tooltip.Trigger>
            {#snippet child({ props })}
              <Button
                {...props}
                variant="ghost"
                size="icon"
                class="size-8 rounded-lg text-muted-foreground hover:text-foreground"
                aria-label="Settings"
                onclick={() => openSettingsWindow()}
              >
                <HugeiconsIcon icon={Settings01Icon} class="size-4" />
              </Button>
            {/snippet}
          </Tooltip.Trigger>
          <Tooltip.Content side="bottom">Settings</Tooltip.Content>
        </Tooltip.Root>
      </header>

      <!-- ── Recent standalone documents (compact borderless strip) ──────── -->
      {#if recentDocuments.length > 0}
        <section class="flex shrink-0 flex-col gap-2">
          <h2 class="text-xs font-medium tracking-[0.01em] text-muted-foreground">
            Recent Files
          </h2>
          <ul class="flex items-center gap-1.5 overflow-x-auto pb-1">
            {#each recentDocuments.slice(0, 6) as path (path)}
              <li class="group flex shrink-0 items-center rounded-lg bg-muted/50 pl-2.5 pr-1 transition-colors hover:bg-muted">
                <button
                  type="button"
                  class="flex max-w-56 cursor-pointer items-center gap-1.5 py-1.5 text-left disabled:opacity-50"
                  disabled={workspace.opening}
                  title={path}
                  onclick={() => void openDocumentPath(path)}
                >
                  <HugeiconsIcon icon={File01Icon} class="size-3.5 shrink-0 text-muted-foreground" />
                  <span class="truncate text-xs font-medium text-foreground">{basename(path)}</span>
                </button>
                <button
                  type="button"
                  class="ml-0.5 flex size-5 items-center justify-center rounded text-muted-foreground/60 transition-colors hover:bg-destructive/15 hover:text-destructive"
                  aria-label="Remove {basename(path)} from recents"
                  disabled={workspace.opening}
                  onclick={() => void forgetDocument(path)}
                >
                  <HugeiconsIcon icon={Cancel01Icon} class="size-3" />
                </button>
              </li>
            {/each}
          </ul>
        </section>
      {/if}

      <!-- ── Recent Workspaces (wide, legible borderless preview grid) ───── -->
      <section class="flex min-h-0 flex-1 flex-col">
        <div class="mb-3 flex shrink-0 items-center justify-between gap-3">
          <h2 class="text-xs font-medium tracking-[0.01em] text-muted-foreground">
            Recent Workspaces
          </h2>
          <div class="flex items-center gap-1">
            {#if recentWorkspaces.length > RECENT_CARD_LIMIT}
              <Button
                variant="ghost"
                size="sm"
                class="h-7 rounded-md px-2 text-xs text-muted-foreground hover:text-foreground"
                onclick={() => (allRecentOpen = true)}
                disabled={workspace.opening}
              >
                View all ({recentWorkspaces.length})
              </Button>
            {/if}
            {#if recentWorkspaces.length > 0}
              <Button
                variant="ghost"
                size="sm"
                onclick={handleClearRecent}
                disabled={workspace.opening}
                class="h-7 gap-1.5 rounded-md px-2 text-xs text-muted-foreground hover:text-destructive"
              >
                <HugeiconsIcon icon={Delete01Icon} class="size-3.5" />
                Clear all
              </Button>
            {/if}
          </div>
        </div>

        <div class="min-h-0 flex-1 overflow-y-auto pr-1">
          {#if loading}
            <div class="flex items-center justify-center py-12">
              <span class="text-xs text-muted-foreground">Loading…</span>
            </div>
          {:else if recentWorkspaces.length === 0}
            <div
              class="flex flex-col items-center justify-center gap-1.5 rounded-xl border border-dashed border-border/75 py-16 text-center"
            >
              <HugeiconsIcon icon={Folder01Icon} class="size-7 text-muted-foreground/45" />
              <p class="text-sm font-medium text-foreground/80">No recent workspaces</p>
              <p class="text-xs text-muted-foreground">
                Create a workspace, open a folder, or open a standalone Typst file to get started.
              </p>
            </div>
          {:else}
            <ul class="grid grid-cols-2 gap-x-6 gap-y-6 pb-2 sm:grid-cols-3">
              {#each recentWorkspaces.slice(0, RECENT_CARD_LIMIT) as entry (entry.path)}
                <li class="group relative">
                  <button
                    type="button"
                    class="group/item flex w-full cursor-pointer flex-col text-left focus-visible:outline-none disabled:pointer-events-none disabled:opacity-50"
                    disabled={workspace.opening}
                    onclick={() => handleOpenRecent(entry.path)}
                  >
                    <div
                      class="relative aspect-[16/11] w-full overflow-hidden rounded-lg bg-muted/45 shadow-[0_2px_10px_-2px_rgb(0_0_0/0.12),0_0_0_1px_rgb(0_0_0/0.07)] transition-[transform,box-shadow] duration-200 ease-(--ease-spring) group-hover/item:-translate-y-0.5 group-hover/item:shadow-[0_8px_20px_-6px_rgb(0_0_0/0.18),0_0_0_1px_rgb(0_0_0/0.12)] group-active/item:scale-[0.985] group-focus-visible/item:ring-2 group-focus-visible/item:ring-ring dark:bg-muted/25 dark:shadow-[0_4px_14px_-4px_rgb(0_0_0/0.5),0_0_0_1px_rgb(255_255_255/0.08)] dark:group-hover/item:shadow-[0_10px_24px_-6px_rgb(0_0_0/0.7),0_0_0_1px_rgb(255_255_255/0.15)]"
                    >
                      {#if entry.thumbnail}
                        <img
                          src="data:image/png;base64,{entry.thumbnail}"
                          alt="{entry.name} preview"
                          class="h-full w-full bg-white object-cover object-top"
                        />
                      {:else}
                        <div class="flex h-full w-full items-center justify-center">
                          <HugeiconsIcon icon={Folder01Icon} class="size-8 text-muted-foreground/45" />
                        </div>
                      {/if}
                    </div>

                    <div class="min-w-0 px-0.5 pt-2">
                      <p class="truncate text-[0.8125rem] font-medium tracking-[-0.01em] text-foreground">
                        {entry.name}
                      </p>
                      <p class="mt-0.5 truncate text-[0.6875rem] text-muted-foreground" title={entry.path}>
                        {workspaceLocation(entry.path, platform.homePath)}
                      </p>
                    </div>
                  </button>

                  <Tooltip.Root>
                    <Tooltip.Trigger>
                      {#snippet child({ props })}
                        <button
                          {...props}
                          type="button"
                          class="absolute right-2 top-2 flex size-6 items-center justify-center rounded-md bg-background/85 text-muted-foreground opacity-0 ring-1 ring-border/75 backdrop-blur-sm transition-[opacity,background-color,color,transform] duration-150 ease-(--ease-out) hover:bg-destructive hover:text-destructive-foreground hover:ring-destructive active:scale-95 focus:opacity-100 group-hover:opacity-100"
                          disabled={workspace.opening}
                          onclick={(e) => handleRemoveRecent(e, entry.path)}
                          aria-label="Remove {entry.name} from recents"
                        >
                          <HugeiconsIcon icon={Cancel01Icon} class="size-3.5" />
                        </button>
                      {/snippet}
                    </Tooltip.Trigger>
                    <Tooltip.Content>Remove from recents</Tooltip.Content>
                  </Tooltip.Root>
                </li>
              {/each}
            </ul>
          {/if}
        </div>
      </section>
    </div>
  </main>
</div>

<Dialog.Root bind:open={allRecentOpen}>
  <Dialog.Content class="sm:max-w-lg">
    <Dialog.Header>
      <Dialog.Title>Recent Workspaces</Dialog.Title>
      <Dialog.Description>Pick a workspace to open.</Dialog.Description>
    </Dialog.Header>

    <div class="relative flex items-center">
      <HugeiconsIcon icon={Search01Icon} class="absolute left-2.5 size-3.5 text-muted-foreground" />
      <Input
        placeholder="Search by name or location…"
        aria-label="Search recent workspaces"
        bind:value={recentQuery}
        onkeydown={handleRecentSearchKeydown}
        class="pl-8"
        disabled={workspace.opening}
      />
    </div>

    <div class="max-h-[min(24rem,60vh)] min-h-24 overflow-y-auto rounded-xl border border-border/80 bg-card/60 p-1">
      {#if recentMatches.length === 0}
        <p class="py-6 text-center text-xs text-muted-foreground">No workspaces match</p>
      {:else}
        <ul class="flex flex-col gap-0.5">
          {#each recentMatches as entry (entry.path)}
            <li class="group relative">
              <button
                type="button"
                class="flex w-full cursor-pointer items-center gap-3 rounded-lg px-2 py-1.5 pr-9 text-left transition-colors hover:bg-muted/60 disabled:pointer-events-none disabled:opacity-50"
                disabled={workspace.opening}
                title={entry.path}
                onclick={() => handleOpenRecent(entry.path)}
              >
                <div class="flex size-10 shrink-0 items-center justify-center overflow-hidden rounded-md bg-muted ring-1 ring-border/60">
                  {#if entry.thumbnail}
                    <img
                      src="data:image/png;base64,{entry.thumbnail}"
                      alt=""
                      class="h-full w-full object-cover object-top"
                    />
                  {:else}
                    <HugeiconsIcon icon={Folder01Icon} class="size-5 text-muted-foreground" />
                  {/if}
                </div>
                <div class="min-w-0 flex-1">
                  <p class="truncate text-sm font-medium">{entry.name}</p>
                  <p class="truncate text-xs text-muted-foreground">
                    {workspaceLocation(entry.path, platform.homePath)}
                  </p>
                </div>
              </button>
              <Button
                variant="ghost"
                size="icon"
                class="absolute right-1 top-1/2 size-7 -translate-y-1/2 opacity-0 transition-opacity hover:text-destructive focus-visible:opacity-100 group-hover:opacity-100"
                aria-label="Remove {entry.name} from recents"
                disabled={workspace.opening}
                onclick={(e: MouseEvent) => handleRemoveRecent(e, entry.path)}
              >
                <HugeiconsIcon icon={Cancel01Icon} class="size-3.5" />
              </Button>
            </li>
          {/each}
        </ul>
      {/if}
    </div>
  </Dialog.Content>
</Dialog.Root>
</Tooltip.Provider>

{#snippet newWorkspaceDialogContent()}
      <Dialog.Content class="sm:max-w-lg">
        <Dialog.Header>
          <Dialog.Title>New Workspace</Dialog.Title>
          <Dialog.Description>
            {newWorkspaceType === "template"
              ? "Initialize a new project from a Typst package template."
              : "Choose a location and name for your new workspace."}
          </Dialog.Description>
        </Dialog.Header>

        <!-- Segmented toggle: Blank vs From Template -->
        <div class="grid grid-cols-2 gap-1 rounded-lg bg-muted p-1 text-xs font-medium">
          <button
            type="button"
            class="flex items-center justify-center rounded-md py-1.5 transition-colors cursor-pointer {newWorkspaceType === 'blank' ? 'bg-background text-foreground shadow-xs' : 'text-muted-foreground hover:text-foreground'}"
            onclick={() => { newWorkspaceType = 'blank'; }}
            disabled={newWorkspaceCreating || workspace.opening}
          >
            Blank Workspace
          </button>
          <button
            type="button"
            class="flex items-center justify-center rounded-md py-1.5 transition-colors cursor-pointer {newWorkspaceType === 'template' ? 'bg-background text-foreground shadow-xs' : 'text-muted-foreground hover:text-foreground'}"
            onclick={() => {
              newWorkspaceType = 'template';
              void loadTemplates();
            }}
            disabled={newWorkspaceCreating || workspace.opening}
          >
            From Template
          </button>
        </div>

        <div class="flex flex-col gap-4 py-1">
          {#if newWorkspaceType === "template"}
            <div class="flex flex-col gap-2">
              <div class="flex items-center justify-between">
                <span class="text-sm font-medium">Template</span>
                <button
                  type="button"
                  class="text-xs text-primary hover:underline cursor-pointer"
                  onclick={() => { useCustomSpec = !useCustomSpec; }}
                >
                  {useCustomSpec ? "Pick from known templates" : "Enter custom spec"}
                </button>
              </div>

              {#if useCustomSpec}
                <Input
                  id="template-spec"
                  placeholder="@preview/touying:0.5.5 or @preview/charged-ieee"
                  bind:value={customTemplateSpec}
                  disabled={newWorkspaceCreating || workspace.opening}
                  oninput={() => {
                    const match = customTemplateSpec.match(/@?[^/]+\/([^:]+)/);
                    if (match && (!newWorkspaceName.trim() || autoFilledName)) {
                      newWorkspaceName = match[1];
                      autoFilledName = true;
                    }
                  }}
                />
                <p class="text-[0.6875rem] text-muted-foreground">
                  Specify any Typst Universe package spec (e.g. <code>@preview/touying</code>).
                </p>
              {:else}
                <div class="flex flex-col gap-1.5">
                  <div class="relative flex items-center">
                    <HugeiconsIcon icon={Search01Icon} class="absolute left-2.5 size-3.5 text-muted-foreground" />
                    <Input
                      placeholder="Search templates (e.g. slides, cv, report, touying)…"
                      bind:value={templateQuery}
                      class="pl-8 text-xs"
                      disabled={newWorkspaceCreating || workspace.opening}
                    />
                  </div>

                  <div class="max-h-40 min-h-24 overflow-y-auto rounded-md border border-border bg-card p-1">
                    {#if templatesLoading}
                      <p class="py-6 text-center text-xs text-muted-foreground">Loading templates…</p>
                    {:else if templateMatches.length === 0}
                      <p class="py-6 text-center text-xs text-muted-foreground">
                        {templatePackages.length === 0 ? "No templates available" : "No templates match"}
                      </p>
                    {:else}
                      <div class="flex flex-col gap-0.5">
                        {#each templateMatches as { item } (item.namespace + "/" + item.name)}
                          <button
                            type="button"
                            class="flex w-full flex-col rounded px-2 py-1.5 text-left transition-colors cursor-pointer {selectedTemplate?.name === item.name ? 'bg-accent text-accent-foreground ring-1 ring-primary' : 'hover:bg-accent/50'}"
                            onclick={() => selectTemplate(item)}
                          >
                            <div class="flex items-center justify-between">
                              <span class="font-mono text-xs font-medium">{item.name}</span>
                              <span class="text-[0.625rem] text-muted-foreground tabular-nums">{item.version}</span>
                            </div>
                            {#if item.description}
                              <p class="line-clamp-1 text-[0.6875rem] text-muted-foreground">
                                {item.description}
                              </p>
                            {/if}
                          </button>
                        {/each}
                      </div>
                    {/if}
                  </div>

                  {#if selectedTemplate}
                    <div class="flex items-center gap-1.5 text-xs text-muted-foreground">
                      <HugeiconsIcon icon={PackageIcon} class="size-3.5 text-primary" />
                      <span>Selected: <strong class="font-mono text-foreground">{selectedTemplate.name}</strong> ({selectedTemplate.version})</span>
                    </div>
                  {/if}
                </div>
              {/if}
            </div>
          {/if}

          <div class="flex flex-col gap-1.5">
            <label for="ws-name" class="text-sm font-medium">Workspace Name</label>
            <Input
              id="ws-name"
              placeholder="my-document"
              bind:value={newWorkspaceName}
              oninput={handleNameInput}
              onkeydown={handleNewWorkspaceKeydown}
              disabled={newWorkspaceCreating || workspace.opening}
            />
          </div>

          <div class="flex flex-col gap-1.5">
            <label for="ws-location" class="text-sm font-medium">Location</label>
            <div class="flex gap-2">
              <Input
                readonly
                id="ws-location"
                value={newWorkspaceParent}
                placeholder="Select a parent folder…"
                class="flex-1 cursor-default text-muted-foreground"
                disabled={newWorkspaceCreating || workspace.opening}
              />
              <Button
                variant="outline"
                size="sm"
                onclick={handleSelectParentFolder}
                disabled={newWorkspaceCreating || workspace.opening}
              >
                Browse
              </Button>
            </div>
            {#if newWorkspaceParent && newWorkspaceName.trim()}
              <p class="text-xs text-muted-foreground break-all">
                Will create: {newWorkspaceParent}/{newWorkspaceName.trim()}
              </p>
            {/if}
          </div>
        </div>

        <Dialog.Footer>
          <Dialog.Close>
            {#snippet child({ props })}
              <Button {...props} variant="ghost" disabled={newWorkspaceCreating || workspace.opening}>Cancel</Button>
            {/snippet}
          </Dialog.Close>
          <Button
            onclick={handleCreateWorkspace}
            disabled={newWorkspaceCreating ||
              workspace.opening ||
              !newWorkspaceName.trim() ||
              !newWorkspaceParent ||
              (newWorkspaceType === "template" && !useCustomSpec && !selectedTemplate) ||
              (newWorkspaceType === "template" && useCustomSpec && !customTemplateSpec.trim())}
          >
            {newWorkspaceCreating
              ? newWorkspaceType === "template" ? "Initializing…" : "Creating…"
              : newWorkspaceType === "template" ? "Initialize Workspace" : "Create"}
          </Button>
        </Dialog.Footer>
      </Dialog.Content>
{/snippet}
