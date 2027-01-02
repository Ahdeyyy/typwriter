<script lang="ts">
  import {
    Alert02Icon,
    ArrowLeft01Icon,
    CodeIcon,
    Delete02Icon,
    MinusSignIcon,
    PlusSignIcon,
    RefreshIcon,
    Shield01Icon,
  } from "@hugeicons/core-free-icons";
  import Icon from "#lib/components/icon.svelte";
  import { Button } from "#lib/components/ui/button/index.ts";
  import { Input } from "#lib/components/ui/input/index.ts";
  import { Switch } from "#lib/components/ui/switch/index.ts";
  import * as Dialog from "#lib/components/ui/dialog/index.ts";
  import { dismissOnBack } from "#lib/back-dismiss.svelte.ts";
  import { isCommandApplicable } from "#lib/extensions-helpers.ts";
  import { app } from "#lib/stores/app.svelte.ts";
  import { editor } from "#lib/stores/editor.svelte.ts";
  import { extensions } from "#lib/stores/extensions.svelte.ts";
  import type { ExtensionCommandDef, ExtensionInfo, ExtensionSettingDef } from "#lib/ipc/types.ts";

  interface Props {
    ext: ExtensionInfo;
    onBack: () => void;
    onInspectSource: (id: string) => void;
    onRemoved: () => void;
  }

  let { ext, onBack, onInspectSource, onRemoved }: Props = $props();

  const PERMISSION_DESCRIPTIONS: Record<string, string> = {
    "editor.edit": "Insert, replace, or format text in the active editor.",
    "paste.transform": "Inspect and optionally transform plain-text clipboard pastes.",
    "presentation.animate": "Desktop-only: slide transitions, animations, and speaker notes.",
    "preview.svg": "Desktop-only: vector SVG rendering during presentations.",
  };

  let confirmRemove = $state(false);
  let removing = $state(false);

  dismissOnBack(
    () => confirmRemove,
    () => {
      confirmRemove = false;
    },
  );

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

  function settingValue(def: ExtensionSettingDef): unknown {
    return def.key in ext.settings_values ? ext.settings_values[def.key] : def.default;
  }

  const hasCustomSettings = $derived(
    ext.settings_schema.some((def) => {
      const cur = settingValue(def);
      return JSON.stringify(cur) !== JSON.stringify(def.default);
    }),
  );

  const hasPresentationHooks = $derived(
    Boolean(ext.hooks.slide_plan || ext.hooks.transition || ext.hooks.animate_element),
  );

  const isActive = $derived(ext.valid && ext.enabled && ext.trusted && !ext.quarantined);

  function canRunCmd(cmd: ExtensionCommandDef): boolean {
    if (!isActive || app.screen !== "editor") return false;
    return isCommandApplicable(
      cmd.when,
      editor.fileKind,
      editor.newTabOpen ? null : editor.relPath,
    );
  }

  function runCommand(cmd: ExtensionCommandDef) {
    app.closeAllOverlays();
    void extensions.runCommand(ext.id, cmd.id, editor.view);
  }

  function stepNumber(def: ExtensionSettingDef, delta: number) {
    const cur = Number(settingValue(def) ?? def.default ?? 0);
    const step = def.step ?? 1;
    let next = cur + delta * step;
    if (def.min != null) next = Math.max(def.min, next);
    if (def.max != null) next = Math.min(def.max, next);
    void extensions.setSetting(ext.id, def.key, Math.round(next * 1000) / 1000);
  }

  async function doRemove() {
    removing = true;
    const ok = await extensions.uninstall(ext.id);
    removing = false;
    if (ok) {
      confirmRemove = false;
      onRemoved();
    }
  }
</script>

<div class="flex min-h-0 flex-1 flex-col">
  <div class="flex shrink-0 items-center justify-between gap-2 border-b px-3 py-2">
    <Button variant="ghost" size="sm" class="gap-1.5 px-2" onclick={onBack}>
      <Icon icon={ArrowLeft01Icon} class="size-4" />
      All extensions
    </Button>

    <div class="flex items-center gap-1.5">
      {#if ext.valid}
        <Button
          variant="secondary"
          size="sm"
          class="gap-1.5 text-xs"
          onclick={() => onInspectSource(ext.id)}
        >
          <Icon icon={CodeIcon} class="size-3.5" />
          Source
        </Button>
      {/if}
      {#if ext.scope !== "builtin"}
        <Button
          variant="ghost"
          size="icon-sm"
          class="text-destructive"
          aria-label="Remove {ext.name}"
          onclick={() => (confirmRemove = true)}
        >
          <Icon icon={Delete02Icon} class="size-4" />
        </Button>
      {/if}
    </div>
  </div>

  <div
    class="min-h-0 flex-1 overflow-y-auto overscroll-contain p-4"
    style="padding-bottom: calc(var(--safe-bottom) + 1.5rem);"
  >
    <div class="flex flex-col gap-5">
      <!-- Header -->
      <div class="bg-card/55 border-border/80 flex items-start justify-between gap-3 rounded-xl border p-4">
        <div class="min-w-0 flex-1">
          <div class="flex flex-wrap items-center gap-1.5">
            <h2 class="text-foreground text-base font-semibold">{ext.name}</h2>
            {#if ext.valid}
              <span class="bg-muted text-muted-foreground rounded px-1.5 py-0.5 font-mono text-[10px]">
                v{ext.version}
              </span>
            {/if}
            <span class="border-border text-muted-foreground rounded border px-1.5 py-0.5 text-[10px]">
              {scopeLabel(ext.scope)}
            </span>
          </div>
          {#if ext.description}
            <p class="text-muted-foreground mt-1.5 text-xs leading-relaxed">
              {ext.description}
            </p>
          {/if}
          <p class="text-muted-foreground mt-2 font-mono text-[11px]">
            {ext.id}{ext.author ? ` · by ${ext.author}` : ""}
          </p>
        </div>

        <Switch
          checked={ext.enabled}
          disabled={!ext.valid}
          onCheckedChange={(checked) => void extensions.setEnabled(ext.id, checked)}
          aria-label="Enable {ext.name}"
        />
      </div>

      <!-- Trust / Error / Presentation banners -->
      {#if ext.valid && !ext.trusted}
        <div class="flex items-center justify-between gap-3 rounded-xl border border-amber-500/40 bg-amber-500/10 px-3.5 py-3 text-xs">
          <div class="flex items-center gap-2 text-amber-600 dark:text-amber-400">
            <Icon icon={Shield01Icon} class="size-4 shrink-0" />
            <span>
              Workspace extension requires your trust before running.
            </span>
          </div>
          {#if ext.content_hash}
            <Button
              size="sm"
              variant="outline"
              class="h-8 shrink-0 text-xs"
              onclick={() => void extensions.trustWorkspace(ext.id, ext.content_hash!)}
            >
              Trust
            </Button>
          {/if}
        </div>
      {/if}

      {#if ext.quarantined || ext.last_error}
        <div class="border-destructive/40 bg-destructive/10 text-destructive flex items-start gap-2 rounded-xl border px-3.5 py-3 text-xs">
          <Icon icon={Alert02Icon} class="mt-0.5 size-4 shrink-0" />
          <div class="min-w-0 flex-1">
            {#if ext.quarantined}
              <p class="font-medium">
                Quarantined after repeated timeouts — toggle off and back on, or reload to retry.
              </p>
            {/if}
            {#if ext.last_error}
              <p class="mt-0.5 break-words font-mono text-[11px] opacity-90">{ext.last_error}</p>
            {/if}
          </div>
        </div>
      {/if}

      {#if hasPresentationHooks}
        <p class="bg-muted/50 text-muted-foreground rounded-lg px-3 py-2 text-xs">
          Presentation hooks declared by this extension are desktop-only and inactive on mobile.
        </p>
      {/if}

      <!-- Declarative settings -->
      {#if ext.valid && ext.settings_schema.length > 0}
        <section class="flex flex-col gap-3">
          <div class="flex items-center justify-between gap-2">
            <h3 class="text-foreground text-sm font-semibold">Settings</h3>
            {#if hasCustomSettings}
              <Button
                variant="ghost"
                size="sm"
                class="h-8 gap-1.5 px-2 text-xs"
                onclick={() => void extensions.resetSettings(ext.id)}
              >
                <Icon icon={RefreshIcon} class="size-3.5" />
                Reset
              </Button>
            {/if}
          </div>

          <div class={["flex flex-col gap-4", !ext.enabled && "opacity-55"]}>
            {#each ext.settings_schema as def (def.key)}
              {const cur = $derived(settingValue(def))}

              {#if def.type === "bool"}
                <div class="flex items-center justify-between gap-4">
                  <div class="flex flex-col">
                    <span class="text-sm font-medium">{def.title}</span>
                    {#if def.description}
                      <span class="text-muted-foreground text-xs">{def.description}</span>
                    {/if}
                  </div>
                  <Switch
                    checked={Boolean(cur)}
                    disabled={!ext.enabled}
                    onCheckedChange={(checked) => void extensions.setSetting(ext.id, def.key, checked)}
                  />
                </div>
              {:else if def.type === "select"}
                <div class="flex flex-col gap-2">
                  <div class="flex flex-col">
                    <span class="text-sm font-medium">{def.title}</span>
                    {#if def.description}
                      <span class="text-muted-foreground text-xs">{def.description}</span>
                    {/if}
                  </div>
                  {#if def.options.length <= 3}
                    <div class="grid gap-1" style="grid-template-columns: repeat({def.options.length}, minmax(0, 1fr));">
                      {#each def.options as opt (opt.value)}
                        <Button
                          variant={String(cur ?? def.default) === opt.value ? "default" : "secondary"}
                          size="sm"
                          disabled={!ext.enabled}
                          onclick={() => void extensions.setSetting(ext.id, def.key, opt.value)}
                        >
                          {opt.label}
                        </Button>
                      {/each}
                    </div>
                  {:else}
                    <select
                      aria-label={def.title}
                      disabled={!ext.enabled}
                      value={String(cur ?? def.default ?? "")}
                      onchange={(e) =>
                        void extensions.setSetting(
                          ext.id,
                          def.key,
                          (e.currentTarget as HTMLSelectElement).value,
                        )}
                      class="border-border bg-background text-foreground h-10 rounded-md border px-3 text-sm outline-none focus:ring-1 focus:ring-ring disabled:opacity-50"
                    >
                      {#each def.options as opt (opt.value)}
                        <option value={opt.value}>{opt.label}</option>
                      {/each}
                    </select>
                  {/if}
                </div>
              {:else if def.type === "number"}
                <div class="flex items-center justify-between gap-4">
                  <div class="flex flex-col">
                    <span class="text-sm font-medium">{def.title}</span>
                    {#if def.description}
                      <span class="text-muted-foreground text-xs">{def.description}</span>
                    {/if}
                  </div>
                  <div class="flex shrink-0 items-center gap-2">
                    <Button
                      variant="secondary"
                      size="icon-sm"
                      disabled={!ext.enabled}
                      aria-label="Decrease {def.title}"
                      onclick={() => stepNumber(def, -1)}
                    >
                      <Icon icon={MinusSignIcon} />
                    </Button>
                    <span class="min-w-10 text-center text-sm tabular-nums">
                      {Number(cur ?? def.default ?? 0)}
                    </span>
                    <Button
                      variant="secondary"
                      size="icon-sm"
                      disabled={!ext.enabled}
                      aria-label="Increase {def.title}"
                      onclick={() => stepNumber(def, 1)}
                    >
                      <Icon icon={PlusSignIcon} />
                    </Button>
                  </div>
                </div>
              {:else}
                <div class="flex flex-col gap-1.5">
                  <span class="text-sm font-medium">{def.title}</span>
                  {#if def.description}
                    <span class="text-muted-foreground text-xs">{def.description}</span>
                  {/if}
                  <Input
                    type="text"
                    aria-label={def.title}
                    disabled={!ext.enabled}
                    value={String(cur ?? def.default ?? "")}
                    onchange={(e) =>
                      void extensions.setSetting(
                        ext.id,
                        def.key,
                        (e.currentTarget as HTMLInputElement).value,
                      )}
                    class="h-10 text-sm"
                  />
                </div>
              {/if}
            {/each}
          </div>
        </section>
      {/if}

      <!-- Commands -->
      {#if ext.commands.length > 0}
        <section class="flex flex-col gap-2">
          <h3 class="text-foreground text-sm font-semibold">Commands</h3>
          <div class="divide-border/60 border-border/80 bg-card/55 divide-y rounded-xl border">
            {#each ext.commands as cmd (cmd.id)}
              <div class="flex items-center justify-between gap-3 px-3.5 py-3">
                <div class="min-w-0 flex-1">
                  <p class="text-foreground text-sm font-medium">{cmd.title}</p>
                  {#if cmd.description}
                    <p class="text-muted-foreground mt-0.5 text-xs leading-relaxed">
                      {cmd.description}
                    </p>
                  {/if}
                </div>
                {#if canRunCmd(cmd)}
                  <Button
                    variant="secondary"
                    size="sm"
                    class="shrink-0"
                    onclick={() => runCommand(cmd)}
                  >
                    Run
                  </Button>
                {/if}
              </div>
            {/each}
          </div>
        </section>
      {/if}

      <!-- Permissions -->
      {#if ext.valid && (ext.permissions.length > 0 || ext.uses.length > 0 || ext.api_exports.length > 0)}
        <section class="flex flex-col gap-2">
          <h3 class="text-foreground text-sm font-semibold">Permissions & Details</h3>
          <div class="border-border/80 bg-card/55 flex flex-col gap-2.5 rounded-xl border p-3.5 text-xs">
            {#each ext.permissions as perm, i (i)}
              <div class="flex flex-col gap-0.5">
                <code class="text-foreground font-mono text-[11px] font-medium">{perm}</code>
                <span class="text-muted-foreground">
                  {PERMISSION_DESCRIPTIONS[perm] ?? "Declared extension capability."}
                </span>
              </div>
            {/each}

            {#if ext.uses.length > 0}
              <div class="border-border/60 flex flex-wrap items-center gap-1.5 border-t pt-2.5">
                <span class="text-muted-foreground text-[11px]">Uses:</span>
                {#each ext.uses as peerId (peerId)}
                  {const peer = $derived(extensions.list.find((e) => e.id === peerId))}
                  {const peerActive = $derived(Boolean(peer && peer.valid && peer.enabled && peer.trusted && !peer.quarantined))}
                  <span class="bg-muted/70 text-muted-foreground rounded px-1.5 py-0.5 font-mono text-[11px]">
                    {peerId} ({peerActive ? "active" : peer ? "disabled" : "not installed"})
                  </span>
                {/each}
              </div>
            {/if}

            {#if ext.api_exports.length > 0}
              <div class="border-border/60 flex flex-wrap items-center gap-1.5 border-t pt-2.5">
                <span class="text-muted-foreground text-[11px]">Exported API:</span>
                {#each ext.api_exports as sym (sym)}
                  <span class="bg-muted/70 text-muted-foreground rounded px-1.5 py-0.5 font-mono text-[11px]">
                    {sym}
                  </span>
                {/each}
              </div>
            {/if}
          </div>
        </section>
      {/if}
    </div>
  </div>
</div>

<Dialog.Root bind:open={confirmRemove}>
  <Dialog.Content class="max-w-sm">
    <Dialog.Header>
      <Dialog.Title>Remove {ext.name}?</Dialog.Title>
      <Dialog.Description>
        This deletes the installed extension files. You can reinstall it later from GitHub.
      </Dialog.Description>
    </Dialog.Header>
    <Dialog.Footer>
      <Button variant="secondary" onclick={() => (confirmRemove = false)}>Cancel</Button>
      <Button variant="destructive" disabled={removing} onclick={() => void doRemove()}>
        {removing ? "Removing…" : "Remove"}
      </Button>
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>
