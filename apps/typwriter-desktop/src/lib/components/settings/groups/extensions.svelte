<script lang="ts">
  import { onMount } from "svelte";
  import { Dialog } from "bits-ui";
  import { toast } from "svelte-sonner";
  import { HugeiconsIcon } from "@hugeicons/svelte";
  import {
    Add01Icon,
    ArrowDown01Icon,
    ArrowRight01Icon,
    ArrowUp01Icon,
    DragDropVerticalIcon,
    RefreshIcon,
    Folder01Icon,
    Alert02Icon,
    Shield01Icon,
    Copy01Icon,
    Cancel01Icon,
    Download01Icon,
  } from "@hugeicons/core-free-icons";
  import { Button } from "#lib/components/ui/button/index.ts";
  import { Input } from "#lib/components/ui/input/index.ts";
  import { Switch } from "#lib/components/ui/switch/index.ts";
  import SettingGroup from "../setting-group.svelte";
  import SettingMatch from "../setting-match.svelte";
  import ExtensionDetail from "./extension-detail.svelte";
  import { getSettingsSearch } from "../search.svelte.ts";
  import { extensions } from "#lib/stores/extensions.svelte.ts";
  import { workspace } from "#lib/stores/workspace.svelte.ts";
  import { revealFileInManager } from "#lib/ipc/commands.ts";
  import type { ExtensionInfo, ExtensionSourcePreview } from "#lib/types.ts";

  const search = getSettingsSearch();

  /** Currently open extension detail page, or null for the list overview. */
  let selectedId = $state<string | null>(null);
  const selectedExt = $derived(
    selectedId ? (extensions.list.find((e) => e.id === selectedId) ?? null) : null,
  );

  // Return to list if the user starts searching globally across settings or if
  // the selected extension was removed on reload.
  $effect(() => {
    if (search.active && selectedId !== null) {
      selectedId = null;
    }
  });

  onMount(() => {
    void extensions.refresh();
  });

  function scopeLabel(scope: ExtensionInfo["scope"]): string {
    switch (scope) {
      case "builtin":
        return "Built-in";
      case "user":
        return "User";
      case "workspace":
        return "Workspace";
    }
  }

  function extensionSearchTerms(ext: ExtensionInfo): string[] {
    return [
      ext.id,
      ext.name,
      ext.description,
      ...ext.settings_schema.flatMap((s) => [s.key, s.title, s.description ?? ""]),
      ...ext.commands.flatMap((c) => [c.title, c.description ?? "", ...c.keywords]),
    ].filter(Boolean);
  }

  function summaryParts(ext: ExtensionInfo): string[] {
    const parts: string[] = [];
    if (ext.settings_schema.length > 0) {
      const n = ext.settings_schema.length;
      parts.push(`${n} ${n === 1 ? "setting" : "settings"}`);
    }
    if (ext.commands.length > 0) {
      const n = ext.commands.length;
      parts.push(`${n} ${n === 1 ? "command" : "commands"}`);
    }
    if (ext.hooks.on_paste) {
      parts.push("paste hook");
    }
    if (ext.hooks.slide_plan || ext.hooks.transition || ext.hooks.animate_element) {
      parts.push("presentation");
    }
    return parts;
  }

  // ── Paste pipeline ordering ──────────────────────────────────────────────
  const pastePipeline = $derived(
    extensions.list
      .filter(
        (e) =>
          e.valid &&
          Boolean(e.hooks.on_paste) &&
          e.permissions.includes("paste.transform") &&
          e.permissions.includes("editor.edit"),
      )
      .sort((a, b) => (a.paste_rank ?? 999) - (b.paste_rank ?? 999) || a.id.localeCompare(b.id)),
  );

  async function movePasteStage(index: number, delta: -1 | 1) {
    const next = index + delta;
    if (next < 0 || next >= pastePipeline.length) return;
    const ids = pastePipeline.map((e) => e.id);
    [ids[index], ids[next]] = [ids[next]!, ids[index]!];
    await extensions.setPasteOrder(ids);
  }

  let dragPasteId = $state<string | null>(null);
  let dropPasteId = $state<string | null>(null);
  let dropPasteSide = $state<"before" | "after">("before");
  let pasteListEl = $state<HTMLDivElement | null>(null);

  function computePasteDropTarget(clientY: number, activeId: string): { id: string; side: "before" | "after" } | null {
    if (!pasteListEl) return null;
    const rows = Array.from(pasteListEl.querySelectorAll<HTMLElement>("[data-paste-ext-id]"));
    if (rows.length === 0) return null;
    for (let i = 0; i < rows.length; i++) {
      const row = rows[i]!;
      const rect = row.getBoundingClientRect();
      const rid = row.dataset.pasteExtId ?? null;
      if (!rid) continue;
      if (i === 0 && clientY < rect.top) {
        return rid === activeId ? null : { id: rid, side: "before" };
      }
      if (i === rows.length - 1 && clientY > rect.bottom) {
        return rid === activeId ? null : { id: rid, side: "after" };
      }
      if (clientY >= rect.top && clientY <= rect.bottom) {
        if (rid === activeId) return null;
        return { id: rid, side: clientY < rect.top + rect.height / 2 ? "before" : "after" };
      }
    }
    return null;
  }

  function handlePastePointerDown(e: PointerEvent, id: string) {
    if (e.button !== 0) return;
    if ((e.target as HTMLElement | null)?.closest("button")) return;
    const row = e.currentTarget as HTMLElement;
    row.setPointerCapture(e.pointerId);
    dragPasteId = id;
    dropPasteId = null;
  }

  function handlePastePointerMove(e: PointerEvent) {
    if (!dragPasteId) return;
    if (pasteListEl) {
      const box = pasteListEl.getBoundingClientRect();
      const edge = 28;
      if (e.clientY < box.top + edge) {
        pasteListEl.scrollTop -= 8;
      } else if (e.clientY > box.bottom - edge) {
        pasteListEl.scrollTop += 8;
      }
    }
    const target = computePasteDropTarget(e.clientY, dragPasteId);
    if (target) {
      dropPasteId = target.id;
      dropPasteSide = target.side;
    } else {
      dropPasteId = null;
    }
  }

  async function handlePastePointerUp(e: PointerEvent) {
    if (!dragPasteId) return;
    const row = e.currentTarget as HTMLElement;
    if (row.hasPointerCapture(e.pointerId)) {
      row.releasePointerCapture(e.pointerId);
    }
    const fromId = dragPasteId;
    const target = computePasteDropTarget(e.clientY, fromId);
    const targetId = target?.id ?? dropPasteId;
    const side = target?.side ?? dropPasteSide;
    dragPasteId = null;
    dropPasteId = null;
    if (!targetId || fromId === targetId) return;

    const ids = pastePipeline.map((item) => item.id);
    const fromIdx = ids.indexOf(fromId);
    if (fromIdx === -1) return;
    ids.splice(fromIdx, 1);
    let insertIdx = ids.indexOf(targetId);
    if (insertIdx === -1) return;
    if (side === "after") insertIdx += 1;
    ids.splice(insertIdx, 0, fromId);
    await extensions.setPasteOrder(ids);
  }

  function handlePastePointerCancel() {
    dragPasteId = null;
    dropPasteId = null;
  }

  // ── New extension scaffold modal ─────────────────────────────────────────
  let scaffoldOpen = $state(false);
  let draftName = $state("");
  let draftId = $state("");
  let idEditedManually = $state(false);
  let draftTemplate = $state<"command" | "paste" | "presentation">("command");
  let draftScope = $state<"user" | "workspace">("user");
  let creating = $state(false);

  const hasWorkspace = $derived(Boolean(workspace.rootPath && !workspace.isStandalone));

  function slugify(raw: string): string {
    return raw
      .toLowerCase()
      .replace(/[^a-z0-9_-]+/g, "-")
      .replace(/^[^a-z0-9]+/, "")
      .replace(/-+$/, "")
      .slice(0, 48);
  }

  function openScaffold() {
    draftName = "";
    draftId = "";
    idEditedManually = false;
    draftTemplate = "command";
    draftScope = "user";
    scaffoldOpen = true;
  }

  function onNameInput(value: string) {
    draftName = value;
    if (!idEditedManually) {
      draftId = slugify(value);
    }
  }

  const canCreate = $derived(
    draftName.trim().length > 0 &&
      /^[a-z0-9][a-z0-9_-]{0,47}$/.test(draftId.trim()) &&
      !creating,
  );

  async function submitScaffold() {
    if (!canCreate) return;
    creating = true;
    const res = await extensions.createScaffold(
      draftId.trim(),
      draftName.trim(),
      draftTemplate,
      hasWorkspace ? draftScope : "user",
    );
    creating = false;
    if (res) {
      scaffoldOpen = false;
      selectedId = res.id;
      void revealFileInManager(res.entry_path);
    }
  }

  // ── Source inspector modal ───────────────────────────────────────────────
  let sourceModal = $state<ExtensionSourcePreview | null>(null);
  let sourceTab = $state<"entry" | "manifest">("entry");

  async function inspectSource(id: string) {
    const src = await extensions.getSource(id);
    if (src) {
      sourceModal = src;
      sourceTab = "entry";
    }
  }

  async function copyText(text: string, label: string) {
    try {
      await navigator.clipboard.writeText(text);
      toast.success(`Copied ${label}`);
    } catch {
      toast.error("Could not copy to clipboard");
    }
  }

  async function forkAndReveal(id: string) {
    const res = await extensions.forkBuiltin(id);
    if (res) {
      void revealFileInManager(res.entry_path);
    }
  }

  // ── Install from GitHub modal ────────────────────────────────────────────
  let installOpen = $state(false);
  let installUrl = $state("");
  let installScope = $state<"user" | "workspace">("user");
  let installReplace = $state(false);
  let installing = $state(false);
  let installError = $state<string | null>(null);

  function openInstall() {
    installUrl = "";
    installScope = "user";
    installReplace = false;
    installError = null;
    installOpen = true;
  }

  const canInstall = $derived(installUrl.trim().length > 0 && !installing);

  async function submitInstall() {
    if (!canInstall) return;
    installing = true;
    installError = null;
    const outcome = await extensions.installFromGithub(
      installUrl.trim(),
      hasWorkspace ? installScope : "user",
      installReplace,
    );
    installing = false;
    if (outcome.ok) {
      installOpen = false;
      selectedId = outcome.result.id;
    } else {
      installError = outcome.error;
    }
  }
</script>

{#if selectedExt}
  <ExtensionDetail
    ext={selectedExt}
    onBack={() => (selectedId = null)}
    onInspectSource={(id) => void inspectSource(id)}
    onForkBuiltin={(id) => void forkAndReveal(id)}
  />
{:else}
  <SettingGroup
    title="Extensions"
    description="Typst-scripted extensions that add commands, paste transforms, and presentation animations. Click an extension to configure its settings."
    keywords={["extensions", "plugins", "latex", "markdown", "powertyp", "slides", "animations", "transitions", "typst"]}
  >
    <div class="mb-4 flex flex-wrap items-center gap-2">
      <Button
        variant="default"
        size="sm"
        class="h-8 gap-1.5 text-xs"
        onclick={openScaffold}
      >
        <HugeiconsIcon icon={Add01Icon} class="size-3.5" />
        New extension…
      </Button>

      <Button
        variant="outline"
        size="sm"
        class="h-8 gap-1.5 text-xs"
        onclick={openInstall}
      >
        <HugeiconsIcon icon={Download01Icon} class="size-3.5" />
        Install from GitHub…
      </Button>

      <Button
        variant="outline"
        size="sm"
        class="h-8 gap-1.5 text-xs"
        onclick={() => void extensions.reload()}
      >
        <HugeiconsIcon icon={RefreshIcon} class="size-3.5" />
        Reload
      </Button>

      <Button
        variant="outline"
        size="sm"
        class="h-8 gap-1.5 text-xs"
        onclick={() => void extensions.openFolder()}
      >
        <HugeiconsIcon icon={Folder01Icon} class="size-3.5" />
        Open folder
      </Button>
    </div>

    <div class="flex max-h-[26rem] flex-col gap-2.5 overflow-y-auto overscroll-contain pr-1">
      {#each extensions.list as ext (ext.id)}
        {const meta = $derived(summaryParts(ext))}
        <SettingMatch keywords={extensionSearchTerms(ext)}>
        <div
          class="group rounded-xl border border-border/80 bg-card/55 transition-colors duration-150 hover:bg-muted/35"
        >
          <div class="flex items-center gap-3 px-4 py-3.5">
            <button
              type="button"
              class="flex min-w-0 flex-1 flex-col text-left outline-none focus-visible:ring-1 focus-visible:ring-ring rounded-md"
              onclick={() => (selectedId = ext.id)}
            >
              <div class="flex flex-wrap items-center gap-2">
                <span class="text-[0.875rem] font-medium leading-snug text-foreground">
                  {ext.name}
                </span>
                {#if ext.valid}
                  <span class="rounded bg-muted px-1.5 py-0.5 font-mono text-[0.625rem] text-muted-foreground">
                    v{ext.version}
                  </span>
                {:else}
                  <span class="rounded bg-destructive/15 px-1.5 py-0.5 font-mono text-[0.625rem] text-destructive">
                    Invalid manifest
                  </span>
                {/if}
                <span class="rounded border border-border px-1.5 py-0.5 text-[0.625rem] text-muted-foreground">
                  {scopeLabel(ext.scope)}
                </span>
                {#if ext.valid && !ext.trusted}
                  <span class="inline-flex items-center gap-1 rounded bg-amber-500/15 px-1.5 py-0.5 text-[0.625rem] font-medium text-amber-600 dark:text-amber-400">
                    <HugeiconsIcon icon={Shield01Icon} class="size-3" />
                    Needs trust
                  </span>
                {/if}
                {#if ext.quarantined}
                  <span class="inline-flex items-center gap-1 rounded bg-destructive/15 px-1.5 py-0.5 text-[0.625rem] font-medium text-destructive">
                    <HugeiconsIcon icon={Alert02Icon} class="size-3" />
                    Quarantined
                  </span>
                {/if}
              </div>

              {#if ext.description}
                <p class="mt-1 line-clamp-2 text-xs leading-relaxed text-muted-foreground">
                  {ext.description}
                </p>
              {/if}

              {#if meta.length > 0}
                <p class="mt-1.5 text-[0.6875rem] text-muted-foreground/80">
                  {meta.join(" · ")}
                </p>
              {/if}
            </button>

            <div class="flex shrink-0 items-center gap-3">
              <Switch
                checked={ext.enabled}
                disabled={!ext.valid}
                onCheckedChange={(checked) => void extensions.setEnabled(ext.id, checked)}
                aria-label="Enable {ext.name}"
              />

              <button
                type="button"
                aria-label="Configure {ext.name}"
                onclick={() => (selectedId = ext.id)}
                class="flex size-7 items-center justify-center rounded-md text-muted-foreground transition-colors hover:bg-muted hover:text-foreground"
              >
                <HugeiconsIcon icon={ArrowRight01Icon} class="size-4" />
              </button>
            </div>
          </div>

          {#if ext.valid && !ext.trusted && ext.content_hash}
            <div class="flex items-center justify-between gap-3 border-t border-border/60 bg-amber-500/5 px-4 py-2 text-xs">
              <span class="text-amber-600 dark:text-amber-400">
                Workspace extension requires trust before running
                <span class="font-mono opacity-80">({ext.content_hash.slice(0, 10)})</span>
              </span>
              <Button
                size="sm"
                variant="outline"
                class="h-7 shrink-0 text-xs"
                onclick={() => void extensions.trustWorkspace(ext.id, ext.content_hash!)}
              >
                Trust
              </Button>
            </div>
          {/if}

          {#if ext.last_error}
            <div class="flex items-center gap-2 border-t border-destructive/25 bg-destructive/5 px-4 py-2 text-xs text-destructive">
              <HugeiconsIcon icon={Alert02Icon} class="size-3.5 shrink-0" />
              <span class="truncate font-mono text-[0.6875rem]">{ext.last_error}</span>
            </div>
          {/if}
        </div>
        </SettingMatch>
      {:else}
        <div class="rounded-xl border border-border/80 bg-card/55 px-4 py-10 text-center text-xs text-muted-foreground">
          No extensions discovered. Click <span class="font-medium text-foreground">New extension…</span> to scaffold one, or place folders with an <code class="font-mono">extension.toml</code> and <code class="font-mono">main.typ</code> in the extensions directory.
        </div>
      {/each}
    </div>

    {#if pastePipeline.length >= 2}
      <SettingMatch keywords={["paste", "order", "pipeline", "priority", "markdown", "latex"]}>
        <div class="mt-6 flex flex-col gap-2.5">
          <div class="flex items-center justify-between gap-2">
            <div>
              <h3 class="text-[0.8125rem] font-semibold tracking-[-0.01em] text-foreground">
                Paste pipeline order
              </h3>
              <p class="mt-0.5 text-xs text-muted-foreground">
                Drag to reorder — enabled paste extensions run in sequence from top to bottom.
              </p>
            </div>
            <Button
              variant="ghost"
              size="sm"
              class="h-7 px-2 text-xs text-muted-foreground hover:text-foreground"
              onclick={() => void extensions.setPasteOrder([])}
            >
              Reset order
            </Button>
          </div>

          <div
            bind:this={pasteListEl}
            class="max-h-60 divide-y divide-border/60 overflow-y-auto overscroll-contain rounded-xl border border-border/80 bg-card/55 select-none"
            role="list"
          >
            {#each pastePipeline as ext, idx (ext.id)}
              {const active = $derived(ext.enabled && ext.trusted && !ext.quarantined)}
              {const isDragging = $derived(dragPasteId === ext.id)}
              {const isDropBefore = $derived(dropPasteId === ext.id && dropPasteSide === "before")}
              {const isDropAfter = $derived(dropPasteId === ext.id && dropPasteSide === "after")}
              <div
                role="listitem"
                data-paste-ext-id={ext.id}
                onpointerdown={(e) => handlePastePointerDown(e, ext.id)}
                onpointermove={handlePastePointerMove}
                onpointerup={(e) => void handlePastePointerUp(e)}
                onpointercancel={handlePastePointerCancel}
                class="relative flex cursor-grab touch-none items-center justify-between gap-3 px-3.5 py-2.5 transition-opacity active:cursor-grabbing {isDragging ? 'opacity-45' : ''}"
              >
                {#if isDropBefore}
                  <div class="pointer-events-none absolute inset-x-2 top-0 h-0.5 rounded-full bg-primary"></div>
                {/if}
                {#if isDropAfter}
                  <div class="pointer-events-none absolute inset-x-2 bottom-0 h-0.5 rounded-full bg-primary"></div>
                {/if}

                <div class="flex min-w-0 items-center gap-2">
                  <HugeiconsIcon
                    icon={DragDropVerticalIcon}
                    class="size-3.5 shrink-0 text-muted-foreground/60"
                  />
                  <span class="flex size-5 shrink-0 items-center justify-center rounded bg-muted font-mono text-[0.6875rem] text-muted-foreground">
                    {idx + 1}
                  </span>
                  <span class="truncate text-[0.8125rem] font-medium {active ? 'text-foreground' : 'text-muted-foreground'}">
                    {ext.name}
                  </span>
                  {#if !active}
                    <span class="rounded border border-border/70 px-1.5 py-0.5 text-[0.625rem] text-muted-foreground">
                      Disabled
                    </span>
                  {/if}
                </div>

                <div class="flex shrink-0 items-center gap-1">
                  <Button
                    variant="ghost"
                    size="icon"
                    class="size-7"
                    disabled={idx === 0}
                    aria-label="Move {ext.name} earlier in paste pipeline"
                    onclick={() => void movePasteStage(idx, -1)}
                  >
                    <HugeiconsIcon icon={ArrowUp01Icon} class="size-3.5" />
                  </Button>
                  <Button
                    variant="ghost"
                    size="icon"
                    class="size-7"
                    disabled={idx === pastePipeline.length - 1}
                    aria-label="Move {ext.name} later in paste pipeline"
                    onclick={() => void movePasteStage(idx, 1)}
                  >
                    <HugeiconsIcon icon={ArrowDown01Icon} class="size-3.5" />
                  </Button>
                </div>
              </div>
            {/each}
          </div>
        </div>
      </SettingMatch>
    {/if}
  </SettingGroup>
{/if}

<!-- ── Install from GitHub modal ──────────────────────────────────────────── -->
<Dialog.Root bind:open={installOpen}>
  <Dialog.Portal>
    <Dialog.Overlay class="fixed inset-0 z-50 bg-black/50 backdrop-blur-[2px]" />
    <Dialog.Content
      class="modal-surface bg-popover text-popover-foreground fixed left-1/2 top-1/2 z-50 flex w-full max-w-md -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-xl border border-border p-5 shadow-2xl"
    >
      <div class="flex items-start justify-between gap-2">
        <div>
          <Dialog.Title class="text-sm font-semibold">Install from GitHub</Dialog.Title>
          <Dialog.Description class="mt-0.5 text-xs text-muted-foreground">
            Paste a public GitHub repository URL or subfolder URL containing <code class="font-mono">extension.toml</code>.
          </Dialog.Description>
        </div>
        <Button
          variant="ghost"
          size="icon"
          class="size-7"
          aria-label="Close"
          onclick={() => (installOpen = false)}
        >
          <HugeiconsIcon icon={Cancel01Icon} class="size-4" />
        </Button>
      </div>

      <div class="flex flex-col gap-3">
        <label class="flex flex-col gap-1">
          <span class="text-xs font-medium">GitHub URL</span>
          <Input
            type="url"
            placeholder="https://github.com/owner/my-extension"
            value={installUrl}
            oninput={(e) => {
              installUrl = (e.currentTarget as HTMLInputElement).value;
              if (installError) installError = null;
            }}
            onkeydown={(e) => {
              if (e.key === "Enter" && canInstall) void submitInstall();
            }}
            class="h-8 font-mono text-xs"
          />
          <span class="text-[0.6875rem] text-muted-foreground">
            Supports repo root, <code class="font-mono">/tree/branch/subdir</code>, or a link to <code class="font-mono">extension.toml</code>.
          </span>
        </label>

        {#if hasWorkspace}
          <div class="flex flex-col gap-1">
            <span class="text-xs font-medium">Install location</span>
            <div class="grid grid-cols-2 gap-1.5">
              <Button
                variant={installScope === "user" ? "secondary" : "outline"}
                size="sm"
                class="h-8 text-xs"
                onclick={() => (installScope = "user")}
              >
                Global (all projects)
              </Button>
              <Button
                variant={installScope === "workspace" ? "secondary" : "outline"}
                size="sm"
                class="h-8 text-xs"
                onclick={() => (installScope = "workspace")}
              >
                Workspace (.typwriter)
              </Button>
            </div>
            {#if installScope === "workspace"}
              <span class="text-[0.6875rem] text-muted-foreground">
                Workspace extensions require one-click Trust before running.
              </span>
            {/if}
          </div>
        {:else}
          <p class="text-[0.6875rem] text-muted-foreground">
            Will be installed globally for all projects. Open a workspace to install into <code class="font-mono">.typwriter/extensions/</code>.
          </p>
        {/if}

        <label class="flex items-center gap-2 text-xs text-muted-foreground select-none">
          <input
            type="checkbox"
            bind:checked={installReplace}
            class="size-3.5 rounded border-border accent-primary"
          />
          Replace existing extension if the same ID is installed
        </label>

        {#if installError}
          <div class="flex items-start gap-2 rounded-lg border border-destructive/30 bg-destructive/5 px-3 py-2 text-xs text-destructive">
            <HugeiconsIcon icon={Alert02Icon} class="mt-0.5 size-3.5 shrink-0" />
            <span class="break-words">{installError}</span>
          </div>
        {/if}
      </div>

      <div class="flex justify-end gap-2 pt-1">
        <Button variant="outline" size="sm" class="h-8 text-xs" onclick={() => (installOpen = false)}>
          Cancel
        </Button>
        <Button size="sm" class="h-8 text-xs" disabled={!canInstall} onclick={() => void submitInstall()}>
          {installing ? "Installing…" : "Install"}
        </Button>
      </div>
    </Dialog.Content>
  </Dialog.Portal>
</Dialog.Root>

<!-- ── New extension scaffold modal ───────────────────────────────────────── -->
<Dialog.Root bind:open={scaffoldOpen}>
  <Dialog.Portal>
    <Dialog.Overlay class="fixed inset-0 z-50 bg-black/50 backdrop-blur-[2px]" />
    <Dialog.Content
      class="modal-surface bg-popover text-popover-foreground fixed left-1/2 top-1/2 z-50 flex w-full max-w-md -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-xl border border-border p-5 shadow-2xl"
    >
      <div class="flex items-start justify-between gap-2">
        <div>
          <Dialog.Title class="text-sm font-semibold">Create New Extension</Dialog.Title>
          <Dialog.Description class="mt-0.5 text-xs text-muted-foreground">
            Generates a ready-to-edit <code class="font-mono">extension.toml</code> and <code class="font-mono">main.typ</code> using <code class="font-mono">@typwriter/ext:0.1.0</code>.
          </Dialog.Description>
        </div>
        <Button
          variant="ghost"
          size="icon"
          class="size-7"
          aria-label="Close"
          onclick={() => (scaffoldOpen = false)}
        >
          <HugeiconsIcon icon={Cancel01Icon} class="size-4" />
        </Button>
      </div>

      <div class="flex flex-col gap-3">
        <label class="flex flex-col gap-1">
          <span class="text-xs font-medium">Name</span>
          <Input
            type="text"
            placeholder="My Typst Helper"
            value={draftName}
            oninput={(e) => onNameInput((e.currentTarget as HTMLInputElement).value)}
            class="h-8 text-xs"
          />
        </label>

        <label class="flex flex-col gap-1">
          <span class="text-xs font-medium">ID (folder name)</span>
          <Input
            type="text"
            placeholder="my-typst-helper"
            value={draftId}
            oninput={(e) => {
              idEditedManually = true;
              draftId = (e.currentTarget as HTMLInputElement).value;
            }}
            class="h-8 font-mono text-xs"
          />
          <span class="text-[0.6875rem] text-muted-foreground">
            Lowercase ASCII letters, digits, hyphens, or underscores.
          </span>
        </label>

        <div class="flex flex-col gap-1">
          <span class="text-xs font-medium">Template</span>
          <div class="grid grid-cols-3 gap-1.5">
            {#each [
              { id: "command", label: "Command" },
              { id: "paste", label: "Paste hook" },
              { id: "presentation", label: "Presentation" },
            ] as tpl (tpl.id)}
              <Button
                variant={draftTemplate === tpl.id ? "secondary" : "outline"}
                size="sm"
                class="h-8 text-xs"
                onclick={() => (draftTemplate = tpl.id as "command" | "paste" | "presentation")}
              >
                {tpl.label}
              </Button>
            {/each}
          </div>
        </div>

        {#if hasWorkspace}
          <div class="flex flex-col gap-1">
            <span class="text-xs font-medium">Location</span>
            <div class="grid grid-cols-2 gap-1.5">
              <Button
                variant={draftScope === "user" ? "secondary" : "outline"}
                size="sm"
                class="h-8 text-xs"
                onclick={() => (draftScope = "user")}
              >
                User (all projects)
              </Button>
              <Button
                variant={draftScope === "workspace" ? "secondary" : "outline"}
                size="sm"
                class="h-8 text-xs"
                onclick={() => (draftScope = "workspace")}
              >
                Workspace (.typwriter)
              </Button>
            </div>
          </div>
        {/if}
      </div>

      <div class="flex justify-end gap-2 pt-1">
        <Button variant="outline" size="sm" class="h-8 text-xs" onclick={() => (scaffoldOpen = false)}>
          Cancel
        </Button>
        <Button size="sm" class="h-8 text-xs" disabled={!canCreate} onclick={() => void submitScaffold()}>
          {creating ? "Creating…" : "Create & Reveal"}
        </Button>
      </div>
    </Dialog.Content>
  </Dialog.Portal>
</Dialog.Root>

<!-- ── Source inspector modal ─────────────────────────────────────────────── -->
<Dialog.Root
  open={sourceModal !== null}
  onOpenChange={(open) => {
    if (!open) sourceModal = null;
  }}
>
  <Dialog.Portal>
    <Dialog.Overlay class="fixed inset-0 z-50 bg-black/50 backdrop-blur-[2px]" />
    <Dialog.Content
      class="modal-surface bg-popover text-popover-foreground fixed left-1/2 top-1/2 z-50 flex max-h-[82vh] w-full max-w-3xl -translate-x-1/2 -translate-y-1/2 flex-col gap-3 rounded-xl border border-border p-5 shadow-2xl"
    >
      {#if sourceModal}
        <div class="flex items-center justify-between gap-2">
          <div>
            <Dialog.Title class="text-sm font-semibold">{sourceModal.name} — Source</Dialog.Title>
            <Dialog.Description class="text-xs text-muted-foreground">
              Read-only preview. Use <span class="font-medium text-foreground">Fork to user</span> on a built-in extension to edit your own override.
            </Dialog.Description>
          </div>
          <Button
            variant="ghost"
            size="icon"
            class="size-7"
            aria-label="Close"
            onclick={() => (sourceModal = null)}
          >
            <HugeiconsIcon icon={Cancel01Icon} class="size-4" />
          </Button>
        </div>

        <div class="flex items-center justify-between gap-2">
          <div class="inline-flex items-center gap-1 rounded-md border border-border bg-muted/40 p-0.5">
            <Button
              variant={sourceTab === "entry" ? "secondary" : "ghost"}
              size="sm"
              class="h-7 px-2.5 font-mono text-xs"
              onclick={() => (sourceTab = "entry")}
            >
              {sourceModal.entry_name}
            </Button>
            <Button
              variant={sourceTab === "manifest" ? "secondary" : "ghost"}
              size="sm"
              class="h-7 px-2.5 font-mono text-xs"
              onclick={() => (sourceTab = "manifest")}
            >
              extension.toml
            </Button>
          </div>

          <Button
            variant="outline"
            size="sm"
            class="h-7 gap-1.5 text-xs"
            onclick={() =>
              void copyText(
                sourceTab === "entry" ? sourceModal!.entry_source : sourceModal!.manifest,
                sourceTab === "entry" ? sourceModal!.entry_name : "extension.toml",
              )}
          >
            <HugeiconsIcon icon={Copy01Icon} class="size-3.5" />
            Copy
          </Button>
        </div>

        <pre
          class="min-h-0 flex-1 overflow-auto rounded-lg border border-border bg-muted/30 p-3 font-mono text-[0.72rem] leading-relaxed text-foreground select-text"
        >{sourceTab === "entry" ? sourceModal.entry_source : sourceModal.manifest}</pre>
      {/if}
    </Dialog.Content>
  </Dialog.Portal>
</Dialog.Root>
