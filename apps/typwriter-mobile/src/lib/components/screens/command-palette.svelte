<script lang="ts">
  import { Cancel01Icon, CommandIcon } from "@hugeicons/core-free-icons";
  import Icon from "#lib/components/icon.svelte";
  import { Button } from "#lib/components/ui/button/index.ts";
  import { screen } from "#lib/motion.ts";
  import { app } from "#lib/stores/app.svelte.ts";
  import { editor } from "#lib/stores/editor.svelte.ts";
  import { extensions, type RegisteredExtensionCommand } from "#lib/stores/extensions.svelte.ts";

  let query = $state("");
  let inputEl = $state<HTMLInputElement | null>(null);

  const open = $derived(app.overlay === "commands");

  const results = $derived.by(() => {
    const q = query.trim().toLowerCase();
    const list = extensions.applicableCommands;
    if (!q) return list.slice(0, 60);
    const terms = q.split(/\s+/).filter(Boolean);
    return list
      .filter(({ ext, cmd }) => {
        const hay = [cmd.title, cmd.description ?? "", ext.name, ...cmd.keywords]
          .join(" ")
          .toLowerCase();
        return terms.every((t) => hay.includes(t));
      })
      .slice(0, 60);
  });

  $effect(() => {
    if (open) {
      query = "";
      queueMicrotask(() => inputEl?.focus());
    }
  });

  function run(item: RegisteredExtensionCommand) {
    app.closeOverlay();
    void extensions.runCommand(item.ext.id, item.cmd.id, editor.view);
  }

  function onKeydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      app.closeOverlay();
    } else if (e.key === "Enter") {
      e.preventDefault();
      if (results.length) run(results[0]!);
    }
  }
</script>

{#if open}
  <div
    transition:screen={{ duration: 200, scale: 0.98 }}
    class="bg-background fixed inset-x-0 top-0 z-50 flex flex-col overflow-hidden"
    style="height: var(--app-height, 100svh); padding-top: calc(var(--app-inset-top, 0px) + var(--safe-top));"
    role="presentation"
  >
    <div class="min-h-0 flex-1 overflow-y-auto overscroll-contain px-2 py-3 tablet:px-[max(0.5rem,calc(50%-21rem))]">
      {#if results.length === 0}
        <div class="flex flex-col items-center gap-3 p-8 text-center">
          <p class="text-muted-foreground text-sm">
            {extensions.applicableCommands.length === 0
              ? "No extension commands available for this file."
              : "No matching commands."}
          </p>
          {#if extensions.applicableCommands.length === 0}
            <Button
              variant="secondary"
              size="sm"
              onclick={() => app.openOverlay("extensions")}
            >
              Manage extensions
            </Button>
          {/if}
        </div>
      {:else}
        {#each results as item, i (item.fullId)}
          <button
            type="button"
            class="text-foreground flex min-h-14 w-full items-center gap-3.5 rounded-2xl px-4 py-2 text-left {i === 0
              ? 'bg-foreground/[0.07]'
              : ''}"
            onclick={() => run(item)}
          >
            <Icon icon={CommandIcon} class="text-muted-foreground size-6 shrink-0" />
            <span class="min-w-0 flex-1">
              <span class="block truncate text-[15px] {i === 0 ? 'font-medium' : ''}">
                {item.cmd.title}
              </span>
              <span class="text-muted-foreground block truncate text-xs">
                {item.ext.name}{item.cmd.description ? ` · ${item.cmd.description}` : ""}
              </span>
            </span>
          </button>
        {/each}
      {/if}
    </div>

    <div
      class="shrink-0 px-3 pt-2 tablet:px-[max(0.75rem,calc(50%-21rem))]"
      style="padding-bottom: calc(var(--safe-bottom) + 0.5rem);"
    >
      <div class="bg-muted flex items-center gap-2 rounded-full py-1 pl-5 pr-2">
        <input
          bind:this={inputEl}
          bind:value={query}
          onkeydown={onKeydown}
          placeholder="Run extension command…"
          class="text-foreground placeholder:text-muted-foreground h-10 min-w-0 flex-1 border-0 bg-transparent text-[15px] outline-none"
          autocapitalize="off"
          autocorrect="off"
          spellcheck={false}
          enterkeyhint="go"
        />
        <button
          type="button"
          class="text-muted-foreground flex size-10 shrink-0 items-center justify-center rounded-full"
          aria-label={query ? "Clear" : "Close"}
          onclick={() => (query ? (query = "") : app.closeOverlay())}
        >
          <Icon icon={Cancel01Icon} class="size-6" />
        </button>
      </div>
    </div>
  </div>
{/if}
