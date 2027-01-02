<script lang="ts">
  // Fixed, always-expanded categorized nav down the left edge of the settings
  // window, with the search field anchored at the top.
  //
  // While a search is running it doubles as a result summary: each group shows
  // how many settings matched, groups with none are dimmed, and selecting one
  // jumps to its section in the stacked results rather than switching pane.
  import { HugeiconsIcon } from "@hugeicons/svelte";
  import { Search01Icon, Cancel01Icon } from "@hugeicons/core-free-icons";
  import * as ScrollArea from "#lib/components/ui/scroll-area/index.ts";
  import {
    SETTINGS_GROUPS,
    SETTINGS_SECTIONS,
    type SettingsGroupId,
  } from "./groups";
  import { getSettingsSearch } from "./search.svelte";
  import WindowControls from "#lib/components/titlebar/window-controls.svelte";
  import { platform } from "#lib/stores/platform.svelte.ts";

  interface Props {
    active: SettingsGroupId;
    onselect: (id: SettingsGroupId) => void;
    searchInput?: HTMLInputElement | null;
    searchKeyHint?: string;
    onSearchKeydown?: (event: KeyboardEvent) => void;
  }

  let {
    active,
    onselect,
    searchInput = $bindable(null),
    searchKeyHint = "/",
    onSearchKeydown,
  }: Props = $props();

  const search = getSettingsSearch();

  const navItemClasses = [
    "group flex w-full items-center gap-2.5 rounded-lg px-2.5 py-1.5 text-left text-[0.8125rem]",
    "transition-[background-color,color,transform] duration-150 ease-(--ease-out)",
    "active:scale-[0.98] focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-ring",
  ].join(" ");
</script>

<nav
  class="flex w-56 shrink-0 flex-col border-r border-sidebar-border/80 bg-sidebar select-none"
  aria-label="Settings"
>
  <!-- Top drag region on macOS (hosts traffic lights); on Windows/Linux the
       search bar sits cleanly at the top with balanced breathing room. -->
  {#if platform.isMac}
    <div data-tauri-drag-region class="flex h-9 shrink-0 items-center px-3.5">
      <WindowControls />
    </div>
  {/if}

  <!-- Sidebar search input -->
  <div class="shrink-0 px-3 {platform.isMac ? 'pb-2' : 'pt-3 pb-2'}">
    <div
      class="relative flex items-center rounded-lg border border-sidebar-border/80 bg-background/50 transition-[border-color,background-color,box-shadow] duration-150 ease-(--ease-out) hover:border-sidebar-border focus-within:border-ring/60 focus-within:bg-background/85 focus-within:ring-2 focus-within:ring-ring/20"
    >
      <HugeiconsIcon
        icon={Search01Icon}
        class="pointer-events-none ml-2.5 size-3.5 shrink-0 text-muted-foreground"
      />
      <input
        bind:this={searchInput}
        bind:value={search.query}
        type="text"
        class="h-8 w-full min-w-0 bg-transparent px-2 text-xs text-foreground placeholder:text-muted-foreground/80 focus:outline-none"
        placeholder="Search"
        aria-label="Search settings"
        onkeydown={onSearchKeydown}
      />
      {#if search.query}
        <button
          type="button"
          class="mr-1.5 flex size-5 shrink-0 items-center justify-center rounded-md text-muted-foreground transition-colors hover:bg-muted hover:text-foreground active:scale-95"
          aria-label="Clear search"
          onclick={() => {
            search.clear();
            searchInput?.focus();
          }}
        >
          <HugeiconsIcon icon={Cancel01Icon} class="size-3" />
        </button>
      {:else if searchKeyHint}
        <kbd
          class="pointer-events-none mr-1.5 inline-flex h-5 min-w-5 shrink-0 items-center justify-center rounded border border-border/80 bg-muted/60 px-1.5 font-mono text-[0.625rem] font-medium text-muted-foreground"
        >
          {searchKeyHint}
        </kbd>
      {/if}
    </div>
  </div>

  <ScrollArea.Root class="min-h-0 flex-1">
    <div class="flex flex-col px-2.5 pb-4 pt-1">
      {#each SETTINGS_SECTIONS as section, sIndex (section.id)}
        {const sectionGroups = $derived(SETTINGS_GROUPS.filter((g) => g.section === section.id))}
        {#if section.label}
          <p
            class="px-2.5 pb-1.5 text-[0.6875rem] font-medium tracking-[0.01em] text-muted-foreground/70 {sIndex === 0 ? 'pt-1' : 'pt-4'}"
          >
            {section.label}
          </p>
        {/if}
        <ul class="flex flex-col gap-0.5">
          {#each sectionGroups as group (group.id)}
            {const hits = $derived(search.hitCount(group.id))}
            {const hasResults = $derived(search.groupVisible(group.id))}
            {const current = $derived(!search.active && active === group.id)}
            <li>
              <button
                type="button"
                class="{navItemClasses} {current
                  ? 'bg-sidebar-accent font-medium text-sidebar-accent-foreground shadow-[inset_0_1px_0_0_rgb(255_255_255/0.06)]'
                  : 'text-sidebar-foreground/70 hover:bg-sidebar-accent/55 hover:text-sidebar-foreground'} {hasResults
                  ? ''
                  : 'opacity-35'}"
                aria-current={current ? "page" : undefined}
                onclick={() => onselect(group.id)}
              >
                <HugeiconsIcon
                  icon={group.icon}
                  class="size-4 shrink-0 transition-opacity duration-150 {current
                    ? 'opacity-100'
                    : 'opacity-70 group-hover:opacity-95'}"
                />
                <span class="truncate">{group.label}</span>
                {#if search.active && hits > 0}
                  <span
                    class="ml-auto shrink-0 rounded-full bg-primary/15 px-1.5 py-0.5 text-[0.625rem] font-semibold leading-none tabular-nums text-foreground"
                  >
                    {hits}
                  </span>
                {/if}
              </button>
            </li>
          {/each}
        </ul>
      {/each}
    </div>
  </ScrollArea.Root>
</nav>
