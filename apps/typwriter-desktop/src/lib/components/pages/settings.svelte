<script lang="ts">
  import { HugeiconsIcon } from "@hugeicons/svelte";
  import { RefreshIcon } from "@hugeicons/core-free-icons";
  import Button from "#lib/components/ui/button/button.svelte";
  import WindowControls from "#lib/components/titlebar/window-controls.svelte";
  import * as ScrollArea from "#lib/components/ui/scroll-area/index.ts";
  import * as Tooltip from "#lib/components/ui/tooltip/index.ts";
  import SettingsNav from "#lib/components/settings/nav.svelte";
  import GroupPane from "#lib/components/settings/group-pane.svelte";
  import {
    SETTINGS_GROUPS,
    DEFAULT_SETTINGS_GROUP,
    type SettingsGroupId,
  } from "#lib/components/settings/groups.ts";
  import { SettingsSearch, setSettingsSearch } from "#lib/components/settings/search.svelte.ts";
  import { settings } from "#lib/stores/settings.svelte.ts";
  import { platform } from "#lib/stores/platform.svelte.ts";
  import { matchesCommand, shortcutLabel } from "#lib/keybindings/index.ts";
  import { toast } from "svelte-sonner";

  interface Props {
    /** Pane to open on, seeded from the URL by whoever opened the window.
     *  An unknown id falls back to the default rather than showing nothing. */
    initialGroup?: string | null;
  }

  let { initialGroup = null }: Props = $props();

  const requestedGroup = SETTINGS_GROUPS.find((g) => g.id === initialGroup)?.id;
  let activeGroup = $state<SettingsGroupId>(requestedGroup ?? DEFAULT_SETTINGS_GROUP);

  // Owned here and handed to every pane through context, so a row anywhere in
  // the tree can filter itself without the page knowing what settings exist.
  const search = new SettingsSearch();
  setSettingsSearch(search);

  let searchInput = $state<HTMLInputElement | null>(null);

  const activeGroupDef = $derived(
    SETTINGS_GROUPS.find((g) => g.id === activeGroup) ?? SETTINGS_GROUPS[0],
  );

  const searchKeyHint = $derived.by(() => {
    const shortcut = shortcutLabel("settings.search");
    return shortcut || "/";
  });

  function resetSettings() {
    settings.resetToDefaults();
    toast.success("Settings reset to defaults");
  }

  function isTypingTarget(target: EventTarget | null): boolean {
    if (!(target instanceof HTMLElement)) return false;
    const tag = target.tagName;
    return tag === "INPUT" || tag === "TEXTAREA" || target.isContentEditable;
  }

  function onWindowKeydown(event: KeyboardEvent) {
    if (
      matchesCommand(event, "settings.search") ||
      (event.key === "/" && !event.ctrlKey && !event.metaKey && !event.altKey && !isTypingTarget(event.target))
    ) {
      event.preventDefault();
      searchInput?.focus();
      searchInput?.select();
    }
  }

  function onSearchKeydown(event: KeyboardEvent) {
    if (event.key !== "Escape") return;
    event.preventDefault();
    // First Escape clears the query, a second one gets you out of the field.
    if (search.query) search.clear();
    else searchInput?.blur();
  }

  /** While searching every group is on screen at once, so the nav scrolls to
   *  one instead of swapping the pane. */
  function selectGroup(id: SettingsGroupId) {
    if (!search.active) {
      activeGroup = id;
      return;
    }
    document
      .getElementById(`settings-group-${id}`)
      ?.scrollIntoView({ behavior: "smooth", block: "start" });
  }
</script>

<svelte:window onkeydown={onWindowKeydown} />

<!-- Rendered in its own undecorated webview window (label "settings"), so it
     carries its own drag-region header and window controls.
     The Tooltip.Provider is explicit here — the workspace window inherits one
     from Sidebar.Provider, but this window has no sidebar context, and
     Tooltip.Root throws without a provider above it. -->
<Tooltip.Provider>
<div class="relative flex h-screen w-screen overflow-hidden bg-background text-foreground">
  <SettingsNav
    active={activeGroup}
    onselect={selectGroup}
    bind:searchInput
    {searchKeyHint}
    {onSearchKeydown}
  />

  <div class="flex min-w-0 flex-1 flex-col bg-background">
    <!-- Breadcrumb header bar: `Settings / <Category>` on the left,
         `Reset to defaults` + window controls on the right. -->
    <header
      data-tauri-drag-region
      data-slot="titlebar"
      class="flex h-11 shrink-0 select-none items-center justify-between border-b border-border/70 bg-background/85 pl-6 backdrop-blur-md {platform.isMac ? 'pr-4' : 'pr-0'}"
    >
      <div
        data-tauri-drag-region
        class="flex min-w-0 items-center gap-2 text-[0.8125rem] tracking-[-0.01em]"
      >
        <span data-tauri-drag-region class="text-muted-foreground">Settings</span>
        <span data-tauri-drag-region class="text-muted-foreground/40" aria-hidden="true">/</span>
        <h1 data-tauri-drag-region class="truncate font-medium text-foreground">
          {search.active ? "Search results" : activeGroupDef.label}
        </h1>
      </div>

      <div class="flex h-full shrink-0 items-center gap-1">
        <Button
          variant="ghost"
          size="sm"
          class="h-7 gap-1.5 rounded-md px-2.5 text-xs text-muted-foreground hover:text-foreground"
          onclick={resetSettings}
        >
          <HugeiconsIcon icon={RefreshIcon} class="size-3.5" />
          Reset to defaults
        </Button>

        {#if !platform.isMac}
          <div class="ml-1 h-4 w-px bg-border/70"></div>
          <WindowControls />
        {/if}
      </div>
    </header>

    <main id="main-content" tabindex="-1" class="min-h-0 flex-1">
      <ScrollArea.Root class="h-full">
        <div class="mx-auto w-full max-w-[44rem] px-8 py-7">
          {#if search.active}
            <!-- Every pane is mounted so it can filter its own rows; the ones
                 with no match hide themselves, gaps and all. -->
            {#if !search.hasResults}
              <div class="rounded-xl border border-border/80 bg-card/50 px-5 py-12 text-center">
                <p class="text-sm font-medium">No settings match "{search.query}"</p>
                <p class="mt-1 text-xs text-muted-foreground">
                  Try a shorter query, or a word from the setting's description.
                </p>
                <Button variant="outline" size="sm" class="mt-4" onclick={() => search.clear()}>
                  Clear search
                </Button>
              </div>
            {/if}
            <div class="flex flex-col gap-9">
              {#each SETTINGS_GROUPS as group (group.id)}
                <GroupPane {group} />
              {/each}
            </div>
          {:else}
            <!-- Keyed so each pane remounts on switch: panes with onMount work
                 (the Editor group re-probes tinymist) and none of them carry
                 stale local state from the previously shown group. -->
            {#key activeGroup}
              <div class="settings-pane-enter">
                <GroupPane group={activeGroupDef} />
              </div>
            {/key}
          {/if}
        </div>
      </ScrollArea.Root>
    </main>
  </div>
</div>
</Tooltip.Provider>
