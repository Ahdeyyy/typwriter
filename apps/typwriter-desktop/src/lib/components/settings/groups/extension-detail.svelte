<script lang="ts">
  // Dedicated detail page for a single extension inside Settings → Extensions.
  // Renders the extension's metadata, trust/error banners, declarative settings
  // (using the same SettingRow / SliderControl / segmented controls as built-in
  // settings), registered commands, and permissions.

  import { HugeiconsIcon } from "@hugeicons/svelte";
  import {
    ArrowLeft01Icon,
    Folder01Icon,
    Alert02Icon,
    Shield01Icon,
    CodeIcon,
    RefreshIcon,
  } from "@hugeicons/core-free-icons";
  import { Button } from "#lib/components/ui/button/index.ts";
  import { Input } from "#lib/components/ui/input/index.ts";
  import { Switch } from "#lib/components/ui/switch/index.ts";
  import SettingRow from "../setting-row.svelte";
  import SliderControl from "../slider-control.svelte";
  import { extensions } from "#lib/stores/extensions.svelte.ts";
  import { platform } from "#lib/stores/platform.svelte.ts";
  import { revealFileInManager } from "#lib/ipc/commands.ts";
  import { formatChord, normalizeChord } from "#lib/keybindings/keys.ts";
  import type { ExtensionInfo, ExtensionSettingDef } from "#lib/types.ts";

  interface Props {
    ext: ExtensionInfo;
    onBack: () => void;
    onInspectSource: (id: string) => void;
    onForkBuiltin: (id: string) => void;
  }

  let { ext, onBack, onInspectSource, onForkBuiltin }: Props = $props();

  const PERMISSION_DESCRIPTIONS: Record<string, string> = {
    "editor.edit": "Insert, replace, or format text in the active editor.",
    "paste.transform": "Inspect and optionally transform plain-text clipboard pastes.",
    "presentation.animate": "Provide slide transitions, SVG element animations, and speaker notes.",
    "preview.svg": "Request vector SVG rendering during presentations.",
  };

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

  function displayShortcut(raw: string): string {
    const chord = normalizeChord(raw);
    return chord ? formatChord(chord, platform.isMac) : raw;
  }

  function settingValue(def: ExtensionSettingDef): unknown {
    return def.key in ext.settings_values ? ext.settings_values[def.key] : def.default;
  }

  function useSegmented(def: ExtensionSettingDef): boolean {
    if (def.type !== "select" || def.options.length < 2 || def.options.length > 3) {
      return false;
    }
    return def.options.every((o) => o.label.length <= 20);
  }

  function formatNumberReadout(def: ExtensionSettingDef, val: number): string {
    if (def.key.endsWith("_ms") || def.title.toLowerCase().includes("(ms)")) {
      return `${Math.round(val)} ms`;
    }
    return String(val);
  }

  const hasCustomSettings = $derived(
    ext.settings_schema.some((def) => {
      const cur = settingValue(def);
      return JSON.stringify(cur) !== JSON.stringify(def.default);
    }),
  );

  const declaredHooks = $derived(
    (
      [
        ["on_paste", ext.hooks.on_paste],
        ["slide_plan", ext.hooks.slide_plan],
        ["transition", ext.hooks.transition],
        ["animate_element", ext.hooks.animate_element],
      ] as const
    ).filter(([, fn]) => Boolean(fn)),
  );
</script>

<div class="flex flex-col gap-6">
  <!-- ── Back bar ────────────────────────────────────────────────────────── -->
  <div class="flex items-center justify-between gap-3">
    <Button
      variant="ghost"
      size="sm"
      class="-ml-2 h-8 gap-1.5 px-2 text-xs text-muted-foreground hover:text-foreground"
      onclick={onBack}
    >
      <HugeiconsIcon icon={ArrowLeft01Icon} class="size-4" />
      <span>All extensions</span>
    </Button>

    <div class="flex items-center gap-1.5">
      {#if ext.valid}
        <Button
          variant="outline"
          size="sm"
          class="h-7 gap-1.5 px-2.5 text-xs"
          onclick={() => onInspectSource(ext.id)}
        >
          <HugeiconsIcon icon={CodeIcon} class="size-3.5" />
          View source
        </Button>
      {/if}
      {#if ext.scope === "builtin"}
        <Button
          variant="outline"
          size="sm"
          class="h-7 px-2.5 text-xs"
          onclick={() => onForkBuiltin(ext.id)}
        >
          Fork to user
        </Button>
      {:else if ext.dir_path}
        <Button
          variant="outline"
          size="sm"
          class="h-7 gap-1.5 px-2.5 text-xs"
          onclick={() => void revealFileInManager(ext.dir_path!)}
        >
          <HugeiconsIcon icon={Folder01Icon} class="size-3.5" />
          Open folder
        </Button>
      {/if}
    </div>
  </div>

  <!-- ── Extension header card ───────────────────────────────────────────── -->
  <div class="rounded-xl border border-border/80 bg-card/55 p-5">
    <div class="flex items-start justify-between gap-4">
      <div class="min-w-0 flex-1">
        <div class="flex flex-wrap items-center gap-2">
          <h2 class="text-base font-semibold tracking-[-0.015em] text-foreground">
            {ext.name}
          </h2>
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
          {#if ext.requires_renderer === "svg"}
            <span class="rounded bg-primary/10 px-1.5 py-0.5 font-mono text-[0.625rem] text-primary">
              SVG
            </span>
          {/if}
        </div>

        {#if ext.description}
          <p class="mt-1.5 text-[0.8125rem] leading-relaxed text-muted-foreground">
            {ext.description}
          </p>
        {/if}

        <div class="mt-2.5 flex flex-wrap items-center gap-x-3 gap-y-1 text-[0.6875rem] text-muted-foreground">
          <span class="font-mono">{ext.id}</span>
          {#if ext.author}
            <span>·</span>
            <span>by {ext.author}</span>
          {/if}
        </div>
      </div>

      <div class="flex shrink-0 items-center gap-2.5 pt-0.5">
        <span class="text-xs text-muted-foreground">
          {ext.enabled ? "Enabled" : "Disabled"}
        </span>
        <Switch
          checked={ext.enabled}
          disabled={!ext.valid}
          onCheckedChange={(checked) => void extensions.setEnabled(ext.id, checked)}
          aria-label="Enable {ext.name}"
        />
      </div>
    </div>
  </div>

  <!-- ── Trust / error alerts ────────────────────────────────────────────── -->
  {#if ext.valid && !ext.trusted}
    <div class="flex items-center justify-between gap-3 rounded-xl border border-amber-500/40 bg-amber-500/10 px-4 py-3 text-xs">
      <div class="flex items-center gap-2.5 text-amber-600 dark:text-amber-400">
        <HugeiconsIcon icon={Shield01Icon} class="size-4 shrink-0" />
        {#if ext.content_hash}
          <span>
            This workspace extension requires your trust before it can run
            <span class="font-mono opacity-80">({ext.content_hash.slice(0, 12)})</span>.
          </span>
        {:else}
          <span>
            This workspace extension could not be verified and is blocked from running.
          </span>
        {/if}
      </div>
      {#if ext.content_hash}
        <Button
          size="sm"
          variant="outline"
          class="h-7 shrink-0 text-xs"
          onclick={() => void extensions.trustWorkspace(ext.id, ext.content_hash!)}
        >
          Trust extension
        </Button>
      {/if}
    </div>
  {/if}

  {#if ext.quarantined || ext.last_error}
    <div class="flex items-start gap-2.5 rounded-xl border border-destructive/40 bg-destructive/10 px-4 py-3 text-xs text-destructive">
      <HugeiconsIcon icon={Alert02Icon} class="mt-0.5 size-4 shrink-0" />
      <div class="min-w-0 flex-1">
        {#if ext.quarantined}
          <p class="font-medium">
            Quarantined after repeated timeouts — toggle off and back on, or reload extensions to retry.
          </p>
        {/if}
        {#if ext.last_error}
          <p class="mt-0.5 break-words font-mono text-[0.6875rem] opacity-90">
            {ext.last_error}
          </p>
        {/if}
      </div>
    </div>
  {/if}

  <!-- ── Extension settings ──────────────────────────────────────────────── -->
  {#if ext.valid && ext.settings_schema.length > 0}
    <section class="flex flex-col gap-2.5">
      <div class="flex items-center justify-between gap-2">
        <h3 class="text-[0.8125rem] font-semibold tracking-[-0.01em] text-foreground">
          Settings
        </h3>
        {#if hasCustomSettings}
          <Button
            variant="ghost"
            size="sm"
            class="h-7 gap-1.5 px-2 text-xs text-muted-foreground hover:text-foreground"
            onclick={() => void extensions.resetSettings(ext.id)}
          >
            <HugeiconsIcon icon={RefreshIcon} class="size-3" />
            Reset to defaults
          </Button>
        {/if}
      </div>

      <div class="flex flex-col gap-2">
        {#each ext.settings_schema as def (def.key)}
          {const cur = $derived(settingValue(def))}

          {#if def.type === "bool"}
            <SettingRow
              label
              title={def.title}
              description={def.description ?? undefined}
              dimmed={!ext.enabled}
            >
              {#snippet control()}
                <Switch
                  checked={Boolean(cur)}
                  disabled={!ext.enabled}
                  onCheckedChange={(checked) => void extensions.setSetting(ext.id, def.key, checked)}
                />
              {/snippet}
            </SettingRow>
          {:else if def.type === "select"}
            <SettingRow
              title={def.title}
              description={def.description ?? undefined}
              dimmed={!ext.enabled}
            >
              {#snippet control()}
                {#if useSegmented(def)}
                  <div
                    class="inline-flex items-center rounded-md border border-border bg-muted/40 p-0.5"
                    role="group"
                    aria-label={def.title}
                  >
                    {#each def.options as opt (opt.value)}
                      <Button
                        variant={String(cur ?? def.default) === opt.value ? "secondary" : "ghost"}
                        size="sm"
                        disabled={!ext.enabled}
                        class="h-7 px-2.5 text-xs"
                        aria-pressed={String(cur ?? def.default) === opt.value}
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
                    class="h-8 min-w-36 rounded-md border border-border bg-background px-2.5 text-xs text-foreground outline-none focus:ring-1 focus:ring-ring disabled:opacity-50"
                  >
                    {#each def.options as opt (opt.value)}
                      <option value={opt.value}>{opt.label}</option>
                    {/each}
                  </select>
                {/if}
              {/snippet}
            </SettingRow>
          {:else if def.type === "number" && def.min != null && def.max != null}
            <SettingRow
              title={def.title}
              description={def.description ?? undefined}
              dimmed={!ext.enabled}
            >
              {#snippet control()}
                <SliderControl
                  min={def.min!}
                  max={def.max!}
                  step={def.step ?? 1}
                  value={Number(cur ?? def.default ?? def.min!)}
                  disabled={!ext.enabled}
                  commit="release"
                  readout={(v) => formatNumberReadout(def, v)}
                  readoutClass="w-16"
                  onchange={(v) => void extensions.setSetting(ext.id, def.key, v)}
                />
              {/snippet}
            </SettingRow>
          {:else if def.type === "number"}
            <SettingRow
              title={def.title}
              description={def.description ?? undefined}
              dimmed={!ext.enabled}
            >
              {#snippet control()}
                <Input
                  type="number"
                  aria-label={def.title}
                  disabled={!ext.enabled}
                  value={String(cur ?? def.default ?? 0)}
                  min={def.min ?? undefined}
                  max={def.max ?? undefined}
                  step={def.step ?? 1}
                  onchange={(e) => {
                    const raw = Number((e.currentTarget as HTMLInputElement).value);
                    if (Number.isFinite(raw)) {
                      void extensions.setSetting(ext.id, def.key, raw);
                    }
                  }}
                  class="h-8 w-24 text-right font-mono text-xs"
                />
              {/snippet}
            </SettingRow>
          {:else}
            <SettingRow
              title={def.title}
              description={def.description ?? undefined}
              dimmed={!ext.enabled}
            >
              {#snippet control()}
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
                  class="h-8 w-48 text-xs"
                />
              {/snippet}
            </SettingRow>
          {/if}
        {/each}
      </div>
    </section>
  {/if}

  <!-- ── Commands ────────────────────────────────────────────────────────── -->
  {#if ext.commands.length > 0}
    <section class="flex flex-col gap-2.5">
      <div class="flex items-center justify-between gap-2">
        <h3 class="text-[0.8125rem] font-semibold tracking-[-0.01em] text-foreground">
          Commands
        </h3>
        <span class="text-[0.6875rem] text-muted-foreground">
          Available in the Command Palette (<kbd class="font-mono">&gt;</kbd>)
        </span>
      </div>

      <div class="divide-y divide-border/60 rounded-xl border border-border/80 bg-card/55">
        {#each ext.commands as cmd (cmd.id)}
          <div class="flex items-start justify-between gap-4 px-4 py-3">
            <div class="min-w-0 flex-1">
              <p class="text-[0.8125rem] font-medium text-foreground">{cmd.title}</p>
              {#if cmd.description}
                <p class="mt-0.5 text-xs leading-relaxed text-muted-foreground">
                  {cmd.description}
                </p>
              {/if}
            </div>
            {#if cmd.default_shortcut}
              <kbd class="mt-0.5 shrink-0 rounded border border-border/70 bg-muted px-1.5 py-0.5 font-mono text-[0.6875rem] text-muted-foreground">
                {displayShortcut(cmd.default_shortcut)}
              </kbd>
            {/if}
          </div>
        {/each}
      </div>
    </section>
  {/if}

  <!-- ── Permissions & Technical Details ─────────────────────────────────── -->
  {#if ext.valid && (ext.permissions.length > 0 || ext.uses.length > 0 || ext.api_exports.length > 0 || declaredHooks.length > 0 || ext.dir_path)}
    <section class="flex flex-col gap-2.5">
      <h3 class="text-[0.8125rem] font-semibold tracking-[-0.01em] text-foreground">
        Permissions & Details
      </h3>

      <div class="flex flex-col gap-3 rounded-xl border border-border/80 bg-card/55 px-4 py-3.5 text-xs">
        {#if ext.permissions.length > 0}
          <div class="flex flex-col gap-2">
            {#each ext.permissions as perm, i (i)}
              <div class="flex items-baseline gap-2.5">
                <code class="shrink-0 rounded bg-muted px-1.5 py-0.5 font-mono text-[0.6875rem] text-foreground">
                  {perm}
                </code>
                <span class="text-muted-foreground">
                  {PERMISSION_DESCRIPTIONS[perm] ?? "Declared extension capability."}
                </span>
              </div>
            {/each}
          </div>
        {/if}

        {#if ext.uses.length > 0}
          <div class="flex flex-wrap items-center gap-1.5 border-t border-border/60 pt-2.5">
            <span class="text-[0.6875rem] text-muted-foreground">Uses extensions:</span>
            {#each ext.uses as peerId (peerId)}
              {const peer = $derived(extensions.list.find((e) => e.id === peerId))}
              {const peerActive = $derived(Boolean(peer && peer.valid && peer.enabled && peer.trusted && !peer.quarantined))}
              <span class="inline-flex items-center gap-1 rounded bg-muted/70 px-1.5 py-0.5 font-mono text-[0.6875rem] text-muted-foreground">
                {peerId}
                <span class={peerActive ? "text-emerald-600 dark:text-emerald-400" : "opacity-65"}>
                  ({peerActive ? "active" : peer ? "disabled" : "not installed"})
                </span>
              </span>
            {/each}
          </div>
        {/if}

        {#if ext.api_exports.length > 0}
          <div class="flex flex-wrap items-center gap-1.5 border-t border-border/60 pt-2.5">
            <span class="text-[0.6875rem] text-muted-foreground">Exported API:</span>
            {#each ext.api_exports as sym (sym)}
              <span class="rounded bg-muted/70 px-1.5 py-0.5 font-mono text-[0.6875rem] text-muted-foreground">
                {sym}
              </span>
            {/each}
          </div>
        {/if}

        {#if declaredHooks.length > 0}
          <div class="flex flex-wrap items-center gap-1.5 border-t border-border/60 pt-2.5">
            <span class="text-[0.6875rem] text-muted-foreground">Hooks:</span>
            {#each declaredHooks as [hookName] (hookName)}
              <span class="rounded bg-muted/70 px-1.5 py-0.5 font-mono text-[0.6875rem] text-muted-foreground">
                {hookName}
              </span>
            {/each}
          </div>
        {/if}

        {#if ext.dir_path}
          <div class="flex items-center justify-between gap-3 border-t border-border/60 pt-2.5">
            <span class="truncate font-mono text-[0.6875rem] text-muted-foreground">
              {ext.dir_path}
            </span>
          </div>
        {/if}
      </div>
    </section>
  {/if}
</div>
