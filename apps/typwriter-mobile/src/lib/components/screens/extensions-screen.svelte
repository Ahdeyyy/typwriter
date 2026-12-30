<script lang="ts">
  import { onMount } from "svelte";
  import { toast } from "svelte-sonner";
  import {
    Alert02Icon,
    ArrowRight01Icon,
    Copy01Icon,
    Download01Icon,
    RefreshIcon,
    Shield01Icon,
  } from "@hugeicons/core-free-icons";
  import Icon from "#lib/components/icon.svelte";
  import { Button } from "#lib/components/ui/button/index.ts";
  import { Input } from "#lib/components/ui/input/index.ts";
  import { Switch } from "#lib/components/ui/switch/index.ts";
  import * as Dialog from "#lib/components/ui/dialog/index.ts";
  import { dismissOnBack } from "#lib/back-dismiss.svelte.ts";
  import { extensions } from "#lib/stores/extensions.svelte.ts";
  import { workspace } from "#lib/stores/workspace.svelte.ts";
  import type { ExtensionInfo, ExtensionSourcePreview } from "#lib/ipc/types.ts";
  import ExtensionDetailScreen from "./extension-detail-screen.svelte";

  let selectedId = $state<string | null>(null);
  const selectedExt = $derived(
    selectedId ? (extensions.list.find((e) => e.id === selectedId) ?? null) : null,
  );

  // Back gesture leaves the extension detail view before leaving Settings -> Extensions.
  dismissOnBack(
    () => selectedId !== null,
    () => {
      selectedId = null;
    },
  );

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
    return parts;
  }

  // ── Install from GitHub modal ──────────────────────────────────────────────
  let installOpen = $state(false);
  let installUrl = $state("");
  let installScope = $state<"user" | "workspace">("user");
  let installReplace = $state(false);
  let installing = $state(false);
  let installError = $state<string | null>(null);

  dismissOnBack(
    () => installOpen,
    () => {
      installOpen = false;
    },
  );

  const hasWorkspace = $derived(Boolean(workspace.id && !workspace.document));
  const canInstall = $derived(installUrl.trim().length > 0 && !installing);

  function openInstall() {
    installUrl = "";
    installScope = "user";
    installReplace = false;
    installError = null;
    installOpen = true;
  }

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

  // ── Source inspector modal ─────────────────────────────────────────────────
  let sourceModal = $state<ExtensionSourcePreview | null>(null);
  let sourceTab = $state<"entry" | "manifest">("entry");

  dismissOnBack(
    () => sourceModal !== null,
    () => {
      sourceModal = null;
    },
  );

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
</script>

{#if selectedExt}
  <ExtensionDetailScreen
    ext={selectedExt}
    onBack={() => (selectedId = null)}
    onInspectSource={(id) => void inspectSource(id)}
    onRemoved={() => (selectedId = null)}
  />
{:else}
  <div class="flex min-h-0 flex-1 flex-col">
    <div class="flex shrink-0 flex-col gap-3 border-b p-4">
      <p class="text-muted-foreground text-xs leading-relaxed">
        Typst-scripted extensions add document commands and paste transforms. Presentation hooks are
        desktop-only.
      </p>
      <div class="flex gap-2">
        <Button size="sm" class="flex-1 gap-1.5" onclick={openInstall}>
          <Icon icon={Download01Icon} class="size-4" />
          Install from GitHub
        </Button>
        <Button
          variant="secondary"
          size="sm"
          class="gap-1.5"
          onclick={() => void extensions.reload()}
        >
          <Icon icon={RefreshIcon} class="size-4" />
          Reload
        </Button>
      </div>
    </div>

    <div
      class="min-h-0 flex-1 overflow-y-auto overscroll-contain p-4"
      style="padding-bottom: calc(var(--safe-bottom) + 1.5rem);"
    >
      <div class="flex flex-col gap-3">
        {#each extensions.list as ext (ext.id)}
          {const meta = $derived(summaryParts(ext))}
          <div class="bg-card/55 border-border/80 rounded-xl border">
            <div class="flex items-center gap-3 px-3.5 py-3">
              <button
                type="button"
                class="flex min-w-0 flex-1 flex-col rounded-md text-left outline-none focus-visible:ring-1 focus-visible:ring-ring"
                onclick={() => (selectedId = ext.id)}
              >
                <div class="flex flex-wrap items-center gap-1.5">
                  <span class="text-foreground text-sm font-medium leading-snug">
                    {ext.name}
                  </span>
                  {#if ext.valid}
                    <span class="bg-muted text-muted-foreground rounded px-1.5 py-0.5 font-mono text-[10px]">
                      v{ext.version}
                    </span>
                  {:else}
                    <span class="bg-destructive/15 text-destructive rounded px-1.5 py-0.5 font-mono text-[10px]">
                      Invalid
                    </span>
                  {/if}
                  <span class="border-border text-muted-foreground rounded border px-1.5 py-0.5 text-[10px]">
                    {scopeLabel(ext.scope)}
                  </span>
                  {#if ext.valid && !ext.trusted}
                    <span class="inline-flex items-center gap-1 rounded bg-amber-500/15 px-1.5 py-0.5 text-[10px] font-medium text-amber-600 dark:text-amber-400">
                      <Icon icon={Shield01Icon} class="size-3" />
                      Needs trust
                    </span>
                  {/if}
                  {#if ext.quarantined}
                    <span class="bg-destructive/15 text-destructive inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-[10px] font-medium">
                      <Icon icon={Alert02Icon} class="size-3" />
                      Quarantined
                    </span>
                  {/if}
                </div>

                {#if ext.description}
                  <p class="text-muted-foreground mt-1 line-clamp-2 text-xs leading-relaxed">
                    {ext.description}
                  </p>
                {/if}

                {#if meta.length > 0}
                  <p class="text-muted-foreground/80 mt-1.5 text-[11px]">
                    {meta.join(" · ")}
                  </p>
                {/if}
              </button>

              <div class="flex shrink-0 items-center gap-2">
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
                  class="text-muted-foreground flex size-9 items-center justify-center rounded-md"
                >
                  <Icon icon={ArrowRight01Icon} class="size-5" />
                </button>
              </div>
            </div>

            {#if ext.valid && !ext.trusted && ext.content_hash}
              <div class="border-border/60 flex items-center justify-between gap-2 border-t bg-amber-500/5 px-3.5 py-2 text-xs">
                <span class="text-amber-600 dark:text-amber-400">
                  Trust workspace extension
                  <span class="font-mono opacity-80">({ext.content_hash.slice(0, 8)})</span>
                </span>
                <Button
                  size="sm"
                  variant="outline"
                  class="h-8 shrink-0 text-xs"
                  onclick={() => void extensions.trustWorkspace(ext.id, ext.content_hash!)}
                >
                  Trust
                </Button>
              </div>
            {/if}

            {#if ext.last_error}
              <div class="border-destructive/25 bg-destructive/5 text-destructive flex items-center gap-2 border-t px-3.5 py-2 text-xs">
                <Icon icon={Alert02Icon} class="size-3.5 shrink-0" />
                <span class="truncate font-mono text-[11px]">{ext.last_error}</span>
              </div>
            {/if}
          </div>
        {:else}
          <p class="text-muted-foreground py-8 text-center text-sm">
            No extensions installed. Tap “Install from GitHub” to add one.
          </p>
        {/each}
      </div>
    </div>
  </div>
{/if}

<!-- ── Install from GitHub dialog ────────────────────────────────────────── -->
<Dialog.Root bind:open={installOpen}>
  <Dialog.Content class="max-w-sm">
    <Dialog.Header>
      <Dialog.Title>Install from GitHub</Dialog.Title>
      <Dialog.Description>
        Paste a public GitHub repository or subfolder URL containing
        <code class="font-mono">extension.toml</code>.
      </Dialog.Description>
    </Dialog.Header>

    <div class="flex flex-col gap-3 py-1">
      <label class="flex flex-col gap-1.5">
        <span class="text-xs font-medium">GitHub URL</span>
        <Input
          type="url"
          placeholder="https://github.com/owner/my-extension"
          class="font-mono text-sm"
          autocapitalize="off"
          autocorrect="off"
          spellcheck={false}
          bind:value={installUrl}
          oninput={() => {
            if (installError) installError = null;
          }}
          onkeydown={(e) => {
            if (e.key === "Enter" && canInstall) void submitInstall();
          }}
        />
      </label>

      {#if hasWorkspace}
        <div class="flex flex-col gap-1.5">
          <span class="text-xs font-medium">Install location</span>
          <div class="grid grid-cols-2 gap-1.5">
            <Button
              variant={installScope === "user" ? "default" : "secondary"}
              size="sm"
              onclick={() => (installScope = "user")}
            >
              Global
            </Button>
            <Button
              variant={installScope === "workspace" ? "default" : "secondary"}
              size="sm"
              onclick={() => (installScope = "workspace")}
            >
              Workspace
            </Button>
          </div>
          {#if installScope === "workspace"}
            <p class="text-muted-foreground text-xs">
              Workspace extensions require one-tap Trust before running.
            </p>
          {/if}
        </div>
      {/if}

      <div class="flex items-center justify-between gap-3 pt-1">
        <span class="text-muted-foreground text-xs">Replace existing if same ID</span>
        <Switch bind:checked={installReplace} />
      </div>

      {#if installError}
        <div class="border-destructive/30 bg-destructive/5 text-destructive flex items-start gap-2 rounded-lg border px-3 py-2 text-xs">
          <Icon icon={Alert02Icon} class="mt-0.5 size-4 shrink-0" />
          <span class="break-words">{installError}</span>
        </div>
      {/if}
    </div>

    <Dialog.Footer>
      <Button variant="secondary" onclick={() => (installOpen = false)}>Cancel</Button>
      <Button disabled={!canInstall} onclick={() => void submitInstall()}>
        {installing ? "Installing…" : "Install"}
      </Button>
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>

<!-- ── Source inspector dialog ───────────────────────────────────────────── -->
<Dialog.Root
  open={sourceModal !== null}
  onOpenChange={(open) => {
    if (!open) sourceModal = null;
  }}
>
  <Dialog.Content class="flex max-h-[82vh] max-w-lg flex-col">
    {#if sourceModal}
      <Dialog.Header>
        <Dialog.Title>{sourceModal.name} — Source</Dialog.Title>
        <Dialog.Description>Read-only view of the extension files.</Dialog.Description>
      </Dialog.Header>

      <div class="flex items-center justify-between gap-2">
        <div class="grid grid-cols-2 gap-1">
          <Button
            variant={sourceTab === "entry" ? "default" : "secondary"}
            size="sm"
            class="font-mono text-xs"
            onclick={() => (sourceTab = "entry")}
          >
            {sourceModal.entry_name}
          </Button>
          <Button
            variant={sourceTab === "manifest" ? "default" : "secondary"}
            size="sm"
            class="font-mono text-xs"
            onclick={() => (sourceTab = "manifest")}
          >
            extension.toml
          </Button>
        </div>

        <Button
          variant="secondary"
          size="sm"
          class="gap-1.5 text-xs"
          onclick={() =>
            void copyText(
              sourceTab === "entry" ? sourceModal!.entry_source : sourceModal!.manifest,
              sourceTab === "entry" ? sourceModal!.entry_name : "extension.toml",
            )}
        >
          <Icon icon={Copy01Icon} class="size-3.5" />
          Copy
        </Button>
      </div>

      <pre
        class="border-border bg-muted/30 text-foreground min-h-0 flex-1 overflow-auto rounded-lg border p-3 font-mono text-xs leading-relaxed select-text"
      >{sourceTab === "entry" ? sourceModal.entry_source : sourceModal.manifest}</pre>
    {/if}
  </Dialog.Content>
</Dialog.Root>
