<script lang="ts">
  import { HugeiconsIcon } from "@hugeicons/svelte";
  import {
    SparklesIcon,
    ArrowRight02Icon,
    LinkSquare02Icon,
    RefreshIcon,
  } from "@hugeicons/core-free-icons";
  import { openUrl } from "@tauri-apps/plugin-opener";
  import * as Dialog from "#lib/components/ui/dialog/index.ts";
  import Button from "#lib/components/ui/button/button.svelte";
  import { Skeleton } from "#lib/components/ui/skeleton/index.ts";
  import { whatsNew } from "#lib/stores/whats-new.svelte.ts";
  import {
    formatVersion,
    isPlaceholderReleaseBody,
    parseReleaseNotes,
    releaseUrlForVersion,
    type ChangeCategory,
  } from "#lib/release-notes.ts";
  import { logError } from "#lib/logger.ts";
  import { cn } from "#lib/utils.ts";

  const dateFormat = new Intl.DateTimeFormat(undefined, {
    year: "numeric",
    month: "short",
    day: "numeric",
  });

  const displayVersion = $derived(formatVersion(whatsNew.version));
  const fromVersion = $derived(
    whatsNew.fromVersion ? formatVersion(whatsNew.fromVersion) : null,
  );
  const publishedDate = $derived.by(() => {
    const raw = whatsNew.notes?.publishedAt;
    if (!raw) return null;
    const d = new Date(raw);
    return Number.isNaN(d.getTime()) ? null : dateFormat.format(d);
  });
  const releaseUrl = $derived(
    whatsNew.notes?.url || releaseUrlForVersion(whatsNew.version),
  );
  const sections = $derived.by(() => {
    const body = whatsNew.notes?.body;
    if (!body || isPlaceholderReleaseBody(body, whatsNew.version)) return [];
    return parseReleaseNotes(body);
  });

  const categoryBadge: Record<ChangeCategory, { label: string; classes: string } | null> = {
    added: {
      label: "Added",
      classes: "bg-primary/12 text-primary ring-1 ring-primary/20",
    },
    changed: {
      label: "Changed",
      classes: "bg-secondary text-secondary-foreground ring-1 ring-border",
    },
    fixed: {
      label: "Fixed",
      classes: "bg-muted text-foreground/80 ring-1 ring-border/80",
    },
    removed: {
      label: "Removed / Breaking",
      classes: "bg-destructive/12 text-destructive ring-1 ring-destructive/25",
    },
    other: null,
  };

  function openExternal(url: string) {
    openUrl(url).catch((err) => logError("open release link failed:", err));
  }
</script>

<Dialog.Root
  open={whatsNew.open}
  onOpenChange={(open) => {
    if (!open) whatsNew.dismiss();
  }}
>
  <Dialog.Content
    class="gap-0 overflow-hidden p-0 sm:max-w-lg"
    onOpenAutoFocus={(event) => {
      event.preventDefault();
    }}
  >
    <div class="border-b border-border/80 px-5 py-4 pr-11">
      <div class="flex items-start gap-3">
        <div
          class="flex size-9 shrink-0 items-center justify-center rounded-lg bg-primary/12 text-primary ring-1 ring-primary/20"
          aria-hidden="true"
        >
          <HugeiconsIcon icon={SparklesIcon} strokeWidth={2} class="size-4.5" />
        </div>
        <div class="min-w-0 flex-1">
          <Dialog.Title class="text-sm font-semibold tracking-[-0.01em] text-foreground">
            {whatsNew.mode === "updated"
              ? `Typwriter updated to ${displayVersion}`
              : `What's new in ${displayVersion}`}
          </Dialog.Title>
          <Dialog.Description class="mt-1 flex flex-wrap items-center gap-1.5 text-xs text-muted-foreground">
            {#if fromVersion}
              <span class="inline-flex items-center gap-1 font-mono tabular-nums">
                <span>{fromVersion}</span>
                <HugeiconsIcon icon={ArrowRight02Icon} class="size-3" />
                <span class="font-medium text-foreground">{displayVersion}</span>
              </span>
            {:else if displayVersion}
              <span class="font-mono font-medium text-foreground tabular-nums">
                {displayVersion}
              </span>
            {/if}
            {#if publishedDate}
              <span aria-hidden="true">·</span>
              <span>{publishedDate}</span>
            {/if}
            {#if whatsNew.notes?.isNightly}
              <span class="rounded-full bg-muted px-1.5 py-0.5 text-[0.6875rem] font-medium text-muted-foreground">
                Nightly
              </span>
            {/if}
          </Dialog.Description>
        </div>
      </div>
    </div>

    <div class="allow-select max-h-[min(30rem,62vh)] overflow-y-auto px-5 py-4">
      {#if whatsNew.loading}
        <div class="flex flex-col gap-3" aria-busy="true" aria-label="Loading release notes">
          <Skeleton class="h-4 w-24" />
          <Skeleton class="h-3.5 w-full" />
          <Skeleton class="h-3.5 w-5/6" />
          <Skeleton class="mt-2 h-4 w-20" />
          <Skeleton class="h-3.5 w-11/12" />
          <Skeleton class="h-3.5 w-2/3" />
        </div>
      {:else if sections.length > 0}
        <div class="flex flex-col gap-5">
          {#each sections as section, sIdx (sIdx)}
            <section class="flex flex-col gap-2">
              {#if section.heading}
                <div class="flex items-center gap-2">
                  {#if categoryBadge[section.category]}
                    <span
                      class={cn(
                        "inline-flex items-center rounded-md px-1.5 py-0.5 text-[0.6875rem] font-semibold tracking-tight",
                        categoryBadge[section.category]?.classes,
                      )}
                    >
                      {section.heading}
                    </span>
                  {:else}
                    <h3 class="text-xs font-semibold tracking-[-0.01em] text-foreground">
                      {section.heading}
                    </h3>
                  {/if}
                </div>
              {/if}

              <div class="flex flex-col gap-1.5 text-[0.8125rem] leading-relaxed text-muted-foreground">
                {#each section.blocks as block, bIdx (bIdx)}
                  {#if block.kind === "bullet"}
                    <div class={cn("flex items-start gap-2", block.indent > 0 && "pl-4")}>
                      <span
                        class={cn(
                          "mt-[0.55rem] size-1 shrink-0 rounded-full",
                          section.category === "removed"
                            ? "bg-destructive/75"
                            : "bg-muted-foreground/60",
                        )}
                        aria-hidden="true"
                      ></span>
                      <p class="min-w-0 flex-1">
                        {#each block.spans as span, i (i)}
                          {#if span.kind === "strong"}
                            <strong class="font-medium text-foreground">{span.text}</strong>
                          {:else if span.kind === "code"}
                            <code class="rounded bg-muted px-1 py-0.5 font-mono text-[0.75rem] text-foreground">
                              {span.text}
                            </code>
                          {:else if span.kind === "link"}
                            <button
                              type="button"
                              class="inline cursor-pointer font-medium text-primary underline decoration-primary/40 underline-offset-2 hover:decoration-primary"
                              onclick={() => openExternal(span.href)}
                            >
                              {span.text}
                            </button>
                          {:else}
                            {span.text}
                          {/if}
                        {/each}
                      </p>
                    </div>
                  {:else}
                    <p>
                      {#each block.spans as span, i (i)}
                        {#if span.kind === "strong"}
                          <strong class="font-medium text-foreground">{span.text}</strong>
                        {:else if span.kind === "code"}
                          <code class="rounded bg-muted px-1 py-0.5 font-mono text-[0.75rem] text-foreground">
                            {span.text}
                          </code>
                        {:else if span.kind === "link"}
                          <button
                            type="button"
                            class="inline cursor-pointer font-medium text-primary underline decoration-primary/40 underline-offset-2 hover:decoration-primary"
                            onclick={() => openExternal(span.href)}
                          >
                            {span.text}
                          </button>
                        {:else}
                          {span.text}
                        {/if}
                      {/each}
                    </p>
                  {/if}
                {/each}
              </div>
            </section>
          {/each}
        </div>
      {:else}
        <div class="flex flex-col items-center gap-3 py-6 text-center">
          <p class="text-sm font-medium text-foreground">
            {whatsNew.error
              ? "Couldn't load release notes"
              : `No release notes found for ${displayVersion}`}
          </p>
          <p class="max-w-xs text-xs leading-relaxed text-muted-foreground">
            {whatsNew.error
              ? "Check your internet connection or view the release directly on GitHub."
              : "Detailed notes for this build aren't published yet. You can check the release page on GitHub for the latest changes."}
          </p>
          {#if whatsNew.error}
            <Button
              variant="outline"
              size="sm"
              class="gap-1.5"
              onclick={() => void whatsNew.retry()}
            >
              <HugeiconsIcon icon={RefreshIcon} class="size-3.5" />
              Try again
            </Button>
          {/if}
        </div>
      {/if}
    </div>

    <div class="flex items-center justify-between gap-2 border-t border-border/80 bg-muted/30 px-5 py-3">
      <Button
        variant="ghost"
        size="sm"
        class="gap-1.5 text-xs text-muted-foreground hover:text-foreground"
        onclick={() => openExternal(releaseUrl)}
      >
        View on GitHub
        <HugeiconsIcon icon={LinkSquare02Icon} class="size-3.5" />
      </Button>
      <Button size="sm" onclick={() => whatsNew.dismiss()}>Got it</Button>
    </div>
  </Dialog.Content>
</Dialog.Root>
