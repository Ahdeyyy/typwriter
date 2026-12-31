<script lang="ts">
  // The update flow at the top of the General pane, sized like any other
  // setting row. The row *is* the progress UI: the version line grows a
  // "→ vNext" when a release is out, the status line turns into live download
  // stats, and the row's own bottom edge fills as the download runs. One button
  // always takes the next step. The store raises no toasts, so failures are
  // shown here too.
  import { fly } from "svelte/transition";
  import { HugeiconsIcon } from "@hugeicons/svelte";
  import { ArrowRight02Icon, ArrowDown01Icon } from "@hugeicons/core-free-icons";
  import { openUrl } from "@tauri-apps/plugin-opener";
  import Button from "#lib/components/ui/button/button.svelte";
  import { logError } from "#lib/logger.ts";
  import { cn } from "#lib/utils.ts";
  import { platform } from "#lib/stores/platform.svelte.ts";
  import { updater } from "#lib/stores/updater.svelte.ts";
  import { whatsNew } from "#lib/stores/whats-new.svelte.ts";
  import {
    isPlaceholderReleaseBody,
    parseReleaseNotes,
    type ChangeCategory,
  } from "#lib/release-notes.ts";

  function formatBytes(bytes: number) {
    if (bytes < 1024 ** 2) return `${Math.round(bytes / 1024)} KB`;
    return `${(bytes / 1024 ** 2).toFixed(1)} MB`;
  }

  function formatEta(seconds: number) {
    if (seconds < 1) return "almost done";
    if (seconds < 60) return `${Math.ceil(seconds)}s left`;
    return `${Math.ceil(seconds / 60)} min left`;
  }

  const relative = new Intl.RelativeTimeFormat(undefined, { numeric: "auto" });
  const dateFormat = new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric" });

  // Ticks so "checked just now" ages while the window stays open.
  let now = $state(Date.now());
  $effect(() => {
    const id = setInterval(() => (now = Date.now()), 30_000);
    return () => clearInterval(id);
  });

  function ago(date: Date) {
    const minutes = Math.round((date.getTime() - now) / 60_000);
    if (minutes > -1) return "just now";
    if (minutes > -60) return relative.format(minutes, "minute");
    const hours = Math.round(minutes / 60);
    if (hours > -24) return relative.format(hours, "hour");
    return relative.format(Math.round(hours / 24), "day");
  }

  const noteSections = $derived.by(() => {
    if (!updater.notes || isPlaceholderReleaseBody(updater.notes, updater.version ?? "")) return [];
    return parseReleaseNotes(updater.notes);
  });

  const categoryClasses: Record<ChangeCategory, string | null> = {
    added: "bg-primary/12 text-primary ring-1 ring-primary/20",
    changed: "bg-secondary text-secondary-foreground ring-1 ring-border",
    fixed: "bg-muted text-foreground/80 ring-1 ring-border/80",
    removed: "bg-destructive/12 text-destructive ring-1 ring-destructive/25",
    other: null,
  };

  const current = $derived(
    platform.appVersion ? `v${platform.appVersion.replace(/^v/i, "")}` : "…",
  );
  const next = $derived(updater.displayVersion);
  const pending = $derived(
    updater.status === "available" ||
      updater.status === "downloading" ||
      updater.status === "ready" ||
      updater.status === "installing",
  );
  const downloading = $derived(updater.status === "downloading");

  const status = $derived.by(() => {
    switch (updater.status) {
      case "checking":
        return "Checking for updates…";
      case "available":
        return updater.releaseDate
          ? `New release, out ${dateFormat.format(updater.releaseDate)}`
          : "New release available";
      case "downloading": {
        const parts = [
          updater.totalBytes
            ? `${formatBytes(updater.downloadedBytes)} of ${formatBytes(updater.totalBytes)}`
            : formatBytes(updater.downloadedBytes),
        ];
        if (updater.bytesPerSecond) parts.push(`${formatBytes(updater.bytesPerSecond)}/s`);
        if (updater.secondsLeft !== null) parts.push(formatEta(updater.secondsLeft));
        return parts.join(" · ");
      }
      case "ready":
        return "Downloaded. Restart to finish installing";
      case "installing":
        return "Installing…";
      default:
        return updater.upToDate && updater.checkedAt
          ? `Up to date · checked ${ago(updater.checkedAt)}`
          : "Not checked yet";
    }
  });

  const actionLabel = $derived.by(() => {
    switch (updater.status) {
      case "checking":
        return "Checking…";
      case "available":
        return updater.error ? "Retry" : "Download";
      case "downloading":
        return updater.progress === null ? "Downloading…" : `${updater.progress}%`;
      case "ready":
      case "installing":
        return "Restart";
      default:
        return updater.error ? "Try again" : "Check now";
    }
  });

  let notesOpen = $state(false);
</script>

<div data-slot="update-card" class="relative overflow-hidden rounded-xl border border-border/80 bg-card/55">
  <div class="flex items-center justify-between gap-6 px-4 py-3.5">
    <div class="min-w-0">
      <p class="flex items-center gap-1.5 text-sm font-medium tabular-nums">
        Typwriter
        <span class={cn("font-mono", pending && "text-muted-foreground line-through decoration-1")}>
          {current}
        </span>
        {#if pending && next}
          <span class="flex items-center gap-1.5" in:fly={{ x: -6, duration: 250 }}>
            <HugeiconsIcon icon={ArrowRight02Icon} class="size-3.5 text-muted-foreground" />
            <span class="font-mono text-primary">{next}</span>
          </span>
        {/if}
      </p>
      <p
        class={cn(
          "flex items-center gap-1.5 text-xs tabular-nums",
          updater.error ? "text-destructive" : "text-muted-foreground",
        )}
        aria-live="polite"
      >
        <span
          class={cn(
            "size-1.5 shrink-0 rounded-full",
            updater.error
              ? "bg-destructive"
              : pending
                ? "bg-primary"
                : updater.upToDate
                  ? "bg-foreground/60"
                  : "bg-muted-foreground/40",
            (updater.busy || updater.status === "ready") && "motion-safe:animate-pulse",
          )}
          aria-hidden="true"
        ></span>
        <span class="truncate">{updater.error ?? status}</span>
        {#if pending && noteSections.length && !downloading}
          <button
            type="button"
            class="inline-flex shrink-0 items-center gap-0.5 rounded-sm font-medium text-foreground/80 hover:text-foreground focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
            aria-expanded={notesOpen}
            aria-controls="update-release-notes"
            onclick={() => (notesOpen = !notesOpen)}
          >
            · What's new
            <HugeiconsIcon
              icon={ArrowDown01Icon}
              class={cn("size-3 transition-transform", notesOpen && "rotate-180")}
            />
          </button>
        {:else if !pending && platform.appVersion}
          <button
            type="button"
            class="inline-flex shrink-0 items-center gap-0.5 rounded-sm font-medium text-foreground/80 hover:text-foreground focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
            onclick={() => void whatsNew.showForCurrentVersion(platform.appVersion)}
          >
            · What's new
          </button>
        {/if}
      </p>
    </div>

    <Button
      size="sm"
      variant={pending ? "default" : "outline"}
      class="min-w-24 shrink-0 tabular-nums disabled:opacity-100"
      disabled={updater.busy}
      onclick={() => updater.advance()}
    >
      {actionLabel}
    </Button>
  </div>

  {#if notesOpen && pending && noteSections.length}
    <div
      id="update-release-notes"
      class="allow-select max-h-56 overflow-y-auto border-t border-border px-4 py-3 text-xs leading-relaxed"
    >
      <div class="flex flex-col gap-3">
        {#each noteSections as section, sIdx (sIdx)}
          <div class="flex flex-col gap-1">
            {#if section.heading}
              <div>
                {#if categoryClasses[section.category]}
                  <span
                    class={cn(
                      "inline-flex items-center rounded px-1.5 py-0.5 text-[0.6875rem] font-semibold",
                      categoryClasses[section.category],
                    )}
                  >
                    {section.heading}
                  </span>
                {:else}
                  <p class="font-semibold text-foreground">{section.heading}</p>
                {/if}
              </div>
            {/if}
            {#each section.blocks as block, bIdx (bIdx)}
              {#if block.kind === "bullet"}
                <p class={cn("flex gap-2 text-muted-foreground", block.indent > 0 && "pl-4")}>
                  <span aria-hidden="true">•</span>
                  <span>
                    {#each block.spans as span, i (i)}
                      {#if span.kind === "strong"}
                        <strong class="font-medium text-foreground">{span.text}</strong>
                      {:else if span.kind === "code"}
                        <code class="rounded bg-muted px-1 py-0.5 font-mono text-[0.6875rem] text-foreground">
                          {span.text}
                        </code>
                      {:else if span.kind === "link"}
                        <button
                          type="button"
                          class="inline cursor-pointer text-primary underline underline-offset-2"
                          onclick={() => openUrl(span.href).catch((err) => logError("open release link failed:", err))}
                        >{span.text}</button>
                      {:else}
                        {span.text}
                      {/if}
                    {/each}
                  </span>
                </p>
              {:else}
                <p class="text-muted-foreground">
                  {#each block.spans as span, i (i)}
                    {#if span.kind === "strong"}
                      <strong class="font-medium text-foreground">{span.text}</strong>
                    {:else if span.kind === "code"}
                      <code class="rounded bg-muted px-1 py-0.5 font-mono text-[0.6875rem] text-foreground">
                        {span.text}
                      </code>
                    {:else if span.kind === "link"}
                      <button
                        type="button"
                        class="inline cursor-pointer text-primary underline underline-offset-2"
                        onclick={() => openUrl(span.href).catch((err) => logError("open release link failed:", err))}
                      >{span.text}</button>
                    {:else}
                      {span.text}
                    {/if}
                  {/each}
                </p>
              {/if}
            {/each}
          </div>
        {/each}
      </div>
    </div>
  {/if}

  <!-- The row's bottom edge is the download bar. It stays full once the
       download lands, until the restart. -->
  {#if downloading || updater.status === "ready" || updater.status === "installing"}
    <div
      class="absolute inset-x-0 bottom-0 h-0.5"
      role="progressbar"
      aria-label="Downloading {next}"
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={downloading ? (updater.progress ?? undefined) : 100}
    >
      <div
        class="h-full bg-primary shadow-[0_0_8px_var(--color-primary)] transition-[width] duration-300 ease-out"
        style="width: {downloading ? (updater.progress ?? 0) : 100}%"
      ></div>
      {#if downloading && updater.progress === null}
        <div class="update-sweep absolute inset-0 motion-reduce:hidden" aria-hidden="true"></div>
      {/if}
    </div>
  {/if}
</div>

<style>
  /* Unknown download size: a short segment sweeps the edge instead. */
  .update-sweep {
    background: linear-gradient(90deg, transparent, var(--color-primary), transparent)
      no-repeat;
    background-size: 30% 100%;
    animation: update-sweep 1.2s ease-in-out infinite;
  }

  @keyframes update-sweep {
    from {
      background-position: -30% 0;
    }
    to {
      background-position: 130% 0;
    }
  }
</style>
